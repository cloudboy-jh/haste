import assert from 'node:assert/strict';
import { createConnection } from 'node:net';
import test from 'node:test';
import haste from './haste-omp.mjs';

const artifact = 'https://github.com/test-owner/example.repo/pull/42';
const mac = { skip: process.platform !== 'darwin' };

// Exercise the extension via the same event handlers and Unix socket as OMP.
// Invoke tool handlers directly, without relying on provider schema enforcement.
function terminal(t, { stop = false, share = false, files = false, send } = {}) {
  const events = new Map();
  const tools = new Map();
  const ctx = {
    mode: 'tui', cwd: '/private/hidden/project', agent: { kind: 'main', id: 'root' },
    sessionManager: { getSessionId: () => 'original' },
    isIdle: () => false, hasPendingMessages: () => false,
    ui: { notify: message => assert.fail(message) },
  };
  const previous = { HASTE_ALLOW_STOP: process.env.HASTE_ALLOW_STOP, HASTE_SHARE_PR: process.env.HASTE_SHARE_PR,
    HASTE_SHARE_FILES: process.env.HASTE_SHARE_FILES };
  if (stop) process.env.HASTE_ALLOW_STOP = '1'; else delete process.env.HASTE_ALLOW_STOP;
  if (share) process.env.HASTE_SHARE_PR = '1'; else delete process.env.HASTE_SHARE_PR;
  if (files) process.env.HASTE_SHARE_FILES = '1'; else delete process.env.HASTE_SHARE_FILES;
  const field = type => ({ type, optional: () => ({ type, optional: true }) });
  try {
    haste({
      on: (name, handler) => events.set(name, handler),
      getSessionName: () => ctx.name,
      registerTool: tool => tools.set(tool.name, tool),
      zod: { object: shape => shape, string: () => field(String), number: () => field(Number), array: item => [item] },
      sendUserMessage: send ?? (() => assert.fail('A read or stop must never become a prompt')),
    });
  } finally {
    for (const [key, value] of Object.entries(previous)) {
      if (value === undefined) delete process.env[key]; else process.env[key] = value;
    }
  }
  const emit = (name, data = {}, who = ctx) => events.get(name)(data, who);
  t.after(() => emit('session_shutdown'));
  emit('session_start');
  emit('agent_start');
  const report = (data, who = ctx) => tools.get('haste_report').execute('id', data, undefined, undefined, who);
  return { emit, ctx, report };
}

async function request(fields = { op: 'read' }) {
  const socket = createConnection(`/private/tmp/haste-omp-${process.getuid()}/${process.pid}.sock`);
  socket.setEncoding('utf8');
  socket.write(JSON.stringify({ v: 1, ...fields }) + '\n');
  let result = '';
  for await (const chunk of socket) result += chunk;
  return JSON.parse(result);
}

const abort = ({ instance, revision }, text = 'stop') => request({ instance, revision, op: 'stop', text });
const readAnswer = ({ instance, revision }) => request({ instance, revision, op: 'read_answer' });
const assistant = text => ({ role: 'assistant', stopReason: 'stop', timestamp: 121,
  content: [{ type: 'text', text }] });
const endTurn = (emit, message, who) => emit('turn_end', { message, toolResults: [] }, who);

test('a read returns only final main text and leaves the exact follow-up usable once', mac, async t => {
  const sent = [];
  const { emit, ctx } = terminal(t, { send: text => sent.push(text) });
  const child = { ...ctx, agent: { kind: 'sub', id: 'child', parentId: 'root' } };
  emit('agent_start', {}, child);
  const childResult = assistant('child-only');
  endTurn(emit, childResult, child);
  emit('agent_end', { messages: [childResult] }, child);
  const messages = [{ role: 'user', content: 'prompt-only' }, assistant('earlier-only'),
    { role: 'toolResult', content: [{ type: 'text', text: 'tool-only' }] }];
  const phase = (text, phase) => ({ type: 'text', text, textSignature: JSON.stringify({ v: 1, id: 'm', phase }) });
  const message = { ...assistant(''), credentialId: 145, content: [
    phase('commentary-only', 'commentary'), { type: 'thinking', thinking: 'thinking-only' },
    phase('partial-only', 'partial_answer'), { type: 'image', data: 'image-only' },
    phase('  Line 1', 'final_answer'), phase('Line 2\n', 'final_answer'),
  ] };
  endTurn(emit, message);
  assert.equal((await readAnswer(await request())).status, 'stale');
  emit('agent_end', { messages: [...messages, structuredClone(message)] });
  ctx.isIdle = () => true;
  const done = await request();
  const { instance, revision } = done;
  assert.equal(done.action, 'follow_up');
  assert.doesNotMatch(JSON.stringify(done), /-only|Line 1|Line 2|credential/);
  for (const bad of [{ instance }, { revision }, { instance: 'other', revision }, { instance, revision: 'old' }]) {
    assert.deepEqual(await readAnswer(bad), { status: 'stale' });
  }
  assert.equal((await request({ instance, revision, op: 'read_answer', automatic: true })).status, 'stale');
  const expected = { v: 1, instance, revision, answer: '  Line 1\nLine 2\n' };
  assert.deepEqual(await readAnswer(done), expected);
  assert.deepEqual(await readAnswer(done), expected);
  assert.deepEqual(await request(), done);
  const send = () => request({ instance, revision, op: 'follow_up', text: 'Run it again' });
  assert.equal((await send()).status, 'accepted');
  assert.equal((await readAnswer(done)).status, 'stale');
  assert.equal((await send()).status, 'stale');
  assert.deepEqual(sent, ['Run it again']);
});

test('agent_end never searches session history or treats a nonterminal message as final', mac, async t => {
  const { emit, ctx } = terminal(t);
  ctx.isIdle = () => true;
  const previous = assistant('previous');
  for (const message of [
    ...['error', 'aborted', 'toolUse', 'length', undefined].map(stopReason => ({ ...previous, stopReason })),
    { ...previous, role: 'toolResult' }, { ...previous, role: 'user' },
    { ...previous, stopDetails: { type: 'pause_turn' } },
    { ...previous, content: [...previous.content, { type: 'toolCall', arguments: { text: 'private' } }] },
    { ...previous, content: [{ type: 'thinking', text: 'private' }] },
    { ...previous, content: [{ type: 'text', text: 'partial', textSignature: '{"v":1,"id":"a","phase":"partial_answer"}' }] },
    { ...previous, content: [{ type: 'text', text: 'unknown', textSignature: '{bad' }] },
    assistant(''), assistant('\n  '), assistant('no\0data'), assistant('é'.repeat(12289)),
    assistant('-----BEGIN PRIVATE KEY-----'), assistant('access_token = "abc123abc123"'),
  ]) {
    emit('agent_start');
    endTurn(emit, message);
    emit('agent_end', { messages: [previous, message] });
    assert.deepEqual(await readAnswer(await request()), { status: 'stale' });
  }
  for (const tail of [previous, { role: 'toolResult', content: 'private' }, { ...assistant('new'), timestamp: 120 }]) {
    emit('agent_start');
    endTurn(emit, assistant('new'));
    emit('agent_end', { messages: [tail] });
    assert.equal((await readAnswer(await request())).status, 'stale');
  }
  emit('agent_start');
  emit('agent_end', { messages: [previous] });
  assert.equal((await readAnswer(await request())).status, 'stale');
});

test('an expired session ending on a follow-up cannot report success or return the prior answer', mac, async t => {
  const { emit, ctx } = terminal(t);
  ctx.isIdle = () => true;
  const previous = assistant('Coffee');
  endTurn(emit, previous);
  emit('agent_end', { messages: [previous] });
  const original = await request();
  assert.equal((await readAnswer(original)).answer, 'Coffee');

  emit('agent_start');
  emit('agent_end', { messages: [previous, { role: 'user', content: 'Which varieties?' }] });
  const expired = await request();
  assert.equal(expired.state, 'failed');
  assert.equal(expired.action, null);
  assert.equal((await readAnswer(expired)).status, 'stale');
  assert.equal((await readAnswer(original)).status, 'stale');
});

test('a paused loop is not a final and a new prompt cannot revive its old answer', mac, async t => {
  const { emit, ctx } = terminal(t);
  const old = assistant('old');
  ctx.isIdle = () => true;
  endTurn(emit, old);
  emit('agent_end', { messages: [old], willContinue: true, awaitingAsyncWork: true });
  const paused = await request();
  assert.equal(paused.state, 'working');
  assert.equal((await readAnswer(paused)).status, 'stale');
  emit('before_agent_start', { reason: 'prompt' });
  emit('agent_end', { messages: [old] });
  assert.equal((await readAnswer(await request())).status, 'stale');
  emit('agent_start');
  endTurn(emit, old);
  ctx.hasPendingMessages = () => true;
  emit('agent_end', { messages: [old], willContinue: true });
  ctx.hasPendingMessages = () => false;
  emit('agent_end', { messages: [old] });
  assert.equal((await readAnswer(await request())).status, 'stale');
  for (const invalidate of [
    () => emit('input', { source: 'interactive', text: 'private' }),
    () => emit('before_agent_start', { reason: 'prompt' }),
    () => emit('agent_start'),
    () => emit('session_branch', { reason: 'branch' }),
    () => emit('session_tree'),
    () => emit('session_switch', { reason: 'resume' }),
    () => emit('session_clear'),
    async () => {
      ctx.hasPendingMessages = () => true;
      assert.equal((await request()).state, 'working');
      ctx.hasPendingMessages = () => false;
    },
    () => { emit('session_shutdown', { reason: 'reload' }); emit('session_start'); },
  ]) {
    emit('agent_start');
    endTurn(emit, old);
    emit('agent_end', { messages: [old] });
    const done = await request();
    assert.equal((await readAnswer(done)).answer, 'old');
    await invalidate();
    emit('agent_end', { messages: [old] });
    assert.equal((await readAnswer(done)).status, 'stale');
    assert.equal((await readAnswer(await request())).status, 'stale');
  }
});

test('the boundary is UTF-8 bytes, not the encoded frame or the number of characters', mac, async t => {
  const { emit, ctx } = terminal(t);
  ctx.isIdle = () => true;
  for (const text of ['é'.repeat(12288), '\x01'.repeat(24576)]) {
    emit('agent_start');
    const message = assistant(text);
    endTurn(emit, message);
    emit('agent_end', { messages: [message] });
    assert.equal((await readAnswer(await request())).answer, text);
  }
});

test('live names follow renames without replacing the turn or exposing private labels', mac, async t => {
  const { ctx } = terminal(t);
  ctx.name = 'Restore split panes';
  const before = await request();
  assert.equal(before.title, ctx.name);
  ctx.name = 'Restore the last layout';
  const after = await request();
  assert.equal(after.title, ctx.name);
  assert.equal(after.revision, before.revision);
  for (ctx.name of [undefined, '/private/work', 'Bearer credentials', 'Fix ghp_secret', 'me@example.com']) {
    assert.equal((await request()).title, null);
  }
});

test('a normal opt-in never exposes stop or a repository link', mac, async t => {
  const { emit, ctx, report } = terminal(t);
  ctx.abort = () => assert.fail('No stop grant');
  emit('tool_result', { toolName: 'bash', isError: false, content: `42 passed ${artifact}`, input: 'private' });
  const turn = await request();
  assert.equal(turn.action, null);
  assert.equal((await abort(turn)).status, 'stale');
  await assert.rejects(report({ passed: 42, failed: 0, artifact }));
  assert.deepEqual((await request()).evidence, { steps: ['Started', 'Working'], passed: null, failed: null, artifact: null });
  await report({ passed: 0, failed: 2 });
  assert.equal((await request()).evidence.failed, 2);
});

test('abort requires the active main turn, exact text and a fresh one-use revision', mac, async t => {
  const { emit, ctx } = terminal(t, { stop: true });
  assert.equal((await request()).action, null);
  let aborted = 0;
  ctx.abort = () => { aborted++; };
  const original = await request();
  assert.equal(original.action, 'stop');
  assert.equal((await abort(original, 'stop ')).status, 'stale');
  ctx.hasPendingMessages = () => true;
  assert.equal((await abort(original)).status, 'stale');
  ctx.hasPendingMessages = () => false;
  ctx.getPendingPlanReview = () => ({ reviewId: 'local' });
  assert.equal((await request()).action, null);
  assert.equal((await abort(original)).status, 'stale');
  delete ctx.getPendingPlanReview;
  emit('tool_approval_requested', { approvalId: 'permission' });
  assert.equal((await request()).action, null);
  emit('tool_approval_resolved', { approvalId: 'permission' });
  emit('agent_view_changed', { agentId: 'child' });
  assert.equal((await request()).action, null);
  emit('agent_view_changed');
  assert.equal((await abort(original)).status, 'stale');
  const fresh = await request();
  const replies = await Promise.all([abort(fresh), abort(fresh)]);
  assert.deepEqual(replies.map(reply => reply.status).sort(), ['accepted', 'stale']);
  assert.equal(aborted, 1);
  const stopping = await request();
  assert.equal(stopping.action, null);
  assert.equal(stopping.state, 'working');
  emit('agent_end', { messages: [{ stopReason: 'aborted' }] });
  ctx.isIdle = () => true;
  assert.equal((await request()).state, 'cancelled');
});

test('only successful edit receipts from this turn and its workers contribute counts', mac, async t => {
  const { emit, ctx, report } = terminal(t);
  const child = { ...ctx, agent: { kind: 'sub', id: 'worker', parentId: 'root' } };
  const edit = { toolName: 'edit', isError: false, details: { path: 'secret.rs', diff: '-1|old\n+1|new\n+2|secret' } };
  emit('tool_result', { ...edit, isError: true });
  emit('tool_result', { ...edit, toolName: 'bash' });
  emit('tool_result', edit, child);
  assert.equal((await request()).evidence.changes, undefined);
  emit('tool_result', edit);
  await report({ passed: 1, failed: 0 });
  emit('agent_start', {}, child);
  emit('tool_result', { ...edit, details: { diff: '+1|aggregate', perFileResults: [
    { path: `${ctx.cwd}/secret.rs`, diff: ' 1|context\n-2|secret' },
    { path: 'another.rs', diff: '+10|secret' },
    { path: 'ignored', rejected: 'rejected', diff: '+1|ignored' },
  ] } }, child);
  emit('agent_end', { messages: [{ stopReason: 'stop' }] }, child);
  const turn = await request();
  assert.deepEqual(turn.evidence.changes, { files: 2, added: 3, removed: 2 });
  assert.equal(turn.evidence.passed, null);
  assert.equal(turn.workers[0].state, 'finished');
  assert.doesNotMatch(JSON.stringify(turn), /secret|another|private|hidden/);
  emit('tool_result', { toolName: 'read', isError: false, input: { path: 'visible.rs' } });
  assert.equal((await request()).evidence.files, undefined);
  emit('agent_start');
  emit('tool_result', edit, child);
  assert.equal((await request()).evidence.changes, undefined);
});

test('file sharing merges observed edits across workers without inventing churn for writes', mac, async t => {
  const { emit, ctx, report } = terminal(t, { files: true });
  const child = { ...ctx, cwd: `${ctx.cwd}/src`, agent: { kind: 'sub', id: 'worker', parentId: 'root' } };
  const read = path => ({ toolName: 'read', isError: false, input: { path } });
  emit('tool_result', read('docs/Notes 2.md:raw:1-10,:-2'));
  emit('tool_result', read('src/main.rs:L8+L2:raw'));
  emit('tool_result', { toolName: 'edit', isError: false, details: { path: 'src/main.rs', diff: '+1|hidden\n-2|hidden' } });
  await report({ passed: 1, failed: 0 });
  emit('agent_start', {}, child);
  emit('tool_result', { ...read('lib.rs'), details: { resolvedPath: `${child.cwd}/lib.rs` } }, child);
  assert.equal((await request()).evidence.passed, 1);
  emit('tool_result', { toolName: 'apply_patch', isError: false, details: { diff: '+1|aggregate', perFileResults: [
    { path: './main.rs', diff: '+2|hidden\n+3|hidden' },
    { path: '../test/main.rs', diff: '-22|hidden' },
    { path: 'rejected.rs', rejected: true, diff: '+1|hidden' },
    { path: 'failed.rs', errorKind: 'no_match', diff: '+1|hidden' },
  ] } }, child);
  emit('tool_result', { toolName: 'write', isError: false, details: { resolvedPath: `${child.cwd}/lib.rs` } }, child);
  emit('agent_end', { messages: [{ stopReason: 'stop' }] }, child);
  emit('tool_result', read('late.rs'), child);
  emit('tool_result', read('src/main.rs:conflicts'));
  emit('tool_result', { toolName: 'write', isError: false, input: { path: 'config.toml', content: '+1|hidden' } });
  const turn = await request();
  assert.deepEqual(turn.evidence.files, [
    { name: 'main.rs', edited: true, added: 3, removed: 1 },
    { name: 'lib.rs', edited: true },
    { name: 'main.rs', edited: true, added: 0, removed: 1 },
    { name: 'config.toml', edited: true },
    { name: 'Notes 2.md', edited: false },
  ]);
  assert.deepEqual(turn.evidence.changes, { files: 2, added: 3, removed: 2 });
  assert.equal(turn.evidence.passed, null);
  assert.equal(turn.evidence.more_files, undefined);
  assert.doesNotMatch(JSON.stringify(turn), /src|docs|private|hidden|failed\.rs|rejected|late/);
});

test('file sharing rejects sensitive, nonlocal, failed, preview and unstructured targets', mac, async t => {
  const { emit } = terminal(t, { files: true });
  const read = { toolName: 'read', isError: false };
  const edit = { toolName: 'edit', isError: false };
  for (const path of [
    '.env.local', '.npmrc', 'app.ENV', 'credentials.json', 'Secrets.swift', 'passwords', 'accessToken.js', 'private.txt',
    'id_rsa.pub', 'id_ed25519', 'client.pem', 'SERVER.key', 'signing.p12', 'key', 'API_KEY.txt', 'passwd', 'shadow',
    'github_pat_abc', 'a..b', ' leading', 'trailing ', 'tést.rs', 'x'.repeat(97), 'control\nname.txt', 'foo\\bar',
    'agent://worker/result.rs', 'https://example.org/page', 'www.example.org/index', 'archive.zip:inside/file.rs',
    'file.json?q=/other/file', 'docs/', '.', '..', 'docs/.', 'db.sqlite:users', 'one;dir/two', 'one,dir/two', 'bad.rs:unknown',
  ]) {
    emit('tool_result', { ...read, input: { path } });
    emit('tool_result', { ...edit, details: { path } });
  }
  emit('tool_result', { ...read, isError: true, input: { path: 'missing.rs' } });
  emit('tool_result', { ...read, input: { path: 'folder' }, details: { isDirectory: true } });
  emit('tool_result', { ...read, input: { path: 'local://file.rs' }, details: { resolvedPath: '/tmp/backing.rs' } });
  emit('tool_result', { ...read, details: { meta: { source: 'agent://worker' }, resolvedPath: '/tmp/worker.rs' } });
  emit('tool_result', { ...read, input: { path: 'target' }, details: { kind: 'url' } });
  emit('tool_result', { ...read, content: 'src/fake.rs', details: { displayContent: 'src/also-fake.rs' } });
  emit('tool_result', { ...read, toolName: 'grep', input: { path: 'search.rs' } });
  emit('tool_result', { ...edit, toolName: 'ast_edit', details: { applied: false, path: 'preview.rs', diff: '+1|hidden' } });
  emit('tool_result', { ...edit, isError: true, details: { path: 'failed.rs', diff: '+1|hidden' } });
  emit('tool_result', { ...edit, details: { path: 'service.key', diff: '+1|hidden' } });
  const { evidence } = await request();
  assert.deepEqual(evidence.changes, { files: 1, added: 1, removed: 0 });
  assert.equal(evidence.files, undefined);
  assert.equal(evidence.more_files, undefined);
});

test('file limit prioritizes edits and prompt boundaries exclude old worker receipts', mac, async t => {
  const { emit, ctx } = terminal(t, { files: true });
  const child = { ...ctx, agent: { kind: 'sub', id: 'worker', parentId: 'root' } };
  emit('agent_start', {}, child);
  for (let i = 0; i < 25; i++) {
    emit('tool_result', { toolName: 'read', isError: false, input: { path: `src/${i}.ts:10-` } }, child);
  }
  const edit = { toolName: 'edit', isError: false, details: { path: 'src/24.ts', diff: '+1|hidden' } };
  emit('tool_result', edit, child);
  const { evidence } = await request();
  assert.equal(evidence.more_files, true);
  assert.equal(evidence.files.length, 24);
  assert.deepEqual(evidence.files[0], { name: '24.ts', edited: true, added: 1, removed: 0 });
  emit('before_agent_start', { reason: 'prompt' });
  emit('before_provider_request', {}, child);
  emit('tool_result', edit, child);
  assert.deepEqual((await request()).evidence, { steps: ['Working'], passed: null, failed: null, artifact: null });
  emit('tool_result', { toolName: 'read', isError: false, details: { meta: { source: 'src/new.svg:img' } } });
  assert.deepEqual((await request()).evidence.files, [{ name: 'new.svg', edited: false }]);
  emit('agent_start');
  assert.equal((await request()).evidence.files, undefined);
});

test('a completed turn cannot retain an unresolved approval event', mac, async t => {
  const { emit, ctx } = terminal(t);
  emit('plan_review_requested', { reviewId: 'old' });
  assert.equal((await request()).state, 'waiting');
  emit('agent_end', { messages: [{ stopReason: 'stop' }] });
  ctx.isIdle = () => true;
  const done = await request();
  assert.equal(done.state, 'finished');
  emit('plan_review_resolved', { reviewId: 'old' });
  emit('agent_view_changed');
  assert.equal((await request()).revision, done.revision);
});

test('bounded reports and actual milestones stay local to the reporting turn', mac, async t => {
  const { emit, ctx, report } = terminal(t, { share: true });
  for (const invalid of [
    {}, { passed: 1 }, { passed: 1, failed: -1 }, { passed: 1.5, failed: 0 }, { passed: 1_000_001, failed: 0 },
    { artifact: artifact + '?token=secret' }, { artifact: artifact.replace('example.repo', '..') },
    { artifact: artifact.replace('github.com', 'github.com@evil.example') }, { artifact: '/private/file' },
  ]) await assert.rejects(report(invalid));
  await assert.rejects(report({ artifact }, { ...ctx, agent: { kind: 'sub', id: 'worker' } }));
  emit('tool_result', { toolName: 'edit', isError: true });
  assert.deepEqual((await request()).evidence.steps, ['Started', 'Working']);
  emit('tool_result', { toolName: 'read', isError: false });
  emit('tool_result', { toolName: 'edit', isError: false });
  await report({ passed: 12, failed: 1, artifact });
  const turn = await request();
  assert.deepEqual(turn.evidence, { steps: ['Edited', 'Tests', 'PR', 'Working'], passed: 12, failed: 1, artifact });
  assert.doesNotMatch(JSON.stringify(turn), /private|hidden/);
  assert.equal(turn.action, null);
  emit('tool_result', { toolName: 'write', isError: false });
  assert.equal((await request()).evidence.passed, null);
  await report({ passed: 14, failed: 0 });
  emit('agent_end', { messages: [{ stopReason: 'stop' }] });
  ctx.isIdle = () => true;
  const done = await request();
  assert.equal(done.evidence.steps.at(-1), 'Finished');
  assert.equal(done.evidence.passed, 14);
  assert.equal(done.evidence.artifact, artifact);
  emit('agent_start');
  assert.deepEqual((await request()).evidence, { steps: ['Started', 'Working'], passed: null, failed: null, artifact: null });
});
