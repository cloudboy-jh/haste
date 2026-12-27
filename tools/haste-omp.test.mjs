import assert from 'node:assert/strict';
import { createConnection } from 'node:net';
import test from 'node:test';
import haste from './haste-omp.mjs';

const artifact = 'https://github.com/test-owner/example.repo/pull/42';
const mac = { skip: process.platform !== 'darwin' };

// Exercise the extension via the same event handlers and Unix socket as OMP.
// Invoke tool handlers directly, without relying on provider schema enforcement.
function terminal(t, { stop = false, share = false } = {}) {
  const events = new Map();
  const tools = new Map();
  const ctx = {
    mode: 'tui', cwd: '/private/hidden/project', agent: { kind: 'main', id: 'root' },
    sessionManager: { getSessionId: () => 'original' },
    isIdle: () => false, hasPendingMessages: () => false,
    ui: { notify: message => assert.fail(message) },
  };
  const previous = { HASTE_ALLOW_STOP: process.env.HASTE_ALLOW_STOP, HASTE_SHARE_PR: process.env.HASTE_SHARE_PR };
  if (stop) process.env.HASTE_ALLOW_STOP = '1'; else delete process.env.HASTE_ALLOW_STOP;
  if (share) process.env.HASTE_SHARE_PR = '1'; else delete process.env.HASTE_SHARE_PR;
  const field = type => ({ type, optional: () => ({ type, optional: true }) });
  try {
    haste({
      on: (name, handler) => events.set(name, handler),
      registerTool: tool => tools.set(tool.name, tool),
      zod: { object: shape => shape, string: () => field(String), number: () => field(Number), array: item => [item] },
      sendUserMessage: () => assert.fail('Stop must never become a prompt'),
    });
  } finally {
    for (const [key, value] of Object.entries(previous)) {
      if (value === undefined) delete process.env[key]; else process.env[key] = value;
    }
  }
  const emit = (name, data = {}) => events.get(name)(data, ctx);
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
