// Opt in for one terminal session: omp -e /path/to/tools/haste-omp.mjs
// Only the current macOS user can reach the socket. No transcript, prompt,
// command arguments or permission decisions cross it. Independently opt in
// at launch with HASTE_ALLOW_STOP=1 and/or HASTE_SHARE_PR=1.
import { randomUUID } from 'node:crypto';
import { lstatSync, mkdirSync, unlinkSync } from 'node:fs';
import { createServer } from 'node:net';
import { basename } from 'node:path';

const workers = new Map();
const label = value => typeof value === 'string' && /^[\p{L}\p{N} ._+@()-]{1,80}$/u.test(value) ? value : null;
const model = ctx => label(ctx.model?.id?.split('/').pop());
const safeQuestion = (value, max) => typeof value === 'string' && value.trim() === value && value.length > 0 &&
  Buffer.byteLength(value) <= max && !/[\p{C}\\/]/u.test(value);

// Match the Mac's feed::valid_artifact without URL normalization.
function validArtifact(url) {
  if (typeof url !== 'string') return false;
  const match = /^https:\/\/github\.com\/([a-zA-Z0-9-]{1,39})\/([a-zA-Z0-9_.-]{1,100})\/pull\/[1-9][0-9]{0,9}$/.exec(url);
  return !!match && !/^-|--|-$/.test(match[1]) && !['.', '..'].includes(match[2]);
}

function serve(path, snapshot, deliver) {
  const server = createServer(socket => {
    socket.on('error', () => socket.destroy());
    socket.setTimeout(3000, () => socket.destroy());
    socket.setEncoding('utf8');
    let pending = '';
    socket.on('data', async chunk => {
      pending += chunk;
      if (pending.length > 32768) return socket.destroy();
      if (!pending.endsWith('\n')) return;
      socket.pause();
      try {
        const request = JSON.parse(pending);
        if (request.v !== 1) return socket.destroy();
        if (request.op === 'read') return socket.end(JSON.stringify(snapshot()) + '\n');
        socket.end(JSON.stringify({ status: await deliver(request) }) + '\n');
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
  const allowStop = process.env.HASTE_ALLOW_STOP === '1';
  const sharePR = process.env.HASTE_SHARE_PR === '1';
  let detail, selectedChild, sending, stopping, passed, failed, artifact;
  const approvals = new Set();
  const questions = new Set();
  const steps = [];
  const touch = () => { revision = randomUUID(); updated = Date.now(); };
  const current = (who = ctx) => ctx && who.agent.kind === 'main' && who.agent.id === ctx.agent.id &&
    session === who.sessionManager.getSessionId() && session === ctx.sessionManager.getSessionId();
  const clearEvidence = () => {
    steps.length = 0;
    passed = failed = artifact = null;
  };
  const milestone = step => {
    if (steps.at(-1) === step) return;
    if (steps.length === 3) steps.shift();
    steps.push(step);
  };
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
    const idle = ctx.isIdle();
    const queued = ctx.hasPendingMessages();
    const busy = active || sending || !idle || queued || children.some(w => w.state === 'working');
    const state = blocked || pending || questions.size ? 'waiting' : busy ? 'working' : result;
    const canStop = allowStop && state === 'working' && active && !idle && !queued && typeof ctx.abort === 'function';
    const action = selectedChild || blocked || stopping ? null : pending ? 'answer' :
      canStop ? 'stop' : ['idle', 'finished'].includes(state) ? 'follow_up' : null;
    const progress = questions.size ? 'asking' : stopping ? 'stopping' : busy ? detail : null;
    const phase = state === 'working' ?
      ({ reading: 'Reading', editing: 'Editing', stopping: 'Stopping' }[progress] ?? 'Working') :
      ({ waiting: 'Waiting', finished: 'Finished', failed: 'Failed', cancelled: 'Stopped', unknown: 'Unknown' }[state]);
    const evidence = phase ? { steps: [...steps, phase], passed, failed, artifact } : null;
    return { v: 1, instance, revision, updated_ms: updated, model: model(ctx), project: label(basename(ctx.cwd)),
      state, action, workers: children, progress, evidence,
      question: action === 'answer' ? pending.question : null,
      choices: action === 'answer' ? pending.choices : [] };
  }
  async function deliver(request) {
    const { instance: target, revision: expected, op, text } = request;
    if (!current() || request.automatic || !['answer', 'follow_up', 'stop'].includes(op) ||
        target !== instance || expected !== revision || typeof text !== 'string' ||
        !text.trim() || text.includes('\0') || Buffer.byteLength(text) > 4096 || snapshot().action !== op) return 'stale';
    // Consume synchronously before notifying the host. Neither a second socket
    // nor a late local selection may answer this revision again.
    if (op === 'answer' && pending?.choices.includes(text)) {
      return pending.finish(text) ? 'accepted' : 'stale';
    }
    if (op === 'stop' && text === 'stop') {
      stopping = true;
      touch();
      // Acknowledgement is for the request only. Only agent_end can report
      // cancellation. Never signal a process or abort a child/queued turn.
      return await ctx.abort() === false ? 'unknown' : 'accepted';
    }
    if (op !== 'follow_up') return 'stale';
    sending = true;
    clearEvidence();
    touch();
    try {
      await pi.sendUserMessage(text);
      return 'accepted';
    } catch (error) {
      if (target === instance && sending) {
        sending = false;
        result = 'unknown';
        touch();
      }
      throw error;
    }
  }
  function reset(_, who) {
    if (who.agent.kind !== 'main' || who.mode !== 'tui') return;
    pending?.finish();
    approvals.clear();
    workers.clear();
    ctx = who;
    session = ctx.sessionManager.getSessionId();
    instance = randomUUID();
    active = selectedChild = sending = stopping = false;
    questions.clear();
    clearEvidence();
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
  pi.on('before_agent_start', (event, who) => {
    // Dequeued user work may start inside a continuing agent loop.
    if (!current(who) || !active || event.reason !== 'prompt') return;
    clearEvidence();
    touch();
  });
  pi.on('agent_start', (_, who) => {
    if (who.agent.kind === 'sub') { worker(who, 'working'); return; }
    if (!current(who)) return;
    for (const [id, child] of workers) {
      if (child.state !== 'working') workers.delete(id);
    }
    ctx = who;
    active = true;
    sending = stopping = false;
    questions.clear();
    clearEvidence();
    milestone('Started');
    detail = null;
    touch();
  });
  pi.on('agent_end', (event, who) => {
    const stop = event.messages.at(-1)?.stopReason;
    const state = stop === 'aborted' ? 'cancelled' : stop === 'error' ? 'failed' : 'finished';
    if (who.agent.kind === 'sub') { worker(who, state); return; }
    if (!current(who)) return;
    pending?.finish();
    active = false;
    result = stopping && !['stop', 'aborted', 'error'].includes(stop) ? 'unknown' : state;
    sending = stopping = false;
    questions.clear();
    detail = null;
    touch();
  });
  pi.on('agent_view_changed', event => { selectedChild = !!event.agentId; touch(); });
  pi.on('before_provider_request', (_, who) => {
    if (who.agent.kind === 'sub') { worker(who, 'working'); return; }
    if (current(who) && active) {
      ctx = who;
      // A declined tool may not emit a result event.
      if (questions.size || detail) {
        questions.clear();
        detail = null;
        touch();
      }
    }
  });
  for (const [name, open] of [['tool_approval_requested', true], ['tool_approval_resolved', false],
    ['plan_review_requested', true], ['plan_review_resolved', false]]) {
    pi.on(name, event => {
      const key = event.approvalId ?? event.reviewId;
      if (open) approvals.add(key); else approvals.delete(key);
      touch();
    });
  }
  const editing = name => ['edit', 'write', 'ast_edit'].includes(name);
  const reading = name => ['read', 'find', 'grep', 'glob'].includes(name);
  pi.on('tool_call', (event, who) => {
    if (!current(who) || !active) return;
    if (event.toolName === 'ask') questions.add(event.toolCallId);
    detail = editing(event.toolName) ? 'editing' : reading(event.toolName) ? 'reading' : 'tool';
    touch();
  });
  pi.on('tool_result', (event, who) => {
    if (!current(who) || !active) return;
    questions.delete(event.toolCallId);
    if (editing(event.toolName) || ['bash', 'eval', 'task'].includes(event.toolName)) {
      // A later write or arbitrary command can invalidate a reported result.
      // Never inspect command text or parse test summaries out of tool output.
      passed = failed = null;
    }
    if (event.isError === false) {
      if (editing(event.toolName)) milestone('Edited');
      if (reading(event.toolName)) milestone('Read');
    }
    detail = null;
    touch();
  });

  const z = pi.zod;
  const count = z.number().optional();
  pi.registerTool({
    name: 'haste_report', label: 'Report evidence to Haste',
    description: 'Report only observed results for this turn to Haste and its paired phone. Use passed and failed together for the latest completed test run, excluding skips. Never estimate or infer counts from an exit status.' +
      (sharePR ? ' Optionally attach an existing GitHub PR as artifact (https://github.com/owner/repo/pull/number only).' : ''),
    parameters: z.object({ passed: count, failed: count, ...(sharePR ? { artifact: z.string().optional() } : {}) }),
    async execute(_id, report, signal, _update, who) {
      const { passed: ok, failed: errors, artifact: link } = report;
      const tests = ok !== undefined || errors !== undefined;
      if (!current(who) || !active || stopping || signal?.aborted || !server?.listening ||
          (!tests && link === undefined) ||
          (tests && ![ok, errors].every(n => Number.isInteger(n) && n >= 0 && n <= 1_000_000)) ||
          (link !== undefined && (!sharePR || !validArtifact(link)))) {
        throw Error('Haste report unavailable or invalid.');
      }
      if (tests) {
        passed = ok;
        failed = errors;
        milestone('Tests');
      }
      if (link !== undefined) {
        artifact = link;
        milestone('PR');
      }
      touch();
      return { content: [{ type: 'text', text: 'Reported to Haste.' }], details: {} };
    },
  });
  pi.registerTool({
    name: 'haste_choice', label: 'Ask via Haste',
    description: 'Ask one short non-sensitive preference question with 2–5 distinct options in Haste and this terminal. No files, URLs, secrets or permissions. Never use as authorization, approval or confirmation of a consequential action.',
    parameters: z.object({ question: z.string(), choices: z.array(z.string()) }),
    async execute(_id, { question, choices }, signal, _update, who) {
      if (!current(who) || stopping || pending || signal?.aborted || !server?.listening ||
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
          if (value !== undefined) milestone('Answered');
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
