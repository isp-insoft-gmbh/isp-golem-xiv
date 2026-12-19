// Exercise the real coordinator response reader and deadline without wall-clock sleeps.
import assert from 'node:assert/strict';
import {mock} from 'node:test';
import {Coordinator} from '../src/coordinator.js';

const coordinator = new Coordinator({storage:{sql:{exec() {}}}}, {});
const original = globalThis.fetch;
const limit = 524288;
let signal;
function call(stream, status = 200) {
  coordinator.calls = 0;
  coordinator.deadline = Date.now() + 25000;
  globalThis.fetch = async (_, options) => {
    signal = options.signal;
    return new Response(stream(), {status});
  };
  return coordinator.api('/fixture');
}
try {
  mock.timers.enable({apis:['setTimeout']});
  const value = 'a'.repeat(limit - 6) + '🦀';
  const bytes = new TextEncoder().encode(JSON.stringify(value));
  assert.equal(bytes.length, limit);
  assert.equal(await call(() => new ReadableStream({start(c) {
    for (let i = 0; i < bytes.length - 3; i += 8192) c.enqueue(bytes.subarray(i, Math.min(i + 8192, bytes.length - 3)));
    c.enqueue(bytes.subarray(-3)); c.close();
  }})), value);
  mock.timers.tick(10001);
  assert.equal(signal.aborted, false, 'completed request releases its timeout');
  await assert.rejects(call(() => new Uint8Array(limit + 1)), error => error.status === 413);
  mock.timers.tick(10001);
  assert.equal(signal.aborted, false, 'failed reads release their timeout too');
  const stalled = call(() => new ReadableStream({start(c) {
    signal.addEventListener('abort', () => c.error(new Error('aborted fixture body')), {once:true});
  }}));
  mock.timers.tick(10001);
  await assert.rejects(stalled, /aborted fixture body/);
} finally { globalThis.fetch = original; mock.timers.reset(); }

// A due retry starts only with room for its next persisted step; otherwise a later tick resumes it.
const promoter = new Coordinator({storage:{sql:{exec() {}}}}, {});
promoter.api = () => assert.fail('promotion must not start without headroom');
const due = {id:'00000000-0000-4000-8000-000000000001', state:'terminal', retry:{state:'pending', class:'transient', at:1, retry_attempt:1, quota_resumed:false}};
promoter.queue = {records:[due, {...due, id:'00000000-0000-4000-8000-000000000002', retry:{...due.retry, at:Date.now() + 60000}}]};
promoter.calls = 36;
await promoter.promote();
promoter.queue.records.shift();
promoter.calls = 0;
await promoter.promote(); // Not yet due.
assert.equal(promoter.queue.records[0].retry.state, 'pending');
