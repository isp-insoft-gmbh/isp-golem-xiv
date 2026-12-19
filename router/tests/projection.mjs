// Count logical SQLite row mutations, not simulated Cloudflare billing units.
import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {DatabaseSync} from 'node:sqlite';
import {Coordinator} from '../src/coordinator.js';

const db = new DatabaseSync(':memory:');
const ctx = {storage: {sql: {exec(sql, ...params) {
  const rows = db.prepare(sql).all(...params);
  return Object.assign(rows, {toArray: () => rows});
}}, transactionSync: fn => { db.exec('BEGIN'); try { fn(); db.exec('COMMIT'); } catch (error) { db.exec('ROLLBACK'); throw error; } }}};
const records = Array.from({length: 32}, (_, i) => ({id: randomUUID(), generation: randomUUID(), state: 'bound', dispatched: true, run_id: i + 1, attempt: 1, resource: `repo-${i % 10}`}));
let coordinator = new Coordinator(ctx, {});
const changes = () => db.prepare('SELECT total_changes() AS n').get().n;
function sync(sha, expected) {
  coordinator.queue = {records};
  coordinator.sha = sha;
  const before = changes();
  coordinator.project();
  assert.equal(changes() - before, expected);
}
sync('initial', 32);
sync('initial', 0);
coordinator = new Coordinator(ctx, {}); // Cold object, retained SQL.
sync('initial', 0);
records[1].state = 'terminal';
sync('transition', 1);
const row = records.pop();
const binding = {request_id: row.id, generation: row.generation, run_id: row.run_id, attempt: 1};
assert.ok(coordinator.sessionBound(binding));
sync('retired', 1);
assert.ok(!coordinator.sessionBound(binding));
// A queued run sharing an occupied seat cannot advance, even across repos.
coordinator.queue = {records: [records[0], {...records[1], resource: 'another-repo', seat: 'member', state: 'pending', dispatched: false, run_id: null}]};
records[0].seat = 'member';
coordinator.api = () => assert.fail('blocked queue should not poll Actions for legacy runs');
await coordinator.advance();
// A seat paused for provider quota holds its queued run the same way; the pause is not a blocker row.
coordinator.queue = {records: [{...records[2], seat: 'member', state: 'pending', dispatched: false, run_id: null, attempt: null}], paused: {member: Date.now() + 60000}};
await coordinator.advance();

// The minute cron still reads the authority; the fallback alarm is for known or uncertain work.
let alarms = 0;
ctx.storage.setAlarm = async () => { alarms++; };
coordinator.connect = async () => {};
coordinator.load = async () => { coordinator.queue = {records: []}; };
await coordinator.alarm();
assert.equal(alarms, 0, 'a confirmed empty journal must not perpetuate an alarm');
coordinator.load = async () => { coordinator.queue = {records: [records[0]]}; };
coordinator.reconcile = async () => { assert.equal(alarms, 1, 'arm recovery before working'); };
await coordinator.alarm();
assert.equal(alarms, 1, 'one fallback per active alarm');
coordinator.load = async () => { throw new Error('journal unavailable'); };
await assert.rejects(coordinator.operate({action:'tick'}), /journal unavailable/);
assert.ok(alarms > 1, 'unknown is not empty');
const beforeBusy = alarms;
coordinator.waiters = 16;
await assert.rejects(coordinator.alarm());
assert.equal(alarms, beforeBusy + 1, 'a busy serial queue cannot lose the fallback');
db.close();
