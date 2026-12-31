// Opt in for one terminal session: omp -e /path/to/tools/haste-omp.mjs
// On Windows set HASTE_OMP_BRIDGE to the absolute path of the running haste.exe.
// Only the current user can reach the bridge. A separate read can return the
// current finished answer, never a transcript, prompt or tool payload.
// Independently opt in at launch with HASTE_ALLOW_STOP=1, HASTE_SHARE_PR=1
// or HASTE_SHARE_FILES=1.
import { spawn } from 'node:child_process';
import { createHash, randomUUID } from 'node:crypto';
import { lstatSync, mkdirSync, unlinkSync } from 'node:fs';
import { createServer } from 'node:net';
import { basename, resolve } from 'node:path';
import { createInterface } from 'node:readline';

// OMP binds a separate extension factory to each subagent. Route its events
// only to the live parent; never share turn state across sessions.
const parents = new Map();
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

// Accept local paths only. Never take the last segment of an internal URL,
// archive member, query, or list of targets as a filename.
function localPath(path, read) {
  if (typeof path !== 'string' || !path || path.length > 4096 || /^www\./i.test(path)) return;
  if (process.platform === 'win32') {
    path = path.replaceAll('\\', '/');
    if (path.startsWith('//') || /^[a-z]:(?!\/)/i.test(path)) return;
  }
  if (/[\\;?#\p{C}]/u.test(path)) return;
  const colon = path.indexOf(':', /^[a-z]:\//i.test(path) && process.platform === 'win32' ? 2 : 0);
  if (colon !== -1) {
    if (!read) return;
    const selector = path.slice(colon + 1);
    if (!/^(raw|img|conflicts)$/.test(selector)) {
      const ranges = selector.replace(/^raw:|:raw$/, '');
      if (!ranges.split(/,:?/).every(s => /^(?:-[1-9]\d*|L?[1-9]\d*(?:(?:-|\.\.)(?:L?[1-9]\d*)?|\+L?[1-9]\d*)?)$/.test(s))) return;
    }
    path = path.slice(0, colon);
  }
  if (path && !path.endsWith('/') && !path.includes(',') && !/(?:^|\/)\.{1,2}$/.test(path)) return path;
}

function shareable(name) {
  return /^[A-Za-z0-9_-][A-Za-z0-9 _.-]{0,95}$/.test(name) && !name.endsWith(' ') && !name.includes('..') &&
    !/credential|secret|password|token|private|id_(?:rsa|dsa|ecdsa|ed25519)|sk-|ghp_|github_pat_|xoxb-|\.env|api[-_ ]?key/i.test(name) &&
    !/(?:^|[ ._-])(?:env|passwd|shadow|keys?|pem|p8|p12|pfx|jks|keychain|kdbx|ppk|keystore)(?:[ ._-]|$)/i.test(name);
}

// Keep full path identities local, including when two files have the same
// basename. Once full, only displace reads, never lose an edit's earlier rows.
function observeFile(changes, key, edited, added, removed) {
  const { activity } = changes;
  const name = basename(key);
  if (!shareable(name)) return false;
  let row = activity.get(key);
  if (!row) {
    if (activity.size === 24) {
      const changed = !changes.moreFiles;
      changes.moreFiles = true;
      if (!edited) return changed;
      let read;
      for (const [id, file] of activity) if (!file.edited) read = id;
      if (!read) return changed;
      activity.delete(read);
    }
    row = { name, edited };
    activity.set(key, row);
  } else if (!edited) return false;
  else row.edited = true;
  if (added || removed) {
    row.added = (row.added ?? 0) + added;
    row.removed = (row.removed ?? 0) + removed;
  }
  return true;
}

function observeRead(changes, { details, input }, cwd) {
  if (details?.isDirectory || details?.kind === 'url' || details?.url || details?.displayReadTargets) return false;
  const requested = localPath(input?.path, true);
  if (input?.path !== undefined && !requested) return false;
  const source = details?.meta?.source;
  const backing = typeof source === 'string' ? localPath(source, true) : requested;
  if (typeof source === 'string' && !backing) return false;
  const reported = details?.resolvedPath ?? details?.path;
  const file = reported === undefined ? backing : localPath(reported, true);
  return !!file && observeFile(changes, resolve(cwd, file), false);
}

// Count the edit engine's numbered diff rows, not previews, tool inputs
// or command output. These are observed edits, not a git working-tree diff.
function observeEdits(changes, { details = {}, input, toolName }, cwd) {
  if (!details || (changes.overflow && !changes.activity)) return;
  const files = details.perFileResults ?? [details];
  if (!Array.isArray(files)) return;
  for (const file of files) {
    if (!file || file.rejected || file.errorKind || file.applied === false) continue;
    const path = file.path ?? file.resolvedPath ??
      (file === details && (toolName === 'write' || toolName === 'edit') ? input?.path : undefined);
    if (typeof path !== 'string' || !path || path.length > 4096 || path.includes('://')) continue;
    let added = 0, removed = 0;
    if (typeof file.diff === 'string') {
      for (const [marker] of file.diff.matchAll(/^[+-](?=[1-9]\d*\|)/gm)) {
        if (marker === '+') added++; else removed++;
      }
    }
    const share = changes.activity && localPath(path) && (input?.path === undefined || localPath(input.path));
    const count = !changes.overflow && (added || removed);
    if (!share && !count) continue;
    const key = resolve(cwd, path);
    if (share) observeFile(changes, key, true, added, removed);
    if (!count) continue;
    changes.files.add(key);
    changes.added += added;
    changes.removed += removed;
    if (changes.files.size > 10_000 || changes.added > 1_000_000 || changes.removed > 1_000_000) {
      changes.overflow = true;
      changes.files.clear();
    }
  }
}

// OMP's Responses providers put the phase in TextSignatureV1. Commentary
// and partial answers can be in the *same* message as the final answer.
// Other providers can have plain text blocks with no phase or a legacy id.
function finalText(message) {
  if (message?.role !== 'assistant' || message.stopReason !== 'stop' ||
      message.stopDetails?.type === 'pause_turn' || !Number.isSafeInteger(message.timestamp) ||
      !Array.isArray(message.content)) return;
  let text, bytes = 0;
  for (const block of message.content) {
    if (block?.type === 'toolCall') return;
    if (block?.type !== 'text') continue;
    const { textSignature: signature } = block;
    if (signature !== undefined && typeof signature !== 'string') return;
    if (signature?.startsWith('{')) {
      let meta;
      try { meta = JSON.parse(signature); } catch { return; }
      if (meta.v !== 1 || typeof meta.id !== 'string') return;
      if (meta.phase === 'commentary' || meta.phase === 'partial_answer') continue;
      if (meta.phase !== undefined && meta.phase !== 'final_answer') return;
    }
    if (typeof block.text !== 'string') return;
    bytes += Buffer.byteLength(block.text) + (text === undefined ? 0 : 1);
    if (bytes > 24 * 1024) return;
    text = text === undefined ? block.text : `${text}\n${block.text}`;
  }
  if (!text?.trim() || /[\0\p{Cs}]/u.test(text)) return;
  // Withhold the whole answer for credential forms guarded by the repository
  // worker. Merely discussing sign-in, passwords or tokens is not a credential.
  if (/-----BEGIN [^-]*PRIVATE KEY|(?:api[_-]?key|password|access[_-]?token|secret)\s*[:=]\s*['"][^'"]{6}|\b(?:sk-|ghp_|github_pat_|xoxb-|AKIA)[a-z0-9_-]{12}/i.test(text)) return;
  return text;
}

// agent_end contains session history, not just the new messages. turn_end
// and that history carry separate copies. Keep only a witness until the
// loop really settles; never cache a candidate response or a message object.
function witness(message, text) {
  return createHash('sha256').update(`${message.timestamp}\0${message.responseId ?? ''}\0`).update(text).digest('hex');
}

function serve(path, handle) {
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
        socket.end(JSON.stringify(await handle(request)) + '\n');
      } catch { socket.destroy(); }
    });
  });
  server.maxConnections = 8;
  server.on('error', () => server.close());
  server.listen(path);
  server.unref();
  return server;
}

// Node's net server does not authenticate Windows pipe clients. Use private
// stdio to the native bridge; never expose an unauthenticated TCP listener.
function windowsBridge(handle, warn) {
  const exe = process.env.HASTE_OMP_BRIDGE;
  if (!/^[a-z]:[\\/].*[\\/]haste\.exe$/i.test(exe ?? '')) throw Error('Missing HASTE_OMP_BRIDGE');
  const child = spawn(exe, ['omp-bridge'], { windowsHide: true, stdio: ['pipe', 'pipe', 'ignore'] });
  let closed = false;
  const bridge = {
    listening: false,
    close() {
      if (closed) return;
      closed = true;
      bridge.listening = false;
      child.stdin.end();
    },
  };
  function failed() {
    if (closed) return;
    bridge.close();
    warn();
  }
  child.on('error', failed);
  child.on('exit', failed);
  child.stdin.on('error', failed);
  child.stdout.on('error', failed);
  child.stdout.setEncoding('utf8');
  createInterface({ input: child.stdout, crlfDelay: Infinity }).on('line', async line => {
    if (closed) return;
    if (!bridge.listening) {
      if (line !== 'ready') return failed();
      bridge.listening = true;
      return;
    }
    try {
      const request = JSON.parse(line);
      if (request.v !== 1) return failed();
      const reply = await handle(request);
      if (!closed) child.stdin.write(JSON.stringify(reply) + '\n');
    } catch { failed(); }
  });
  return bridge;
}

export default function haste(pi) {
  if (!['darwin', 'win32'].includes(process.platform)) return;
  let server, ctx, session, instance, revision, updated, active, result, pending;
  let lastTurn, answer;
  const allowStop = process.env.HASTE_ALLOW_STOP === '1';
  const sharePR = process.env.HASTE_SHARE_PR === '1';
  let detail, selectedChild, sending, stopping, passed, failed, artifact;
  const workers = new Map();
  const reportingWorkers = new Set();
  const changes = { files: new Set(), added: 0, removed: 0, overflow: false,
    activity: process.env.HASTE_SHARE_FILES === '1' ? new Map() : null, moreFiles: false };
  const approvals = new Set();
  const questions = new Set();
  const steps = [];
  const touch = () => { answer = undefined; revision = randomUUID(); updated = Date.now(); };
  const invalidateAnswer = () => {
    lastTurn = undefined;
    if (answer !== undefined) touch();
  };
  const current = (who = ctx) => ctx && who.agent.kind === 'main' && who.agent.id === ctx.agent.id &&
    session === who.sessionManager.getSessionId() && session === ctx.sessionManager.getSessionId();
  const clearEvidence = () => {
    steps.length = 0;
    reportingWorkers.clear();
    changes.activity?.clear();
    changes.moreFiles = false;
    changes.files.clear();
    changes.added = changes.removed = 0;
    changes.overflow = false;
    passed = failed = artifact = null;
  };
  const milestone = step => {
    if (steps.at(-1) === step) return;
    if (steps.length === 3) steps.shift();
    steps.push(step);
  };
  const worker = (who, state, start) => parents.get(who.agent.parentId)?.update(who, state, start);
  const update = (who, state, start) => {
    const { id, name } = who.agent;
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
      workers.set(id, { run, name: label(name) || 'Worker', model: model(who), state });
    }
    // A worker still running across a prompt boundary can update its status,
    // but only a new run may supply evidence for the new prompt.
    if (state !== 'working') reportingWorkers.delete(id);
    else if (start && active) reportingWorkers.add(id);
    if (previous?.state !== state && !pending) touch();
  };
  function snapshot() {
    if (!current()) throw Error('Session changed');
    const children = [...workers.values()];
    const blocked = approvals.size > 0 || ctx.getPendingToolApprovals?.().length > 0 || ctx.getPendingPlanReview?.();
    const idle = ctx.isIdle();
    const queued = ctx.hasPendingMessages();
    // An observed queue invalidates the previous result even if later emptied.
    if (queued || (!active && !idle)) invalidateAnswer();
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
    if (evidence && changes.files.size) {
      evidence.changes = { files: changes.files.size, added: changes.added, removed: changes.removed };
    }
    if (evidence && changes.activity?.size) {
      evidence.files = [];
      for (const row of changes.activity.values()) {
        evidence.files.push(row.added > 1_000_000 || row.removed > 1_000_000 ? { name: row.name, edited: true } : row);
      }
      evidence.files.sort((a, b) => b.edited - a.edited);
      if (changes.moreFiles) evidence.more_files = true;
    }
    // Read the live session name, not the picker label (which can be a prompt).
    // A rename alone does not change the question or invalidate its reply.
    const name = label(pi.getSessionName?.());
    const title = name && !/[@]|www\.|\b(?:bearer\b|sk-|ghp_|github_pat_|xoxb-)|\S{49}/iu.test(name) ? name : null;
    return { v: 1, instance, revision, updated_ms: updated, title, model: model(ctx), project: label(basename(ctx.cwd)),
      state, action, workers: children, progress, evidence,
      question: action === 'answer' ? pending.question : null,
      choices: action === 'answer' ? pending.choices : [] };
  }
  async function handle(request) {
    if (request.op === 'read') return snapshot();
    if (request.op === 'read_answer') {
      if (request.automatic || !current() || request.instance !== instance || request.revision !== revision ||
          answer === undefined || selectedChild || snapshot().state !== 'finished') return { status: 'stale' };
      return { v: 1, instance, revision, answer };
    }
    return { status: await deliver(request) };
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
    if (ctx) parents.delete(ctx.agent.id);
    ctx = who;
    parents.set(ctx.agent.id, { update, observeWorkerResult });
    session = ctx.sessionManager.getSessionId();
    instance = randomUUID();
    lastTurn = undefined;
    active = selectedChild = sending = stopping = false;
    questions.clear();
    clearEvidence();
    result = 'idle';
    detail = null;
    touch();
    if (server) return;
    const warn = () => who.ui.notify('Haste could not connect to this session.', 'warning');
    try {
      if (process.platform === 'win32') {
        server = windowsBridge(handle, warn);
        return;
      }
      const uid = process.getuid();
      const dir = `/private/tmp/haste-omp-${uid}`;
      mkdirSync(dir, { recursive: true, mode: 0o700 });
      const info = lstatSync(dir);
      if (!info.isDirectory() || info.uid !== uid || (info.mode & 0o077)) throw Error();
      const path = `${dir}/${process.pid}.sock`;
      try { unlinkSync(path); } catch (e) { if (e.code !== 'ENOENT') throw e; }
      server = serve(path, handle);
    } catch { warn(); }
  }
  for (const name of ['session_start', 'session_switch', 'session_branch', 'session_tree', 'session_clear']) pi.on(name, reset);
  pi.on('session_shutdown', (_, who) => {
    if (who.agent.kind === 'sub') { worker(who); return; }
    pending?.finish();
    if (ctx) parents.delete(ctx.agent.id);
    ctx = lastTurn = answer = undefined;
    server?.close();
    server = undefined;
  });
  pi.on('input', (_, who) => {
    if (current(who)) invalidateAnswer();
  });
  pi.on('before_agent_start', (event, who) => {
    // Dequeued user work may start inside a continuing agent loop.
    if (!current(who) || event.reason !== 'prompt') return;
    invalidateAnswer();
    if (!active) return;
    clearEvidence();
    touch();
  });
  pi.on('agent_start', (_, who) => {
    if (who.agent.kind === 'sub') { worker(who, 'working', true); return; }
    if (!current(who)) return;
    for (const [id, child] of workers) {
      if (child.state !== 'working') workers.delete(id);
    }
    ctx = who;
    lastTurn = undefined;
    active = true;
    sending = stopping = false;
    questions.clear();
    clearEvidence();
    milestone('Started');
    detail = null;
    touch();
  });
  pi.on('turn_start', (_, who) => {
    if (current(who)) invalidateAnswer();
  });
  pi.on('turn_end', ({ message, toolResults }, who) => {
    if (!current(who) || !active) return;
    const text = !stopping && !toolResults.length && !who.hasPendingMessages() && finalText(message);
    lastTurn = text ? witness(message, text) : undefined;
  });
  pi.on('agent_end', (event, who) => {
    // OMP also emits agent_end when pausing for a retry, queue or worker.
    if (event.willContinue || event.awaitingAsyncWork) {
      if (current(who) && who.hasPendingMessages()) invalidateAnswer();
      return;
    }
    const last = event.messages.at(-1);
    const stop = last?.stopReason;
    // An expired OMP time limit can end the loop on the user's message
    // before a provider request. There is no completed turn to review.
    const state = stop === 'aborted' ? 'cancelled' : stop === 'stop' ? 'finished' : 'failed';
    if (who.agent.kind === 'sub') { worker(who, state); return; }
    if (!current(who) || !active) return;
    const text = lastTurn && !stopping && !who.hasPendingMessages() && finalText(last);
    pending?.finish();
    active = false;
    approvals.clear();
    result = stopping && !['stop', 'aborted', 'error'].includes(stop) ? 'unknown' : state;
    sending = stopping = false;
    questions.clear();
    detail = null;
    touch();
    if (text && witness(last, text) === lastTurn) answer = text;
    lastTurn = undefined;
  });
  pi.on('agent_view_changed', (event, who) => {
    if (!current(who) || selectedChild === !!event.agentId) return;
    selectedChild = !!event.agentId;
    touch();
  });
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
    pi.on(name, (event, who) => {
      if (!current(who)) return;
      const key = event.approvalId ?? event.reviewId;
      if (approvals.has(key) === open) return;
      if (open) approvals.add(key); else approvals.delete(key);
      touch();
    });
  }
  const editing = name => ['edit', 'apply_patch', 'write', 'ast_edit'].includes(name);
  const reading = name => ['read', 'find', 'grep', 'glob'].includes(name);
  pi.on('tool_call', (event, who) => {
    if (!current(who) || !active) return;
    if (event.toolName === 'ask') questions.add(event.toolCallId);
    detail = editing(event.toolName) ? 'editing' : reading(event.toolName) ? 'reading' : 'tool';
    touch();
  });
  function observeWorkerResult(event, who) {
    if (!current() || !reportingWorkers.has(who.agent.id)) return;
    if (observeResult(event, who) && !pending) touch();
  }
  function observeResult(event, who) {
    if (changes.activity && event.toolName === 'read' && event.isError === false) {
      return observeRead(changes, event, who.cwd);
    }
    if (editing(event.toolName) || ['bash', 'eval', 'task'].includes(event.toolName)) {
      // A later write or arbitrary command can invalidate a reported result.
      // Never inspect command text or parse test summaries out of tool output.
      passed = failed = null;
      if (event.isError === false && editing(event.toolName) && !event.details?.rejected &&
          !event.details?.errorKind && event.details?.applied !== false &&
          (event.toolName !== 'ast_edit' || event.details?.applied === true)) {
        milestone('Edited');
        observeEdits(changes, event, who.cwd);
      }
      return true;
    }
    return false;
  }
  pi.on('tool_result', (event, who) => {
    if (who.agent.kind === 'sub') {
      parents.get(who.agent.parentId)?.observeWorkerResult(event, who);
      return;
    }
    if (!current(who) || !active) return;
    questions.delete(event.toolCallId);
    observeResult(event, who);
    if (event.isError === false && reading(event.toolName)) milestone('Read');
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
