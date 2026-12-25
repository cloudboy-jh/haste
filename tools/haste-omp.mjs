// Opt in for one terminal session: omp -e /path/to/tools/haste-omp.mjs
// Only the current macOS user can reach the socket. No transcript, prompt,
// tool arguments or permission decisions cross it.
import { randomUUID } from 'node:crypto';
import { lstatSync, mkdirSync, unlinkSync } from 'node:fs';
import { createServer } from 'node:net';
import { basename } from 'node:path';

const workers = new Map();
const label = value => typeof value === 'string' && /^[\p{L}\p{N} ._+@()-]{1,80}$/u.test(value) ? value : null;
const model = ctx => label(ctx.model?.id?.split('/').pop());
const safeQuestion = (value, max) => typeof value === 'string' && value.trim() === value && value.length > 0 &&
  Buffer.byteLength(value) <= max && !/[\p{C}\\/]/u.test(value);

function serve(path, snapshot, deliver) {
  const server = createServer(socket => {
    socket.on('error', () => socket.destroy());
    socket.setTimeout(3000, () => socket.destroy());
    socket.setEncoding('utf8');
    let pending = '';
    socket.on('data', chunk => {
      pending += chunk;
      if (pending.length > 32768) return socket.destroy();
      if (!pending.endsWith('\n')) return;
      socket.pause();
      try {
        const request = JSON.parse(pending);
        if (request.v !== 1) return socket.destroy();
        if (request.op === 'read') return socket.end(JSON.stringify(snapshot()) + '\n');
        socket.end(JSON.stringify({ status: deliver(request) }) + '\n');
      } catch { socket.destroy(); }
    });
  });
  server.maxConnections = 8;
  server.on('error', () => server.close());
  server.listen(path);
  server.unref();
  return server;
}

export default function haste(pi) {
  if (process.platform !== 'darwin') return;
  let server, ctx, session, instance, revision, updated, active, result, pending;
  let detail, selectedChild;
  const approvals = new Set();
  const touch = () => { revision = randomUUID(); updated = Date.now(); };
  const current = () => ctx && session === ctx.sessionManager.getSessionId();
  const worker = (who, state) => {
    const { id, parentId, name } = who.agent;
    if (!parentId) return;
    const previous = workers.get(id);
    // Keep a terminal result observable after the child exits. Never infer
    // completion from a vanished socket or reuse an earlier run's identity.
    if (!state) {
      if (previous?.state !== 'working') return;
      workers.delete(id);
    } else {
      const run = previous?.state === 'working' ? previous.run : randomUUID();
      if (!previous && workers.size >= 12) {
        const done = [...workers].find(([, w]) => w.state !== 'working');
        if (!done) return;
        workers.delete(done[0]);
      }
      workers.set(id, { parentId, run, name: label(name) || 'Worker', model: model(who), state });
    }
    if (previous?.state !== state && active && !pending) touch();
  };
  function snapshot() {
    if (!current()) throw Error('Session changed');
    const children = [];
    for (const { parentId, ...child } of workers.values()) {
      if (parentId === ctx.agent.id && children.length < 12) children.push(child);
    }
    const blocked = approvals.size > 0 || ctx.getPendingToolApprovals?.().length > 0 || ctx.getPendingPlanReview?.();
    const busy = active || !ctx.isIdle() || ctx.hasPendingMessages() || children.some(w => w.state === 'working');
    const state = blocked || pending || detail === 'asking' ? 'waiting' : busy ? 'working' : result;
    const action = selectedChild || blocked ? null : pending ? 'answer' :
      ['idle', 'finished'].includes(state) ? 'follow_up' : null;
    return { v: 1, instance, revision, updated_ms: updated, model: model(ctx), project: label(basename(ctx.cwd)),
      state, action, workers: children, progress: busy ? detail : null,
      question: action === 'answer' ? pending.question : null,
      choices: action === 'answer' ? pending.choices : [] };
  }
  function deliver(request) {
    const { instance: target, revision: expected, op, text } = request;
    if (!current() || !['answer', 'follow_up'].includes(op) || target !== instance || expected !== revision || typeof text !== 'string' ||
        !text.trim() || text.includes('\0') || Buffer.byteLength(text) > 4096 || snapshot().action !== op) return 'stale';
    // Consume synchronously before notifying the host. Neither a second socket
    // nor a late local selection may answer this revision again.
    if (op === 'answer' && pending?.choices.includes(text)) {
      return pending.finish(text) ? 'accepted' : 'stale';
    }
    if (op !== 'follow_up') return 'stale';
    active = true;
    touch();
    pi.sendUserMessage(text);
    return 'accepted';
  }
  function reset(_, who) {
    if (who.agent.kind !== 'main' || who.mode !== 'tui') return;
    pending?.finish();
    approvals.clear();
    workers.clear();
    ctx = who;
    session = ctx.sessionManager.getSessionId();
    instance = randomUUID();
    active = selectedChild = false;
    result = 'idle';
    detail = null;
    touch();
    if (server) return;
    const uid = process.getuid();
    const dir = `/private/tmp/haste-omp-${uid}`;
    try {
      mkdirSync(dir, { recursive: true, mode: 0o700 });
      const info = lstatSync(dir);
      if (!info.isDirectory() || info.uid !== uid || (info.mode & 0o077)) throw Error();
      const path = `${dir}/${process.pid}.sock`;
      try { unlinkSync(path); } catch (e) { if (e.code !== 'ENOENT') throw e; }
      server = serve(path, snapshot, deliver);
    } catch { who.ui.notify('Haste could not connect to this session.', 'warning'); }
  }
  for (const name of ['session_start', 'session_switch', 'session_branch', 'session_tree', 'session_clear']) pi.on(name, reset);
  pi.on('session_shutdown', (_, who) => {
    if (who.agent.kind === 'sub') { worker(who); return; }
    pending?.finish();
    ctx = undefined;
    server?.close();
    server = undefined;
  });
  pi.on('agent_start', (_, who) => {
    if (who.agent.kind === 'sub') { worker(who, 'working'); return; }
    if (!current()) return;
    for (const [id, child] of workers) {
      if (child.state !== 'working') workers.delete(id);
    }
    ctx = who;
    active = true;
    detail = null;
    touch();
  });
  pi.on('agent_end', (event, who) => {
    const stop = event.messages.at(-1)?.stopReason;
    const state = stop === 'aborted' ? 'cancelled' : stop === 'error' ? 'failed' : 'finished';
    if (who.agent.kind === 'sub') { worker(who, state); return; }
    if (!current()) return;
    pending?.finish();
    active = false;
    result = state;
    detail = null;
    touch();
  });
  pi.on('agent_view_changed', event => { selectedChild = !!event.agentId; touch(); });
  pi.on('before_provider_request', (_, who) => {
    if (who.agent.kind === 'sub') { worker(who, 'working'); return; }
    if (current() && active) ctx = who;
  });
  for (const [name, open] of [['tool_approval_requested', true], ['tool_approval_resolved', false],
    ['plan_review_requested', true], ['plan_review_resolved', false]]) {
    pi.on(name, event => {
      const key = event.approvalId ?? event.reviewId;
      if (open) approvals.add(key); else approvals.delete(key);
      touch();
    });
  }
  pi.on('tool_call', event => {
    if (!current()) return;
    detail = ['edit', 'write', 'ast_edit'].includes(event.toolName) ? 'editing' :
      ['read', 'find', 'grep', 'glob'].includes(event.toolName) ? 'reading' : event.toolName === 'ask' ? 'asking' : 'tool';
    touch();
  });
  pi.on('tool_result', () => { detail = null; touch(); });

  const z = pi.zod;
  pi.registerTool({
    name: 'haste_choice', label: 'Ask via Haste',
    description: 'Ask one short non-sensitive preference question with 2–5 distinct options in Haste and this terminal. No files, URLs, secrets or permissions. Never use as authorization, approval or confirmation of a consequential action.',
    parameters: z.object({ question: z.string(), choices: z.array(z.string()) }),
    async execute(_id, { question, choices }, signal, _update, who) {
      if (!current() || who.agent.kind !== 'main' || pending || signal?.aborted || !server?.listening ||
          !safeQuestion(question, 320) || choices.length < 2 || choices.length > 5 ||
          choices.some(value => !safeQuestion(value, 80)) || new Set(choices).size !== choices.length) {
        throw Error('Haste choice unavailable or invalid. Ask locally instead.');
      }
      const answer = await new Promise(resolve => {
        const dialog = new AbortController();
        const cancel = () => finish();
        function finish(value) {
          if (pending?.finish !== finish) return false;
          pending = undefined;
          touch();
          signal?.removeEventListener('abort', cancel);
          dialog.abort();
          resolve(value);
          return true;
        }
        pending = { question, choices, finish };
        touch();
        signal?.addEventListener('abort', cancel, { once: true });
        Promise.resolve().then(() => who.ui.select(question, choices, { signal: dialog.signal })).then(finish, cancel);
      });
      return { content: [{ type: 'text', text: answer === undefined ? 'No choice made.' : `Preference only: ${answer}` }], details: {} };
    },
  });
}
