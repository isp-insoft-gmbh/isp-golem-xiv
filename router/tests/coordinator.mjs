// Standalone real SQLite DO tests, independent of Wasm builds.
// node router/tests/coordinator.mjs [absolute miniflare module path] [--runner-contract]
// --runner-contract additionally compiles the actual native audit publisher in OS temp.
import assert from 'node:assert/strict';
import {createHash, generateKeyPairSync, randomUUID} from 'node:crypto';
import {copyFile, mkdtemp, mkdir, readFile, rm, writeFile} from 'node:fs/promises';
import {fileURLToPath, pathToFileURL} from 'node:url';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {spawn} from 'node:child_process';
import {createServer} from 'node:http';

const miniflarePath = process.argv.slice(2).find(argument => !argument.startsWith('--'));
const {Miniflare, Response: RuntimeResponse} = await import(miniflarePath ? pathToFileURL(miniflarePath).href : 'miniflare');
const Answer = RuntimeResponse ?? Response;
const source = await readFile(new URL('../src/coordinator.js', import.meta.url), 'utf8');
const runtime = await readFile(new URL('../src/runtime.js', import.meta.url), 'utf8');
const key = generateKeyPairSync('rsa', {modulusLength: 2048}).privateKey.export({type: 'pkcs8', format: 'pem'});
const ops = '/repos/isp-insoft-gmbh/isp-golem-xiv-ops';
const repository = 'isp-insoft-gmbh/isp-golem-xiv-test-queue';
const head = 'a'.repeat(40);
const startedAt = '2026-11-13T01:00:00Z';
const completedAt = '2026-11-13T01:00:42Z';
const gitBlobSha = text => { const body = Buffer.from(text, 'utf8'); return createHash('sha1').update(Buffer.concat([Buffer.from(`blob ${body.length}\0`), body])).digest('hex'); };
// A retirement receipt is a blob holding the request tag's id.
const receipt = tag => gitBlobSha(`${tag}\n`);
const json = (status, value = {}) => new Answer(status === 204 ? null : JSON.stringify(value), {status, headers: {'Content-Type': 'application/json'}});
function request(seat = 'member', golem = 'hello', extra = {}) {
  return {version: 2, delivery_id: randomUUID(), repository_id: 99, repository, head_sha: head, golem, issue_number: 1, comment_id: 100, actor_id: 42, actor_login: 'member', seat_login: seat, provider: 'anthropic', harness: 'claude', model: null, timeout_seconds: 1800, instructions: 'fixture', check_run_id: 10, trigger: 'mention', branch: `golems/${golem}`, verify: null, owner: null, ...extra};
}
class Fixture {
  constructor() {
    this.refs = new Map();
    this.tags = new Map();
    this.blobs = new Map();
    this.trunk = head;
    this.runs = new Map();
    this.dispatches = [];
    this.repositories = new Map([[repository, {status: 200, body: {id: 99, full_name: repository}}]]);
    this.repositoryGets = [];
    this.checkGets = [];
    this.reactions = [];
    this.checks = [];
    this.checkState = new Map();
    this.cancels = [];
    this.counter = 1;
    this.index = null;
    this.dispatchStatus = 204;
    this.failWrite = null;
    this.puts = [];
  }
  sha() { return (this.counter++).toString(16).padStart(40, '0'); }
  // The object a ref finally points at, following annotated tags.
  root(sha) {
    for (let seen = 0; seen < 8; seen++) {
      if (this.blobs.has(sha)) return {type: 'blob', sha};
      const tag = this.tags.get(sha);
      if (!tag) return {type: 'commit', sha};
      if (tag.object.type !== 'tag') return tag.object;
      sha = tag.object.sha;
    }
    return {type: 'commit', sha};
  }
  rootType(sha) { return this.root(sha).type; }
  // A runner pin: trunk moves to a commit with different workflow files.
  pin() { this.trunk = 'c'.repeat(40); }
  queue() { return JSON.parse(Buffer.from(this.index.content, 'base64')); }
  row(id) { return this.queue().records.find(row => row.id === id); }
  // A crash boundary: `refused` never reaches GitHub; `lost` applies the call and loses its response.
  async github(req) {
    const fault = this.fault?.method === req.method && this.fault.path.test(new URL(req.url).pathname) ? this.fault : null;
    if (fault) this.fault = null;
    if (fault?.mode === 'refused') { this.apiCalls = (this.apiCalls ?? 0) + 1; return json(503); }
    const response = await this.respond(req);
    return fault ? json(503) : response;
  }
  async respond(req) {
    this.apiCalls = (this.apiCalls ?? 0) + 1;
    assert.equal(req.headers.get('X-GitHub-Api-Version'), req.url.endsWith('/dispatches') ? '2026-03-10' : '2022-11-28');
    this.origins ??= [];
    this.origins.push(new URL(req.url).origin);
    assert.equal(new URL(req.url).origin, 'https://api.github.com');
    const url = new URL(req.url);
    const p = url.pathname;
    const bodyText = ['POST', 'PUT', 'PATCH'].includes(req.method) ? await req.text() : '';
    const body = bodyText ? JSON.parse(bodyText) : null;
    if (req.method !== 'GET' && p !== '/app/installations/153964219/access_tokens') {
      (this.mutations ??= []).push({method: req.method, path: p});
      if (this.readOnly) return json(500);
    }
    if (this.redirect && p === '/app/installations/153964219/access_tokens') return new Answer(null, {status: 302, headers: {Location: 'https://must-not-receive-token.invalid/'}});
    if (p === '/app/installations/153964219/access_tokens') {
      assert.deepEqual(body, {}, 'installation token must not narrow repositories or permissions');
      return json(201, {token: 'synthetic-installation-token'});
    }
    if (p === '/orgs/isp-insoft-gmbh/memberships/fixture-owner') {
      return json(200, {state:'active', role:this.ownerRevoked ? 'member' : 'admin', user:{id:42, login:'fixture-owner'}});
    }
    if (req.method === 'GET' && /^\/repos\/[^/]+\/[^/]+$/.test(p)) {
      const name = p.slice('/repos/'.length);
      this.repositoryGets.push(name);
      assert.ok(this.repositories.has(name), `Missing repository GET fixture: ${name}`);
      const response = this.repositories.get(name);
      return json(response.status, response.body);
    }
    if (p === `${ops}/contents/queue.json`) {
      if (req.method === 'GET') {
        if (this.failReadback) { this.failReadback = false; return json(503); }
        if (this.readbackMode && this.readbackReady) {
          const mode = this.readbackMode; this.readbackMode = null;
          if (mode === 'missing') return json(404);
          if (mode === 'malformed') return json(200, {...this.index, encoding: 'base64', content: '!!!!'});
          if (mode === 'oversize') return json(200, {...this.index, encoding: 'base64', content: 'A'.repeat(300000)});
          return json(200, {...this.index, sha: 'f'.repeat(40), encoding: 'base64'});
        }
        return this.index ? json(200, {...this.index, encoding: 'base64'}) : json(404);
      }
      assert.equal(body.branch, 'golem-state');
      if (this.conflicts) { this.conflicts--; this.readbackReady = true; return json(409); }
      if (this.failWrite === 'conflict') { this.failWrite = null; return json(422, {message: 'sensitive fixture error'}); }
      if (body.sha !== this.index?.sha) return json(409);
      const journal = JSON.parse(Buffer.from(body.content, 'base64'));
      const records = journal.records;
      const faultIndex = this.journalFaults?.findIndex(fault => fault.match ? fault.match(journal) : (fault.cursor === undefined || fault.cursor === journal.cursor) && records.some(r => r.id === fault.id && r.state === fault.state)) ?? -1;
      const fault = faultIndex < 0 ? null : this.journalFaults.splice(faultIndex, 1)[0];
      if (fault) (this.journalFaultEvents ??= []).push(fault);
      if (fault?.mode === 'transient') return json(503);
      for (const record of records) {
        if (record.state === 'terminal' && record.auditTag) {
          assert.equal(this.refs.get(`refs/tags/golem-audit/${record.id}`), record.auditTag, 'durable private audit ref must precede terminal journal write');
          assert.ok(this.tags.has(record.auditTag));
        }
      }
      if (this.rejectTerminal && records.some(r => r.state === 'terminal')) return json(422);
      const fail = this.failWrite && (this.failWrite.state === undefined || records.some(r => r.state === this.failWrite.state));
      this.index = {sha: this.sha(), content: body.content};
      this.puts.push(structuredClone(records));
      if (fault?.mode === 'committed') return json(503);
      if (this.transportAfterCommit && records.some(r => r.state === 'bound')) {
        this.transportAfterCommit = false;
        this.transportCommittedBytes = this.index.content;
        throw new Error('synthetic committed PUT transport loss');
      }
      if (fail) { this.failReadback = !this.confirmReadback; this.failWrite = null; return json(500, {message: 'credential must not escape'}); }
      return json(200, {content: {sha: this.index.sha}});
    }
    if (p === `${ops}/git/ref/heads/trunk`) return json(200, {object: {sha: this.trunk, type: 'commit'}});
    if (p === `${ops}/git/commits/${head}`) return json(200, {tree: {sha: head}});
    if (p === `${ops}/git/trees`) {
      this.initial = body.tree[0].content;
      return json(201, {sha: this.sha()});
    }
    if (p === `${ops}/git/commits`) return json(201, {sha: this.sha()});
    if (p === `${ops}/git/blobs`) {
      assert.equal(body.encoding, 'utf-8');
      const sha = gitBlobSha(body.content);
      this.blobs.set(sha, body.content);
      return json(201, {sha});
    }
    if (p === `${ops}/git/refs`) {
      // As observed live: GitHub refuses an App without `workflows` permission a new ref whose tag
      // chain ends at a commit other than trunk (403); chains ending at trunk or a blob are accepted.
      const target = this.root(body.sha);
      if (target.type === 'commit' && target.sha !== this.trunk && (this.tags.has(body.sha) || target.sha === head)) return json(403, {message: 'Resource not accessible by integration'});
      if (body.ref.startsWith('refs/tags/') && !this.tags.has(body.sha) && !this.blobs.has(body.sha)) return json(422, {message: 'Object does not exist'});
      if (this.failAdmin && (body.ref.startsWith('refs/tags/golem-admin/') || body.ref.startsWith('refs/tags/golem-run/'))) return json(503);
      if (this.failAudit && body.ref.startsWith('refs/tags/golem-audit/')) return json(typeof this.failAudit === 'number' ? this.failAudit : 503);
      if (this.refs.has(body.ref)) return json(422);
      this.refs.set(body.ref, body.sha);
      if (this.rerunWhenAudited && body.ref.startsWith('refs/tags/golem-run/')) this.runs.get(this.rerunWhenAudited).run_attempt = 2;
      if (this.loseAdminRef && body.ref.startsWith('refs/tags/golem-admin/')) { this.loseAdminRef = false; return json(503); }
      if (this.loseAuditRef && body.ref.startsWith('refs/tags/golem-audit/')) { this.loseAuditRef = false; return json(503); }
      if (this.failReceipt && body.ref.startsWith('refs/tags/golem-terminal/')) { this.failReceipt = false; return json(500); }
      if (body.ref === 'refs/heads/golem-state') {
        this.index = {sha: this.sha(), content: Buffer.from(this.initial).toString('base64')};
        if (this.failBootstrap) { this.failBootstrap = false; return json(500); }
      }
      return json(201, {object: {sha: body.sha}});
    }
    if (p.startsWith(`${ops}/git/ref/`)) {
      const ref = `refs/${p.slice(`${ops}/git/ref/`.length)}`;
      const sha = this.refs.get(ref);
      return sha ? json(200, {object: {sha, type: this.blobs.has(sha) ? 'blob' : ref.startsWith('refs/tags/') ? 'tag' : 'commit'}}) : json(404);
    }
    if (p === `${ops}/git/tags`) {
      const sha = this.sha();
      this.tags.set(sha, {...body, object: {type: body.type, sha: body.object}, sha});
      return json(201, {sha});
    }
    if (p.startsWith(`${ops}/git/tags/`)) return json(200, {tagger: {date: startedAt}, ...this.tags.get(p.split('/').at(-1))});
    if (p === `${ops}/actions/workflows/runner.yml/runs`) {
      const runs = [...this.runs.values()].filter(r => r.status === url.searchParams.get('status'));
      return json(200, this.malformedList ? {workflow_runs: []} : {total_count: runs.length, workflow_runs: runs});
    }
    if (p === `${ops}/actions/workflows/runner.yml/dispatches`) {
      const sent = JSON.parse(body.inputs.request);
      assert.equal(body.ref, 'trunk');
      assert.equal(body.inputs.repo, sent.repository);
      assert.equal(body.inputs.golem, sent.golem);
      assert.ok(this.row(sent.delivery_id).dispatched, 'journal dispatch intent must precede API dispatch');
      assert.equal(this.row(sent.delivery_id).state, 'dispatching');
      assert.equal(sent.queue_generation, this.row(sent.delivery_id).generation);
      this.dispatches.push(sent);
      assert.equal(body.return_run_details, true);
      return json(this.dispatchStatus, this.dispatchResult);
    }
    const runMatch = p.match(/\/actions\/runs\/(\d+)(\/cancel)?$/);
    if (runMatch) {
      const id = Number(runMatch[1]);
      if (runMatch[2]) { this.cancels.push(id); return json(202); }
      return this.runs.has(id) ? json(200, this.runs.get(id)) : json(404);
    }
    if (p.endsWith('/reactions')) { this.reactions.push(body); return json(201); }
    if (/^\/repos\/[^/]+\/[^/]+\/commits\/[0-9a-f]{40}\/check-runs$/.test(p)) {
      // Like GitHub: no external_id filter, and only `filter=all` lists superseded runs of one name.
      assert.equal(url.searchParams.get('filter'), 'all');
      if (this.checkListFailure) return json(this.checkListFailure);
      const runs = [...this.checkState.values()].filter(check => check.name === url.searchParams.get('check_name') && check.head_sha === p.split('/')[5]);
      return json(200, {total_count: runs.length, check_runs: runs});
    }
    if (/^\/repos\/[^/]+\/[^/]+\/check-runs$/.test(p) && req.method === 'POST') {
      if (this.checkCreateFailure) return json(503);
      const id = 500 + (this.created ??= []).length;
      this.created.push(body);
      this.checkState.set(id, {...body, id, app: {id: 4605060}, conclusion: null, completed_at: null});
      if (this.loseCheckResponse) { this.loseCheckResponse = false; return json(503); }
      return json(201, {id});
    }
    if (p.includes('/check-runs/')) {
      const id = Number(p.split('/').at(-1));
      if (req.method === 'GET') {
        this.checkGets.push({repository: p.split('/').slice(2, 4).join('/'), id});
        return this.checkMissing === id || !this.checkState.has(id) ? json(404) : json(200, this.checkState.get(id));
      }
      if (this.checkFailure === id) return json(404);
      this.onCheckPatch?.(id, body);
      this.checks.push(body);
      this.checkState.set(id, {...this.checkState.get(id), ...body, completed_at: body.completed_at ?? completedAt});
      return json(200);
    }
    assert.fail(`Unexpected GitHub API ${req.method} ${p}`);
  }
  async start() {
    this.worker = new Miniflare({workers: [{config: {
      name: 'coordinator-fixture', compatibilityDate: '2026-10-06',
      manifest: {mainModule: 'entry.js', modules: {
        'entry.js': {type: 'esm', contents: `export {Coordinator} from './coordinator.js'; export default {fetch(request, env) { return env.COORDINATOR.get(env.COORDINATOR.idFromName('isp-insoft-gmbh')).fetch(request); }};`},
        'coordinator.js': {type: 'esm', contents: source},
        'runtime.js': {type: 'esm', contents: runtime},
      }},
      exports: {Coordinator: {type: 'durable-object', storage: 'sqlite'}},
      env: {APP_PRIVATE_KEY: {type: 'text', value: key}, COORDINATOR: {type: 'durable-object', worker: 'coordinator-fixture', exportName: 'Coordinator'}},
    }, dev: {outboundService: {type: 'fetcher', handler: req => this.github(req)}}}]});
  }
  async call(action, fields = {}, status = 200) {
    const callsBefore = this.apiCalls ?? 0;
    const response = await this.worker.dispatchFetch('https://queue.invalid/', {method: 'POST', body: JSON.stringify({action, ...fields})});
    const body = await response.json();
    if (this.enforceCallBudget) assert.ok(this.apiCalls - callsBefore <= 45, 'operation must stay within 45 GitHub API calls');
    assert.equal(response.status, status, JSON.stringify(body));
    return body;
  }
  async enqueue(req, status = 200) {
    if (!this.checkState.has(req.check_run_id)) this.checkState.set(req.check_run_id, {id: req.check_run_id, name: `golem/${req.golem}`, head_sha: head, app: {id: 4605060}, status: 'queued', conclusion: null, completed_at: completedAt, output: null});
    return this.call('enqueue', {request: req}, status);
  }
  async bind(req, id = 1000 + this.runs.size, fields = {}, status = 200) {
    const row = this.row(req.delivery_id);
    this.runs.set(id, {id, run_attempt: 1, status: 'in_progress', run_started_at: startedAt, updated_at: completedAt, event: 'workflow_dispatch', head_branch: 'trunk', path: '.github/workflows/runner.yml', display_title: `${req.repository} ${req.golem}`});
    return this.call('bind', {request_id: row.id, generation: row.generation, run_id: id, attempt: 1, ...fields}, status);
  }
  async complete(req, fields = {}, status = 200) {
    const row = this.row(req.delivery_id);
    // Real supervisor completion is sent only after destruction/publication. Mark run done in the double.
    const run = this.runs.get(row.run_id);
    if (run) Object.assign(run, {status: 'completed', conclusion: 'success'});
    const check = this.checkState.get(req.check_run_id);
    if (check) Object.assign(check, {status: 'completed', conclusion: 'success', output: {summary: `outcome: replied\nseat: ${req.seat_login}/${req.provider}\nharness: ${req.harness}\nmodel: observed-model\nbudget: ${req.timeout_seconds}s\nlog: https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/${row.run_id}`}});
    return this.call('complete', {request_id: row.id, generation: row.generation, run_id: row.run_id, attempt: row.attempt, ...fields}, status);
  }
  // Simulate elapsed fence time in the authoritative journal, never in the DO projection.
  rewrite(id, mutate) {
    const q = this.queue();
    mutate(q.records.find(r => r.id === id));
    this.index = {sha: this.sha(), content: Buffer.from(JSON.stringify(q)).toString('base64')};
  }
  age(id, ms = 16 * 60000) { this.rewrite(id, r => { r.stop_requested_at -= ms; }); }
  async restart() { await this.worker.dispose(); await this.start(); }
  async dispose() { await this.worker.dispose(); }
}
const scenarios = [];
async function scenario(name, fn) { scenarios.push({name, fn}); }

const operator = {id: 42, login: 'fixture-owner'};
const intent = (req, operation) => ({request_id: req.delivery_id, operation});
const preview = (f, req, operation, status = 200) => f.call('queue_preview', {actor: operator, input: intent(req, operation)}, status);
const confirm = (f, req, operation, proof, status = 200, actor = operator) => f.call('queue_confirm', {actor, input: {...intent(req, operation), expires: proof.expires, token: proof.token}}, status);
function completedCheck(check) {
  Object.assign(check, {status: 'completed', conclusion: 'success', output: {summary: 'outcome: replied\nseat: member/anthropic\nharness: claude\nmodel: observed-model\nbudget: 1800s\nlog: https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/77'}});
}

await scenario('queue view does not initialize or dispatch and never recommends malformed requests', async f => {
  f.readOnly = true;
  assert.deepEqual((await f.call('queue_view', {actor: operator})).rows, []);
  assert.equal(f.index, null);
  assert.deepEqual(f.mutations ?? [], []);
  f.readOnly = false;
  const holder = request('member', 'hold');
  const waiting = request('member', 'hello', {check_run_id: 11});
  const other = request('other', 'other', {check_run_id: 12});
  await f.enqueue(holder);
  await f.enqueue(waiting);
  f.runs.set(13, {id: 13, status: 'queued'}); // Prevent automatic advancement before listing.
  await f.enqueue(other);
  const before = f.mutations.length;
  f.readOnly = true;
  const view = await f.call('queue_view', {actor: operator});
  assert.equal(view.rows.find(row => row.id === waiting.delivery_id).blockers[0].id, holder.delivery_id);
  assert.deepEqual(view.next, [other.delivery_id]);
  const tag = f.tags.get(f.row(other.delivery_id).tag);
  const {head_sha, ...broken} = JSON.parse(tag.message);
  assert.equal(head_sha, head);
  tag.message = JSON.stringify(broken);
  const incomplete = await f.call('queue_view', {actor: operator});
  assert.deepEqual(incomplete.next, []);
  assert.equal(incomplete.rows.find(row => row.id === other.delivery_id).request_verified, false);
  assert.doesNotMatch(JSON.stringify(view), /instructions|head_sha|actor_id/);
  const denied = await preview(f, holder, 'release');
  assert.equal(denied.eligible, false);
  assert.equal(denied.reason, 'unbound');
  assert.equal(f.mutations.length, before);
});

await scenario('verify release checks current exact evidence, then audits a single request without dispatch', async f => {
  const target = request('member', 'hold');
  const successor = request('member', 'hello', {check_run_id: 11});
  await f.enqueue(target);
  await f.enqueue(successor);
  await f.bind(target, 77);
  const before = f.mutations.length;
  f.readOnly = true;
  assert.equal((await preview(f, target, 'release')).reason, 'not_terminal');
  const run = f.runs.get(77);
  Object.assign(run, {status: 'completed', conclusion: 'success'});
  assert.equal((await preview(f, target, 'release')).reason, 'audit');
  const check = f.checkState.get(10);
  completedCheck(check);
  const proof = await preview(f, target, 'release');
  assert.equal(proof.eligible, true);
  assert.equal(proof.run.id, 77);
  assert.equal(proof.unblocked[0].id, successor.delivery_id);
  await confirm(f, target, 'release', proof, 409, {id: 44, login: 'different-owner'});
  run.run_attempt = 2;
  await confirm(f, target, 'release', proof, 409);
  run.run_attempt = 1;
  check.output.summary = check.output.summary.replace('observed-model', 'different-model');
  await confirm(f, target, 'release', proof, 409);
  assert.equal(f.mutations.length, before);
  f.readOnly = false;
  const fresh = await preview(f, target, 'release');
  f.ownerRevoked = true;
  await confirm(f, target, 'release', fresh, 403);
  assert.equal(f.mutations.length, before);
  f.ownerRevoked = false;
  const committed = await confirm(f, target, 'release', fresh);
  assert.equal(committed.request.state, 'terminal');
  assert.equal(f.row(target.delivery_id).operator_action.actor_id, operator.id);
  assert.equal(f.refs.get(`refs/tags/golem-admin/${target.delivery_id}`), committed.audit.evidence_sha);
  assert.equal(f.row(successor.delivery_id).state, 'pending');
  assert.equal(f.dispatches.length, 1);
  assert.deepEqual(f.cancels, []);
  assert.deepEqual(f.checks, []);
  const after = f.mutations.length;
  await confirm(f, target, 'release', fresh, 409);
  assert.equal(f.mutations.length, after);
});

await scenario('verify release retains the hold if a rerun starts while writing the audit', async f => {
  const target = request('member', 'hold');
  await f.enqueue(target);
  await f.bind(target, 77);
  Object.assign(f.runs.get(77), {status:'completed', conclusion:'success'});
  completedCheck(f.checkState.get(10));
  const fresh = await preview(f, target, 'release');
  assert.equal(fresh.eligible, true);
  f.rerunWhenAudited = 77;
  await confirm(f, target, 'release', fresh, 409);
  assert.ok(f.refs.get(`refs/tags/golem-admin/${target.delivery_id}`));
  assert.equal(f.row(target.delivery_id).state, 'bound', 'immutable audit is not a release receipt');
  assert.equal(f.row(target.delivery_id).operator_action, undefined);
  assert.equal((await preview(f, target, 'release')).reason, 'identity');
});

await scenario('exact pending cancellation refuses an updated journal and serializes duplicate confirms', async f => {
  const target = request('member', 'cancel');
  f.runs.set(13, {id: 13, status: 'queued'});
  await f.enqueue(target);
  const before = f.mutations.length;
  f.readOnly = true;
  const stale = await preview(f, target, 'cancel');
  assert.equal(stale.eligible, true);
  f.rewrite(target.delivery_id, row => { row.state = 'reserved'; });
  await confirm(f, target, 'cancel', stale, 409);
  f.rewrite(target.delivery_id, row => { row.state = 'pending'; });
  await confirm(f, target, 'cancel', stale, 409); // Same row fields, changed blob revision.
  assert.equal(f.mutations.length, before);
  f.readOnly = false;
  const fresh = await preview(f, target, 'cancel');
  const inputs = {actor: operator, input: {...intent(target, 'cancel'), expires: fresh.expires, token: fresh.token}};
  const statuses = await Promise.all([1, 2].map(async () => (await f.worker.dispatchFetch('https://queue.invalid/', {method: 'POST', body: JSON.stringify({action: 'queue_confirm', ...inputs})})).status));
  assert.deepEqual(statuses.sort(), [200, 409]);
  assert.equal(f.mutations.length, before + 1);
  assert.equal(f.row(target.delivery_id).state, 'stop_requested');
  assert.equal(f.row(target.delivery_id).dispatched, false);
  assert.equal(f.row(target.delivery_id).operator_action.actor_id, operator.id);
  assert.deepEqual(f.dispatches, []);
  assert.deepEqual(f.cancels, []);
  assert.deepEqual(f.checks, []);
});
async function runScenarios() {
  const started = performance.now();
  const timings = [];
  // Independent GitHub fixtures, SQLite stores and real process restarts remain isolated.
  // Batch startup/teardown I/O instead of serializing dozens of workerd processes.
  const batches = Array.from({length: 4}, async () => {
    while (scenarios.length) {
      const {name, fn} = scenarios.shift();
      const fixture = new Fixture();
      const start = performance.now();
      await fixture.start();
      try { await fn(fixture); console.log(`PASS ${name}`); }
      finally { await fixture.dispose(); timings.push({name, ms: Math.round(performance.now() - start)}); }
    }
  });
  const results = await Promise.allSettled(batches);
  console.log(JSON.stringify({coordinatorTiming: {totalMs: Math.round(performance.now() - started), cases: timings.length, timings, slowest: [...timings].sort((a, b) => b.ms - a.ms).slice(0, 8)}}));
  const errors = results.filter(result => result.status === 'rejected').map(result => result.reason);
  if (errors.length) throw new AggregateError(errors, 'Coordinator scenarios failed');
}

await scenario('unchanged blob conflict retries identical mutation and lost response confirms exact bytes before grant', async f => {
  await f.call('tick');
  f.conflicts = 1;
  const req = request(); await f.enqueue(req);
  assert.equal(f.dispatches.length, 1);
  f.confirmReadback = true;
  f.failWrite = {state: 'bound'};
  assert.equal((await f.bind(req)).state, 'granted');
  await f.restart();
  assert.equal((await f.bind(req, 1000)).state, 'granted');
  assert.equal(f.dispatches.length, 1);
});
await scenario('committed PUT transport exception requires exact readback before grant and restart duplicate bind', async f => {
  const req = request(); await f.enqueue(req);
  f.transportAfterCommit = true;
  assert.equal((await f.bind(req, 7100)).state, 'granted');
  assert.equal(f.index.content, f.transportCommittedBytes);
  assert.equal(f.row(req.delivery_id).state, 'bound');
  assert.equal(f.dispatches.length, 1);
  await f.restart();
  assert.equal((await f.bind(req, 7100)).state, 'granted');
  assert.equal(f.dispatches.length, 1);
});
for (const mode of ['divergence', 'malformed', 'missing', 'oversize', 'exhausted']) {
  await scenario(`journal ${mode} readback never grants or dispatches`, async f => {
    await f.call('tick');
    const before = f.index.content;
    f.conflicts = 3;
    if (mode !== 'exhausted') f.readbackMode = mode;
    const result = await f.enqueue(request(), 503);
    assert.equal(result.safeFailure, 'journal_conflict');
    assert.equal(f.index.content, before);
    assert.equal(f.dispatches.length, 0);
    assert.ok(f.conflicts >= 0);
  });
}
await scenario('bind missing metadata is transient not identity conflict', async f => {
  const req = request(); await f.enqueue(req);
  const row = f.row(req.delivery_id);
  const result = await f.call('bind', {request_id: row.id, generation: row.generation, run_id: 999, attempt: 1}, 503);
  assert.equal(result.safeFailure, 'run_missing');
  assert.equal(f.row(req.delivery_id).state, 'dispatching');
});
for (const failure of [null, 'target-rejection', 'unbound', 'recreated-target', 'foreign-check', 'audit', '403', '500', 'identity', 'attempt', 'healthy-target']) {
  await scenario(`terminal failed run releases same seat only with bound identity and safe audit: ${failure ?? 'unavailable target audited'}`, async f => {
    const req = request(); await f.enqueue(req);
    const original = f.row(req.delivery_id);
    await f.bind(req, 7000, failure === 'unbound' ? {generation: randomUUID()} : {}, failure === 'unbound' ? 409 : 200);
    const successorRepo = 'isp-insoft-gmbh/isp-golem-xiv-test-same-seat';
    f.repositories.set(successorRepo, {status: 200, body: {id: 101}});
    const successor = request('member', 'same-seat', {repository: successorRepo, repository_id: 101, check_run_id: 13});
    await f.enqueue(successor);
    assert.equal(f.row(successor.delivery_id).state, 'pending');
    const peerRepo = 'isp-insoft-gmbh/isp-golem-xiv-test-peer';
    f.repositories.set(peerRepo, {status: 200, body: {id: 100}});
    const peer = request('other', 'peer', {repository: peerRepo, repository_id: 100, check_run_id: 11});
    f.runs.set(7999, {id: 7999, status: 'queued'});
    await f.enqueue(peer);
    assert.equal(f.row(peer.delivery_id).state, 'pending');
    assert.equal(f.dispatches.filter(r => r.delivery_id === peer.delivery_id).length, 0);
    f.runs.delete(7999);
    Object.assign(f.runs.get(7000), {status: 'completed', conclusion: 'failure'});
    if (failure === 'identity') f.runs.get(7000).display_title = 'wrong';
    if (failure === 'attempt') f.runs.get(7000).run_attempt = 2;
    if (failure === 'foreign-check') f.checkState.get(req.check_run_id).app.id = 123;
    else if (!['recreated-target', 'target-rejection'].includes(failure)) f.checkMissing = req.check_run_id;
    const status = {'403': 403, '500': 500, 'healthy-target': 200, 'recreated-target': 200, 'foreign-check': 200, 'target-rejection': 200}[failure] ?? 404;
    f.repositories.set(repository, {status, body: {id: failure === 'recreated-target' ? 123 : 99}});
    f.failAudit = failure === 'audit';
    await f.restart(); await f.call('tick');
    const row = f.row(req.delivery_id);
    const released = failure === null || failure === 'target-rejection';
    assert.equal(row.state, failure === 'unbound' ? 'dispatching' : released ? 'terminal' : 'bound');
    if (failure === 'unbound') assert.deepEqual(row, original, 'same-title terminal run must not associate or release an unbound row');
    assert.equal(f.dispatches.filter(r => r.delivery_id === req.delivery_id).length, 1);
    if (failure === 'target-rejection') {
      assert.equal(f.checks.length, 1);
      assert.equal(f.checks[0].conclusion, 'failure');
      assert.match(f.checks[0].output.summary, /outcome: blocked\n.*\n.*\nmodel: unobserved/s);
      assert.match(f.checks[0].output.summary, /log: .*\/7000\nreason: workflow ended \(failure\)/);
    } else assert.equal(f.checks.length, 0, 'no target patch for missing or mismatched check/repository identity');
    assert.equal(f.row(successor.delivery_id).state, released ? 'dispatching' : 'pending');
    assert.equal(f.dispatches.filter(r => r.delivery_id === peer.delivery_id).length, 1);
    assert.equal(f.row(peer.delivery_id).state, 'dispatching', 'peer must advance during reconciliation tick');
    if (!failure) {
      assert.equal(f.refs.get(`refs/tags/golem-audit/${req.delivery_id}`), row.auditTag);
      const audit = JSON.parse(f.tags.get(row.auditTag).message);
      assert.equal(audit.run_id, 7000); assert.equal(audit.model, 'unobserved');
      assert.equal(audit.reason, 'target unavailable to installation; execution/publication unconfirmed');
      const auditTag = row.auditTag;
      const requestTag = row.tag;
      await f.enqueue(request('third', 'retirement', {check_run_id: 12}));
      assert.equal(f.row(req.delivery_id), undefined, 'different admission retires terminal row');
      assert.equal(f.refs.get(`refs/tags/golem-terminal/${req.delivery_id}`), receipt(requestTag));
      await f.restart();
      const reachable = await f.github(new Request(`https://api.github.com${ops}/git/ref/tags/golem-audit/${req.delivery_id}`, {headers: {'X-GitHub-Api-Version': '2022-11-28'}}));
      const ref = await reachable.json();
      assert.equal(ref.object.sha, auditTag);
      const persistedAudit = JSON.parse(f.tags.get(ref.object.sha).message);
      assert.deepEqual(persistedAudit, audit);
      await f.enqueue(req);
      assert.equal(f.row(req.delivery_id), undefined);
      assert.equal(f.dispatches.filter(r => r.delivery_id === req.delivery_id).length, 1);
    }
  });
}

for (const fault of ['wrong-name', 'wrong-type', 'wrong-object', 'wrong-sha', 'lost-ref', 'audit-403', 'audit-500', 'terminal-save']) {
  await scenario(`private audit ${fault} retains then confirmed recovery survives retirement`, async f => {
    const req = request(); await f.enqueue(req); await f.bind(req, 7200);
    Object.assign(f.runs.get(7200), {status: 'completed', conclusion: 'failure'});
    f.checkMissing = req.check_run_id;
    f.repositories.set(repository, {status: 404, body: {}});
    if (fault.startsWith('wrong-')) {
      // First publish the valid immutable audit while withholding terminal journal persistence.
      f.rejectTerminal = true;
      await f.call('tick', {}, 409);
      f.rejectTerminal = false;
      const tag = f.tags.get(f.refs.get(`refs/tags/golem-audit/${req.delivery_id}`));
      const original = structuredClone(tag);
      if (fault === 'wrong-name') tag.tag = 'golem-audit/wrong';
      if (fault === 'wrong-type') tag.object.type = 'commit';
      if (fault === 'wrong-object') tag.object.sha = head;
      if (fault === 'wrong-sha') tag.sha = head;
      await f.restart(); await f.call('tick');
      assert.equal(f.row(req.delivery_id).state, 'bound', 'same message must not authorize wrong annotated tag identity');
      Object.assign(tag, original);
    } else {
      f.loseAuditRef = fault === 'lost-ref';
      f.failAudit = fault === 'audit-403' ? 403 : fault === 'audit-500' ? 500 : false;
      f.rejectTerminal = fault === 'terminal-save';
      await f.call('tick', {}, f.rejectTerminal ? 409 : 200);
      assert.equal(f.row(req.delivery_id).state, 'bound');
      f.failAudit = false; f.rejectTerminal = false;
    }
    assert.equal(f.dispatches.length, 1);
    await f.restart(); await f.call('tick');
    const terminal = f.row(req.delivery_id);
    assert.equal(terminal.state, 'terminal');
    const auditTag = terminal.auditTag;
    await f.enqueue(request('other', 'retire', {check_run_id: 11}));
    assert.equal(f.row(req.delivery_id), undefined);
    assert.equal(f.refs.get(`refs/tags/golem-terminal/${req.delivery_id}`), receipt(terminal.tag));
    await f.restart();
    assert.equal(f.refs.get(`refs/tags/golem-audit/${req.delivery_id}`), auditTag);
    const audit = JSON.parse(f.tags.get(auditTag).message);
    assert.equal(audit.request_id, req.delivery_id);
    assert.equal(audit.outcome, 'blocked');
    assert.equal(audit.model, 'unobserved');
    assert.equal(f.dispatches.filter(r => r.delivery_id === req.delivery_id).length, 1);
  });
}

for (const state of ['pending', 'reserved']) {
  await scenario(`${state} target GET 404 blocks privately and releases resources for healthy peer`, async f => {
    f.runs.set(1, {id: 1, status: 'queued'});
    const missing = request();
    const peerRepository = 'isp-insoft-gmbh/isp-golem-xiv-test-peer';
    const peer = request('member', 'hello', {repository: peerRepository, repository_id: 100, check_run_id: 11});
    f.repositories.set(peerRepository, {status: 200, body: {id: 100, full_name: peerRepository}});
    await f.enqueue(missing); await f.enqueue(peer);
    const queue = f.queue();
    queue.records[0].state = state;
    f.index.content = Buffer.from(JSON.stringify(queue)).toString('base64');
    const before = structuredClone(f.row(missing.delivery_id));
    f.repositories.set(repository, {status: 404, body: {message: 'Not Found'}});
    f.runs.clear();
    await f.restart(); await f.call('tick');
    const terminalAt = f.row(missing.delivery_id).terminal_at;
    assert.ok(Number.isFinite(Date.parse(terminalAt)));
    assert.deepEqual(f.row(missing.delivery_id), {...before, state: 'terminal', outcome: 'blocked', reason: 'target unavailable at dispatch preflight', terminal_at: terminalAt});
    assert.deepEqual(f.dispatches.map(r => r.delivery_id), [peer.delivery_id]);
    assert.ok(f.repositoryGets.includes(repository), '404 must come from target repository GET');
    assert.ok(f.repositoryGets.includes(peerRepository), 'healthy target identity must be fetched');
    assert.deepEqual(f.checkGets, [], 'unavailable target must not require a public check');
    assert.deepEqual(f.checks, []);
    assert.equal(f.reactions.length, 1, 'only healthy dispatched peer receives rocket');
    await f.restart(); await f.call('tick');
    assert.deepEqual(f.row(missing.delivery_id), {...before, state: 'terminal', outcome: 'blocked', reason: 'target unavailable at dispatch preflight', terminal_at: terminalAt});
    assert.deepEqual(f.dispatches.map(r => r.delivery_id), [peer.delivery_id]);
    await f.enqueue(missing);
    assert.deepEqual(f.dispatches.map(r => r.delivery_id), [peer.delivery_id], 'terminal replay must not dispatch');
  });
}

for (const [failure, response] of [
  ['403', {status: 403, body: {message: 'Forbidden'}}],
  ['500', {status: 500, body: {message: 'Internal Server Error'}}],
  ['503', {status: 503, body: {message: 'Service Unavailable'}}],
  ['204', {status: 204, body: null}],
  ['201', {status: 201, body: {id: 99, full_name: repository}}],
  ['repository id mismatch', {status: 200, body: {id: 100, full_name: repository}}],
]) {
  for (const state of ['pending', 'reserved']) {
    await scenario(`${state} target ${failure} retains ownership without starving healthy peer`, async f => {
      f.runs.set(1, {id: 1, status: 'queued'});
      const retained = request();
      const waiting = request('member', 'waiting', {check_run_id: 11});
      const peerRepository = 'isp-insoft-gmbh/isp-golem-xiv-test-peer';
      const peer = request('other', 'peer', {repository: peerRepository, repository_id: 100, check_run_id: 12});
      f.repositories.set(peerRepository, {status: 200, body: {id: 100, full_name: peerRepository}});
      for (const req of [retained, waiting, peer]) await f.enqueue(req);
      const queue = f.queue();
      queue.records[0].state = state;
      f.index.content = Buffer.from(JSON.stringify(queue)).toString('base64');
      const before = structuredClone(f.row(retained.delivery_id));
      f.repositories.set(repository, response);
      f.runs.clear();
      await f.restart(); await f.call('tick');
      assert.deepEqual(f.row(retained.delivery_id), before);
      assert.equal(f.row(waiting.delivery_id).state, 'pending', 'retained seat still fences successor');
      assert.deepEqual(f.dispatches.map(r => r.delivery_id), [peer.delivery_id]);
      assert.ok(f.repositoryGets.includes(repository));
      assert.deepEqual(f.checkGets, []);
      assert.deepEqual(f.checks, []);
      await f.restart(); await f.call('tick');
      assert.deepEqual(f.row(retained.delivery_id), before);
      assert.deepEqual(f.dispatches.map(r => r.delivery_id), [peer.delivery_id]);
      f.repositories.set(repository, {status: 200, body: {id: 99, full_name: repository}});
      await f.call('tick');
      assert.deepEqual(f.dispatches.map(r => r.delivery_id), [peer.delivery_id, retained.delivery_id]);
      assert.equal(f.row(waiting.delivery_id).state, 'pending');
    });
  }
}

await scenario('repository failures beyond API budget do not starve a healthy peer across ticks', async f => {
  f.runs.set(1, {id: 1, status: 'queued'});
  const retained = [];
  for (let i = 0; i < 20; i++) {
    const req = request(`member${i}`, `golem${i}`, {check_run_id: 100 + i});
    retained.push(req);
    await f.enqueue(req);
  }
  const peerRepository = 'isp-insoft-gmbh/isp-golem-xiv-test-peer';
  const peer = request('peer', 'peer', {repository: peerRepository, repository_id: 100, check_run_id: 200});
  f.repositories.set(peerRepository, {status: 200, body: {id: 100, full_name: peerRepository}});
  await f.enqueue(peer);
  f.repositories.set(repository, {status: 403, body: {message: 'Forbidden'}});
  f.runs.clear();
  await f.restart(); await f.call('tick');
  await f.restart(); await f.call('tick');
  assert.deepEqual(f.dispatches.map(r => r.delivery_id), [peer.delivery_id]);
  for (const req of retained) assert.equal(f.row(req.delivery_id).state, 'pending');
});

for (const state of ['pending', 'reserved']) {
  for (const identity of [{dispatched: true}, {run_id: 9000, attempt: 1}]) {
    await scenario(`${state} with ${Object.keys(identity)[0]} is never retired or redispatched by target preflight`, async f => {
      f.runs.set(1, {id: 1, status: 'queued'});
      const req = request(); await f.enqueue(req);
      const queue = f.queue();
      Object.assign(queue.records[0], {state}, identity);
      f.index.content = Buffer.from(JSON.stringify(queue)).toString('base64');
      const before = structuredClone(f.row(req.delivery_id));
      f.repositories.set(repository, {status: 404, body: {message: 'Not Found'}});
      f.runs.clear();
      // Replay invokes advance without unrelated run reconciliation of this defensive journal shape.
      await f.restart(); await f.enqueue(req);
      assert.deepEqual(f.row(req.delivery_id), before);
      assert.deepEqual(f.repositoryGets, []);
      assert.deepEqual(f.dispatches, []);
      assert.deepEqual(f.checks, []);
    });
  }
}

await scenario('target disappearance never retires dispatched, uncertain or bound execution', async f => {
  const sent = request('alice', 'sent');
  const uncertain = request('bob', 'uncertain', {check_run_id: 11});
  const bound = request('carol', 'bound', {check_run_id: 12});
  await f.enqueue(sent);
  f.dispatchStatus = 500; await f.enqueue(uncertain);
  f.dispatchStatus = 204; await f.enqueue(bound); await f.bind(bound);
  const before = structuredClone(f.queue().records);
  f.repositoryGets.length = 0;
  f.repositories.set(repository, {status: 404, body: {message: 'Not Found'}});
  await f.restart(); await f.call('tick'); await f.call('tick');
  assert.deepEqual(f.queue().records, before);
  assert.deepEqual(f.repositoryGets, []);
  assert.deepEqual(f.dispatches.map(r => r.delivery_id), [sent.delivery_id, uncertain.delivery_id, bound.delivery_id]);
  assert.deepEqual(f.checks, []);
});

await scenario('three retained pending requests, shared seat FIFO, no waiting jobs, stale callbacks fenced', async f => {
  const requests = Array.from({length: 4}, (_, i) => request('member', `golem${i}`));
  await f.enqueue(requests[0]);
  await f.bind(requests[0]);
  for (const req of requests.slice(1)) assert.equal((await f.enqueue(req)).state, 'pending');
  assert.equal(f.dispatches.length, 1);
  assert.equal(f.queue().records.filter(r => r.state === 'pending').length, 3);
  const old = {...f.row(requests[0].delivery_id)};
  await f.complete(requests[0], {generation: randomUUID()}, 409);
  assert.equal(f.dispatches.length, 1);
  await f.complete(requests[0]);
  assert.equal(f.dispatches.length, 2);
  assert.equal(f.dispatches[1].delivery_id, requests[1].delivery_id);
  await f.bind(requests[1], 1001);
  await f.call('complete', {request_id: old.id, generation: old.generation, run_id: old.run_id, attempt: old.attempt});
  assert.equal(f.row(requests[1].delivery_id).state, 'bound');
  await f.complete(requests[1], {attempt: 2}, 409);
  for (let i = 1; i < requests.length; i++) {
    if (i > 1) await f.bind(requests[i], 1000 + i);
    await f.complete(requests[i]);
  }
  assert.deepEqual(f.dispatches.map(r => r.delivery_id), requests.map(r => r.delivery_id));
  assert.equal(f.reactions.length, 4);
});

await scenario('opposite resources respect earlier admission; unrelated pair advances', async f => {
  const a = request('alice', 'one'), b = request('bob', 'one'), c = request('bob', 'two'), d = request('carol', 'three', {comment_id: null, issue_number: null, trigger: 'schedule', owner: 'carol'});
  await f.enqueue(a); await f.bind(a);
  await f.enqueue(b); await f.enqueue(c); await f.enqueue(d);
  assert.deepEqual(f.dispatches.map(r => r.delivery_id), [a.delivery_id, d.delivery_id]);
  await f.bind(d, 1001);
  await f.complete(a);
  assert.equal(f.dispatches.at(-1).delivery_id, b.delivery_id);
  assert.equal(f.row(c.delivery_id).state, 'pending');
  await f.bind(b, 1002); await f.complete(b);
  assert.equal(f.dispatches.at(-1).delivery_id, c.delivery_id);
  assert.equal(f.reactions.length, 3, 'no reaction for absent schedule comment');
});

await scenario('GitHub journal alone restores FIFO and ownership; immutable request replay deduplicates', async f => {
  const a = request(), b = request();
  await f.enqueue(a); await f.bind(a); await f.enqueue(b);
  await f.restart();
  await f.call('tick');
  assert.equal(f.dispatches.length, 1);
  await f.complete(a);
  assert.equal(f.dispatches[1].delivery_id, b.delivery_id);
  await f.enqueue(a);
  assert.equal(f.dispatches.length, 2);
});

await scenario('ambiguous dispatch persists reservation, never retries on alarms or restoration', async f => {
  f.dispatchStatus = 500;
  const a = request(), b = request();
  await f.enqueue(a); await f.enqueue(b);
  assert.equal(f.row(a.delivery_id).state, 'dispatch_uncertain');
  await f.restart(); await f.call('tick'); await f.call('tick');
  assert.equal(f.dispatches.length, 1);
  assert.equal(f.row(b.delivery_id).state, 'pending');
  f.dispatchStatus = 204;
  assert.equal((await f.bind(a)).state, 'granted');
  await f.complete(a);
  assert.equal(f.dispatches.length, 2);
});

await scenario('stop before bind records identity without granting; cancel acknowledgment and 404 never release', async f => {
  const a = request(), b = request();
  await f.enqueue(a); await f.enqueue(b);
  await f.call('stop', {repository, issue_number: 1});
  assert.equal(f.row(a.delivery_id).state, 'stop_requested');
  assert.equal(f.row(b.delivery_id).state, 'pending', 'stop targets active mention only, not later pending mention');
  assert.equal((await f.bind(a)).state, 'stop_requested');
  const id = f.row(a.delivery_id).run_id;
  assert.ok(f.cancels.includes(id));
  await f.call('tick');
  assert.equal(f.row(a.delivery_id).state, 'stop_requested');
  const run = f.runs.get(id); f.runs.delete(id);
  await f.restart(); await f.call('tick');
  assert.equal(f.row(a.delivery_id).state, 'stop_requested');
  f.runs.set(id, {...run, status: 'completed', conclusion: 'cancelled'});
  await f.call('tick');
  assert.equal(f.row(a.delivery_id).state, 'terminal');
  assert.equal(f.row(b.delivery_id).state, 'dispatching', 'untargeted pending mention advances');
  assert.ok(f.checks.some(c => c.output.summary.includes('outcome: stopped')));
});

await scenario('stop-fenced unbound dispatch retires only after grace and no active run; late bind never grants', async f => {
  const a = request(), b = request('member', 'hello', {check_run_id: 11});
  await f.enqueue(a); await f.enqueue(b);
  await f.call('stop', {repository, issue_number: 1});
  let row = f.row(a.delivery_id);
  assert.equal(row.state, 'stop_requested');
  assert.equal(row.run_id, null);
  assert.ok(Number.isSafeInteger(row.stop_requested_at));
  await f.restart(); await f.call('tick');
  assert.equal(f.row(a.delivery_id).state, 'stop_requested', 'grace retains a possibly unlisted workflow');
  f.age(a.delivery_id);
  f.runs.set(5000, {id: 5000, run_attempt: 1, status: 'queued', event: 'workflow_dispatch', head_branch: 'trunk', path: '.github/workflows/runner.yml', display_title: `${repository} hello`});
  await f.call('tick');
  assert.equal(f.row(a.delivery_id).state, 'stop_requested', 'active matching workflow could still bind');
  assert.equal(f.row(b.delivery_id).state, 'pending');
  Object.assign(f.runs.get(5000), {status: 'completed', conclusion: 'failure'});
  await f.call('tick');
  row = f.row(a.delivery_id);
  assert.equal(row.state, 'terminal');
  assert.equal(row.run_id, null);
  assert.equal(row.attempt, null);
  assert.equal(row.outcome, 'stopped');
  const check = f.checkState.get(a.check_run_id);
  assert.equal(check.conclusion, 'cancelled');
  assert.match(check.output.summary, /^outcome: stopped$/m);
  assert.match(check.output.summary, /^reason: stopped before runner admission; no agent execution was granted$/m);
  assert.equal(f.cancels.length, 0, 'no unidentified run is cancelled or associated');
  assert.equal(f.row(b.delivery_id).state, 'dispatching', 'released resource advances the next request');
  const late = await f.bind(a, 6000, {}, 409);
  assert.equal(late.safeFailure, 'state');
  assert.equal(f.row(a.delivery_id).run_id, null, 'terminal fence rejects late bind without recording it');
});

await scenario('unstopped, malformed-listing or unstamped unbound dispatches are never fenced early', async f => {
  const a = request(); await f.enqueue(a);
  f.rewrite(a.delivery_id, r => { r.stop_requested_at = 1; });
  await f.call('tick');
  assert.equal(f.row(a.delivery_id).state, 'dispatching', 'only an explicit stop fences an unbound dispatch');
  await f.call('stop', {repository, issue_number: 1});
  assert.ok(Date.now() - f.row(a.delivery_id).stop_requested_at < 60000, 'stop stamps a fresh fence');
  f.age(a.delivery_id);
  f.malformedList = true;
  await f.call('tick');
  assert.equal(f.row(a.delivery_id).state, 'stop_requested', 'malformed run listing fails closed');
  f.malformedList = false;
  f.rewrite(a.delivery_id, r => { delete r.stop_requested_at; });
  await f.call('tick');
  const stamped = f.row(a.delivery_id);
  assert.equal(stamped.state, 'stop_requested', 'legacy fence without timestamp starts a fresh grace');
  assert.ok(Date.now() - stamped.stop_requested_at < 60000);
  f.rewrite(a.delivery_id, r => { r.attempt = 1; r.stop_requested_at -= 16 * 60000; });
  await f.call('tick');
  assert.equal(f.row(a.delivery_id).state, 'stop_requested', 'inconsistent bind identity is retained');
  f.rewrite(a.delivery_id, r => { r.attempt = null; });
  await f.call('tick');
  assert.equal(f.row(a.delivery_id).state, 'terminal');
  assert.equal(f.dispatches.length, 1, 'fenced request is never redispatched');
});

await scenario('separate pending stop intents survive interrupted persistence and check repair', async f => {
  const a = request(); await f.enqueue(a); await f.bind(a);
  const pending = Array.from({length: 3}, (_, i) => request('member', 'hello', {issue_number: i + 2, check_run_id: i + 20}));
  for (const req of pending) await f.enqueue(req);
  for (const req of pending) {
    f.failWrite = {state: 'stop_requested'};
    await f.call('stop', {repository, issue_number: req.issue_number}, 503);
  }
  f.checkFailure = pending[0].check_run_id;
  await f.restart(); await f.call('tick');
  assert.equal(f.row(pending[0].delivery_id).state, 'stop_requested');
  for (const req of pending.slice(1)) assert.equal(f.row(req.delivery_id).state, 'terminal');
  f.checkFailure = null;
  await f.restart(); await f.call('tick');
  for (const req of pending) assert.equal(f.row(req.delivery_id).state, 'terminal');
  assert.equal(f.row(a.delivery_id).state, 'bound', 'other thread never stopped');
  assert.equal(f.cancels.length, 0);
  assert.equal(f.dispatches.length, 1);
});

await scenario('activation blocks new grants behind unknown legacy queued or active runs', async f => {
  f.runs.set(1, {id: 1, status: 'queued'});
  const req = request();
  assert.equal((await f.enqueue(req)).state, 'pending');
  assert.equal(f.dispatches.length, 0);
  f.runs.get(1).status = 'in_progress'; await f.call('tick');
  assert.equal(f.dispatches.length, 0);
  f.runs.get(1).status = 'completed'; await f.call('tick');
  assert.equal(f.dispatches.length, 1);
});

await scenario('Contents conflicts and committed lost responses never dispatch from an unconfirmed write', async f => {
  const a = request();
  // First initialize journal, then fail admission before commit, recover immutable tag on retry.
  await f.call('tick');
  f.failWrite = 'conflict';
  await f.enqueue(a, 409);
  assert.equal(f.dispatches.length, 0);
  await f.enqueue(a);
  assert.equal(f.dispatches.length, 1);
  await f.bind(a); await f.complete(a);
  const b = request();
  f.failWrite = {state: 'dispatching'};
  await f.enqueue(b, 503);
  assert.equal(f.dispatches.length, 1);
  await f.restart(); await f.call('tick');
  assert.equal(f.row(b.delivery_id).state, 'dispatching');
  assert.equal(f.dispatches.length, 1, 'lost dispatch-intent acknowledgment must not blind retry');
});

await scenario('bounded capacity rejects before admission, retains every accepted pending request', async f => {
  const first = request(); await f.enqueue(first); await f.bind(first);
  for (let i = 0; i < 31; i++) await f.enqueue(request());
  const rejected = request();
  await f.enqueue(rejected, 429);
  assert.equal(f.queue().records.length, 32);
  assert.equal(f.queue().records.filter(r => r.state === 'pending').length, 31);
  assert.ok(!f.refs.has(`refs/tags/golem-request/${rejected.delivery_id}`));
  assert.equal(f.dispatches.length, 1);
});

await scenario('callback before Actions completion defers sanitized immutable audit and retirement until authoritative terminal metadata', async f => {
  const req = request('Member', 'hello', {model: 'requested-secret', instructions: 'private task secret'});
  await f.enqueue(req); await f.bind(req, 9100);
  const row = f.row(req.delivery_id);
  await f.call('complete', {request_id: row.id, generation: row.generation, run_id: 9100, attempt: 1});
  const peer = request('other', 'peer', {check_run_id: 11});
  await f.enqueue(peer); await f.call('tick');
  assert.ok(f.row(req.delivery_id));
  assert.ok(!f.refs.has(`refs/tags/golem-admin/${row.id}`));
  assert.ok(!f.refs.has(`refs/tags/golem-terminal/${row.id}`));
  await f.complete(req);
  f.loseAdminRef = true;
  await f.call('tick'); // Published ref, lost acknowledgment.
  const sha = f.refs.get(`refs/tags/golem-admin/${row.id}`);
  assert.ok(sha);
  const tag = structuredClone(f.tags.get(sha));
  assert.deepEqual(JSON.parse(tag.message), {version: 3, request_id: row.id, request_tag: row.tag, generation: row.generation, repository, repository_id: 99, golem: 'hello', trigger: 'mention', check_run_id: 10, run_id: 9100, attempt: 1, seat: 'member/anthropic', outcome: 'replied', model: 'observed-model', duration_s: 42, completed_at: completedAt, log: 'https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/9100'});
  assert.equal(tag.object.type, 'tag'); assert.equal(tag.object.sha, row.tag);
  assert.ok(!tag.message.includes('secret'));
  await f.restart(); await f.call('tick');
  assert.equal(f.refs.get('refs/tags/golem-run/9100'), sha);
  await f.enqueue(request('third', 'third', {check_run_id: 12}));
  assert.equal(f.row(row.id), undefined);
  assert.deepEqual(f.tags.get(sha), tag);
});

await scenario('repaired requested model is never an observation; admin publication failure prevents retirement', async f => {
  const req = request('member', 'hello', {model: 'requested-model'});
  await f.enqueue(req); await f.bind(req, 9101);
  Object.assign(f.runs.get(9101), {status: 'completed', conclusion: 'failure'});
  await f.call('tick');
  assert.equal(f.row(req.delivery_id).state, 'terminal');
  f.failAdmin = true;
  await f.enqueue(request('other', 'peer', {check_run_id: 11}));
  assert.ok(f.row(req.delivery_id));
  assert.ok(!f.refs.has(`refs/tags/golem-terminal/${req.delivery_id}`));
  f.failAdmin = false;
  await f.restart(); await f.call('tick');
  const audit = JSON.parse(f.tags.get(f.refs.get('refs/tags/golem-run/9101')).message);
  assert.equal(audit.model, null); assert.equal(audit.outcome, 'blocked'); assert.equal(audit.duration_s, 42);
});

for (const bad of ['head', 'app', 'seat', 'harness', 'budget', 'log', 'repository', 'timestamp', 'run']) {
  await scenario(`admin audit rejects mismatched ${bad} without retirement`, async f => {
    const req = request(); await f.enqueue(req); await f.bind(req, 9102); await f.complete(req);
    const check = f.checkState.get(10);
    if (bad === 'head') check.head_sha = 'f'.repeat(40);
    if (bad === 'app') check.app.id++;
    if (['seat', 'harness', 'budget', 'log'].includes(bad)) check.output.summary = check.output.summary.replace(new RegExp(`${bad}: [^\\n]+`), `${bad}: wrong`);
    if (bad === 'repository') f.repositories.get(repository).body.id++;
    if (bad === 'timestamp') check.completed_at = '2026-11-13T01:00:42+00:00';
    if (bad === 'run') f.runs.get(9102).display_title = 'wrong';
    await f.call('tick'); await f.enqueue(request('other', 'peer', {check_run_id: 11}));
    assert.ok(f.row(req.delivery_id));
    assert.ok(!f.refs.has(`refs/tags/golem-admin/${req.delivery_id}`));
    assert.ok(!f.refs.has(`refs/tags/golem-terminal/${req.delivery_id}`));
  });
}

await scenario('six native outcomes and unknown metadata serialize only sanitized contract fields across bounded fair ticks', async f => {
  const conclusions = {changed: 'success', replied: 'success', no_change: 'success', incomplete: 'neutral', blocked: 'failure', stopped: 'cancelled', invalid: 'failure'};
  for (const [i, [outcome, conclusion]] of Object.entries(conclusions).entries()) {
    const req = request(`seat${i}`, `golem${i}`, {check_run_id: 100 + i});
    await f.enqueue(req); await f.bind(req, 9200 + i); await f.complete(req);
    const check = f.checkState.get(req.check_run_id);
    check.conclusion = conclusion;
    check.output.summary = check.output.summary.replace('outcome: replied', `outcome: ${outcome}`) + '\nreason: private reason must never enter ops metadata';
  }
  for (let i = 0; i < 7; i++) await f.call('tick');
  for (const [i, outcome] of Object.keys(conclusions).entries()) {
    const sha = f.refs.get(`refs/tags/golem-run/${9200 + i}`);
    assert.ok(sha, `fair scan audits ${outcome}`);
    const tag = f.tags.get(sha);
    const audit = JSON.parse(tag.message);
    assert.equal(audit.outcome, outcome === 'invalid' ? null : outcome);
    assert.equal(audit.model, ['invalid', 'stopped'].includes(outcome) ? null : 'observed-model');
    assert.equal(audit.duration_s, 42);
    assert.ok(!tag.message.includes('private reason'));
  }
});

for (const fault of ['target', 'name', 'extra', 'identity', 'timestamp', 'model', 'duration', 'alias']) {
  await scenario(`immutable admin ${fault} mismatch forbids retirement without replacing tag`, async f => {
    const req = request(); await f.enqueue(req); await f.bind(req, 9104); await f.complete(req); await f.call('tick');
    const sha = f.refs.get(`refs/tags/golem-admin/${req.delivery_id}`);
    const tag = f.tags.get(sha);
    const valid = structuredClone(tag);
    if (fault === 'target') tag.object.sha = 'f'.repeat(40);
    else if (fault === 'name') tag.tag = 'golem-admin/wrong';
    else if (fault === 'alias') f.refs.set('refs/tags/golem-run/9104', 'f'.repeat(40));
    else {
      const audit = JSON.parse(tag.message);
      if (fault === 'extra') audit.reason = 'private';
      if (fault === 'identity') audit.generation = randomUUID();
      if (fault === 'timestamp') audit.completed_at = 'not UTC';
      if (fault === 'model') audit.model = 'unsafe model';
      if (fault === 'duration') audit.duration_s = -1;
      tag.message = JSON.stringify(audit);
    }
    await f.restart(); await f.enqueue(request('peer', 'peer', {check_run_id: 11}));
    assert.ok(f.row(req.delivery_id));
    assert.equal(f.refs.get(`refs/tags/golem-admin/${req.delivery_id}`), sha);
    assert.ok(!f.refs.has(`refs/tags/golem-terminal/${req.delivery_id}`));
    f.tags.set(sha, valid); f.refs.set('refs/tags/golem-run/9104', sha);
    await f.enqueue(request('next', 'next', {check_run_id: 12}));
    assert.equal(f.row(req.delivery_id), undefined);
  });
}

await scenario('gone predispatch target and cancelled bound run retain authoritative audits with unknown measurements', async f => {
  f.repositories.get(repository).status = 404;
  const req = request(); await f.enqueue(req);
  f.checkMissing = 10;
  const terminalAt = f.row(req.delivery_id).terminal_at;
  await f.call('tick');
  const noRun = JSON.parse(f.tags.get(f.refs.get(`refs/tags/golem-admin/${req.delivery_id}`)).message);
  assert.equal(noRun.completed_at, terminalAt); assert.equal(noRun.outcome, 'blocked');
  assert.equal(noRun.duration_s, null); assert.equal(noRun.model, null);
  f.repositories.get(repository).status = 200;
  const bound = request('other', 'cancelled', {check_run_id: 11});
  await f.enqueue(bound); await f.bind(bound, 9105);
  f.repositories.get(repository).status = 404; f.checkMissing = 11;
  Object.assign(f.runs.get(9105), {status: 'completed', conclusion: 'cancelled'});
  await f.call('tick'); await f.restart(); await f.call('tick');
  const stopped = JSON.parse(f.tags.get(f.refs.get('refs/tags/golem-run/9105')).message);
  assert.equal(stopped.outcome, 'stopped'); assert.equal(stopped.completed_at, completedAt);
  assert.equal(stopped.duration_s, null); assert.equal(stopped.model, null);
});

for (const model of ['unsafe model secret', 'unobserved', 'default', 'x'.repeat(129), 'gpt-6.1-sol']) {
  await scenario(`admin model alphabet bounds ${model.slice(0, 20)} with unknown duration`, async f => {
    const req = request(); await f.enqueue(req); await f.bind(req, 9103); await f.complete(req);
    f.checkState.get(10).output.summary = f.checkState.get(10).output.summary.replace('model: observed-model', `model: ${model}`);
    f.runs.get(9103).run_started_at = 'not a timestamp';
    await f.call('tick');
    const audit = JSON.parse(f.tags.get(f.refs.get('refs/tags/golem-run/9103')).message);
    assert.equal(audit.model, model === 'gpt-6.1-sol' ? model : null); assert.equal(audit.duration_s, null);
  });
}

await scenario('historical default-model audit stays immutable and does not block retirement', async f => {
  const req = request(); await f.enqueue(req); await f.bind(req, 9106); await f.complete(req);
  await f.call('tick');
  const sha = f.refs.get('refs/tags/golem-run/9106');
  const tag = f.tags.get(sha);
  const legacy = JSON.parse(tag.message); legacy.model = 'default';
  tag.message = JSON.stringify(legacy);
  const originalMessage = tag.message;
  await f.restart(); await f.enqueue(request('other', 'next', {check_run_id: 11}));
  assert.equal(f.row(req.delivery_id), undefined, 'placeholder normalization cannot strand a terminal row');
  assert.equal(f.tags.get(sha).message, originalMessage, 'existing audit is never rewritten');
  assert.equal(f.refs.get('refs/tags/golem-run/9106'), sha);
});

for (const gone of [false, true]) {
  await scenario(`predispatch stop ${gone ? 'gone' : 'present'} has durable no-run admin audit`, async f => {
    f.runs.set(1, {id: 1, status: 'queued'});
    const req = request(); await f.enqueue(req);
    if (gone) { f.checkFailure = 10; f.checkMissing = 10; f.repositories.get(repository).status = 404; }
    await f.call('stop', {repository, issue_number: 1});
    const row = f.row(req.delivery_id);
    assert.equal(row.state, 'terminal');
    await f.call('tick');
    const sha = f.refs.get(`refs/tags/golem-admin/${row.id}`);
    const audit = JSON.parse(f.tags.get(sha).message);
    assert.equal(audit.outcome, 'stopped'); assert.equal(audit.run_id, null); assert.equal(audit.attempt, null);
    assert.equal(audit.model, null); assert.equal(audit.duration_s, null); assert.equal(audit.log, null);
    assert.equal(audit.completed_at, gone ? new Date(row.stop_requested_at).toISOString() : completedAt);
    await f.restart(); await f.call('tick');
    assert.equal(f.refs.get(`refs/tags/golem-admin/${row.id}`), sha);
    assert.ok(![...f.refs.keys()].some(key => key.startsWith('refs/tags/golem-run/')));
  });
}

await scenario('immutable request cache still validates every consuming queue row', async f => {
  f.runs.set(1,{id:1,status:'queued'});
  const valid = request('cache-seat1','cache-golem1',{check_run_id:790});
  const mismatched = request('cache-seat2','cache-golem2',{check_run_id:791});
  await f.enqueue(valid); await f.enqueue(mismatched);
  f.rewrite(mismatched.delivery_id,row => { row.tag = f.row(valid.delivery_id).tag; });
  f.runs.clear();
  await f.call('tick',{},503);
  assert.deepEqual(f.dispatches.map(r => r.delivery_id),[valid.delivery_id]);
  assert.equal(f.row(mismatched.delivery_id).state,'pending');
  assert.equal(f.row(mismatched.delivery_id).dispatched,false);
  await f.restart(); await f.call('tick',{},503);
  assert.equal(f.dispatches.length,1,'neither cached nor cold lookup may substitute another request identity');
});

for (const entry of ['tick', 'enqueue']) {
  await scenario(`${entry} reserves retry headroom before dispatch intent under audit pressure`, async f => {
    f.enforceCallBudget = true;
    f.runs.set(1, {id: 1, status: 'queued'});
    const terminalCount = entry === 'tick' ? 4 : 2;
    const requests = Array.from({length: terminalCount}, (_, i) => request(`retry-seat${i}`, `retry-audit${i}`, {check_run_id: 800 + i}));
    for (const req of requests) await f.enqueue(req);
    const incoming = request('retry-new-seat', 'retry-new-golem', {check_run_id: 850});
    if (entry === 'tick') await f.enqueue(incoming);
    for (let i = 0; i < terminalCount; i++) {
      f.rewrite(requests[i].delivery_id, row => { row.state = 'dispatching'; row.dispatched = true; });
      await f.bind(requests[i], 9800 + i); await f.complete(requests[i]);
    }
    f.runs.delete(1);
    f.journalFaults = [
      {id:incoming.delivery_id,state:'reserved',mode:'transient'},
      {id:incoming.delivery_id,state:'dispatching',mode:'committed'},
    ];
    if (entry === 'tick') {
      f.failAdmin = true;
      // The third audit's progress save retries, then confirms its lost committed response.
      // Before the fix this puts advance at exactly 38 calls after its legacy listings.
      f.journalFaults.push({id:incoming.delivery_id,state:'pending',cursor:3,mode:'transient'}, {id:incoming.delivery_id,state:'pending',cursor:3,mode:'committed'});
    } else {
      // A receipt can outlive an interrupted retirement save. Its row remains terminal.
      f.refs.set(`refs/tags/golem-terminal/${requests[0].delivery_id}`, f.row(requests[0].delivery_id).tag);
    }
    await f.restart();
    const callsBefore = f.apiCalls;
    const response = await f.worker.dispatchFetch('https://queue.invalid/', {method:'POST',body:JSON.stringify(entry === 'tick' ? {action:'tick'} : {action:'enqueue',request:incoming})});
    const answer = await response.json();
    const used = f.apiCalls - callsBefore;
    assert.ok(used <= 45);
    assert.ok(!f.row(incoming.delivery_id)?.dispatched || f.dispatches.some(r => r.delivery_id === incoming.delivery_id), `no durable intent without a fetched dispatch: ${JSON.stringify({entry,used,status:response.status,answer,row:f.row(incoming.delivery_id),fetched:f.dispatches.length})}`);
    assert.equal(response.status,200,JSON.stringify(answer));
    if (entry === 'enqueue') {
      assert.equal(f.row(incoming.delivery_id).state,'reserved','confirmed reservation defers before irreversible intent when retry headroom is insufficient');
      assert.equal(f.row(incoming.delivery_id).dispatched,false);
      assert.equal(answer.state,'pending','a reservation is not a dispatched run');
      assert.equal(f.dispatches.length,0);
      assert.ok(f.journalFaultEvents.some(fault => fault.state === 'reserved'));
      assert.ok(f.journalFaults.some(fault => fault.state === 'dispatching'),'intent fault remains armed until a fresh operation has headroom');
    }
    // Legitimate budget deferral must leave pending/reserved work recoverable, never redispatch an intent.
    for (let tick = 0; tick < 4 && !f.dispatches.length; tick++) { await f.restart(); await f.call('tick'); }
    assert.equal(f.dispatches.length,1,'audit maintenance cannot consume every dispatch opportunity');
    assert.equal(f.dispatches[0].delivery_id,incoming.delivery_id);
    assert.equal(f.row(incoming.delivery_id).state,'dispatching');
    for (const state of ['reserved','dispatching']) assert.ok(f.journalFaultEvents.some(fault => fault.state === state), `${state} save fault must actually execute`);
    assert.ok(!f.journalFaults.some(fault => ['reserved','dispatching'].includes(fault.state)));
    await f.restart(); await f.call('tick');
    assert.equal(f.dispatches.length,1,'persisted intent is never blindly redispatched');
  });
}

await scenario('failed terminal admin publications cannot starve unrelated pending dispatch across ticks and restart', async f => {
  f.enforceCallBudget = true;
  f.runs.set(1, {id: 1, status: 'queued'}); // Hold setup admissions without granting work.
  const requests = Array.from({length: 5}, (_, i) => request(`seat${i}`, `audit-peer${i}`, {check_run_id: 600 + i}));
  for (const req of requests) await f.enqueue(req);
  for (let i = 0; i < 4; i++) {
    f.rewrite(requests[i].delivery_id, row => { row.state = 'dispatching'; row.dispatched = true; });
    await f.bind(requests[i], 9600 + i); await f.complete(requests[i]);
  }
  f.runs.delete(1);
  f.failAdmin = true; // Only sanitized audit ref publication fails; dispatch/journal remain healthy.
  assert.equal(f.dispatches.length, 0);
  assert.equal(f.row(requests[4].delivery_id).state, 'pending');
  for (let tick = 0; tick < 3; tick++) {
    await f.restart();
    await f.call('tick');
    if (f.dispatches.length) break;
  }
  assert.equal(f.dispatches.length, 1, 'audit maintenance must leave budget for unrelated dispatch');
  assert.equal(f.dispatches[0].delivery_id, requests[4].delivery_id);
  assert.equal(f.row(requests[4].delivery_id).state, 'dispatching');
  for (const req of requests.slice(0,4)) {
    assert.equal(f.row(req.delivery_id).state, 'terminal');
    assert.ok(!f.refs.has(`refs/tags/golem-admin/${req.delivery_id}`));
    assert.ok(!f.refs.has(`refs/tags/golem-terminal/${req.delivery_id}`));
  }
});

await scenario('full queue rotates retirement past two permanently unauditable terminal rows across restart', async f => {
  f.enforceCallBudget = true; // Serial fixture requests allow exact per-operation accounting.
  f.runs.set(1, {id: 1, status: 'queued'}); // Keep all admissions pending without dispatching.
  const requests = Array.from({length: 32}, (_, i) => request(`seat${i}`, `golem${i}`, {check_run_id: 100 + i}));
  for (const req of requests) await f.enqueue(req);
  for (let i = 0; i < 3; i++) {
    f.rewrite(requests[i].delivery_id, row => { row.state = 'dispatching'; row.dispatched = true; });
    await f.bind(requests[i], 9300 + i); await f.complete(requests[i]);
  }
  f.runs.delete(9300); // Permanently unavailable authoritative run metadata.
  f.checkState.get(101).head_sha = 'f'.repeat(40); // Permanently invalid check identity.
  await f.call('tick');
  const audited = f.row(requests[2].delivery_id);
  const auditSha = f.refs.get(`refs/tags/golem-admin/${audited.id}`);
  assert.ok(auditSha);
  assert.equal(f.queue().records.length, 32);
  const incoming = request('newseat', 'newgolem', {check_run_id: 200});
  await f.enqueue(incoming, 429);
  assert.equal(f.queue().retire_cursor, 2, 'failed admission durably advances candidates before audit I/O');
  await f.restart();
  await f.enqueue(incoming);
  assert.equal(f.queue().records.length, 32, 'one safe retirement admits one replacement');
  assert.ok(f.row(incoming.delivery_id));
  assert.equal(f.row(audited.id), undefined);
  assert.equal(f.refs.get(`refs/tags/golem-terminal/${audited.id}`), receipt(audited.tag));
  assert.equal(f.refs.get(`refs/tags/golem-run/9302`), auditSha);
  for (const req of requests.slice(0, 2)) {
    assert.equal(f.row(req.delivery_id).state, 'terminal');
    assert.ok(!f.refs.has(`refs/tags/golem-terminal/${req.delivery_id}`));
    assert.ok(!f.refs.has(`refs/tags/golem-admin/${req.delivery_id}`));
  }
});

await scenario('terminal retirement reclaims capacity without replaying old request tags', async f => {
  const first = request();
  for (let i = 0; i < 34; i++) {
    const req = i === 0 ? first : request();
    await f.enqueue(req); await f.bind(req, i + 1000); await f.complete(req);
  }
  assert.ok(f.queue().records.length < 32);
  assert.equal((await f.enqueue(first)).state, 'dispatched');
  assert.equal(f.dispatches.length, 34);
});

await scenario('32 runs across ten repositories and three seats drain without another admission', async f => {
  f.enforceCallBudget = true;
  f.runs.set(1, {id: 1, status: 'queued'});
  const requests = Array.from({length: 32}, (_, i) => {
    const name = `${repository}-${i % 10}`;
    const id = 100 + i % 10;
    f.repositories.set(name, {status:200, body:{id, full_name:name}});
    return request(`member${i % 3}`, 'scale', {repository:name, repository_id:id, check_run_id:500 + i});
  });
  for (const req of requests) await f.enqueue(req);
  assert.equal(f.queue().records.length, 32);
  f.runs.delete(1);
  const completed = new Set();
  for (let tick = 0; tick < 100 && f.queue().records.length; tick++) {
    if (tick === 3) await f.restart();
    await f.call('tick');
    for (const req of requests) {
      if (f.row(req.delivery_id)?.state !== 'dispatching') continue;
      assert.ok(!completed.has(req.delivery_id));
      await f.bind(req, 5000 + req.check_run_id); await f.complete(req);
      completed.add(req.delivery_id);
    }
  }
  assert.equal(completed.size, 32);
  assert.equal(f.dispatches.length, 32);
  assert.equal(f.queue().records.length, 0);
  for (const req of requests) {
    assert.ok(f.refs.has(`refs/tags/golem-admin/${req.delivery_id}`));
    assert.ok(f.refs.has(`refs/tags/golem-terminal/${req.delivery_id}`));
  }
});

await scenario('bounded fair reconciliation reaches fifth run behind four unknown owners', async f => {
  const requests = Array.from({length: 5}, (_, i) => request(`seat${i}`, `golem${i}`, {check_run_id: 10 + i}));
  for (let i = 0; i < requests.length; i++) { await f.enqueue(requests[i]); await f.bind(requests[i], 1000 + i); }
  for (let i = 0; i < 4; i++) f.runs.delete(1000 + i);
  Object.assign(f.runs.get(1004), {status: 'completed', conclusion: 'cancelled'});
  await f.call('tick'); await f.restart(); await f.call('tick');
  assert.equal(f.row(requests[4].delivery_id).state, 'terminal');
  for (const req of requests.slice(0, 4)) assert.equal(f.row(req.delivery_id).state, 'bound');
});

await scenario('denied rerun attempts, oversized input, redacted errors, malformed requests', async f => {
  const req = request(); await f.enqueue(req);
  await f.bind(req, 1000, {attempt: 2}, 409);
  await f.enqueue({...request(), version: 1}, 400);
  const response = await f.worker.dispatchFetch('https://queue.invalid/', {method: 'POST', body: 'x'.repeat(65537)});
  assert.equal(response.status, 413);
  f.dispatchStatus = 500;
  const other = request('other', 'other');
  const body = await f.enqueue(other);
  assert.ok(!JSON.stringify(body).includes('credential'));
});
await scenario('GitHub redirect fails closed without forwarding credentials to another origin', async f => {
  f.redirect = true;
  const result = await f.enqueue(request(), 503);
  assert.deepEqual(result, {error: 'queue operation failed', safeFailure: 'upstream'});
  assert.equal(f.dispatches.length, 0);
  assert.equal(f.index, null);
  assert.deepEqual(f.origins, ['https://api.github.com'], 'never request redirect target');
});
await scenario('concurrent admissions serialize durably and preserve every shared-resource request', async f => {
  const requests = Array.from({length: 4}, () => request());
  const results = await Promise.all(requests.map(req => f.enqueue(req)));
  assert.equal(results.filter(r => r.state === 'dispatched').length, 1);
  assert.equal(results.filter(r => r.state === 'pending').length, 3);
  assert.equal(f.dispatches.length, 1);
  const order = f.queue().records.map(r => r.id);
  assert.equal(new Set(order).size, 4);
  for (const id of order) {
    const req = requests.find(r => r.delivery_id === id);
    await f.bind(req, 2000 + order.indexOf(id));
    await f.complete(req);
  }
  assert.deepEqual(f.dispatches.map(r => r.delivery_id), order);
});

await scenario('bootstrap branch publication with lost response restores existing journal without reset', async f => {
  f.failBootstrap = true;
  await f.call('tick', {}, 503);
  const sha = f.index.sha;
  await f.restart();
  const a = request(); await f.enqueue(a);
  assert.notEqual(f.index.sha, sha);
  assert.equal(f.dispatches.length, 1);
  assert.equal(f.row(a.delivery_id).state, 'dispatching');
});

await scenario('startup failure before bind repairs the check and frees the seat after restart', async f => {
  f.dispatchStatus = 200;
  f.dispatchResult = {workflow_run_id: 7000};
  const req = request(); await f.enqueue(req);
  assert.equal(f.row(req.delivery_id).run_id, 7000);
  assert.equal(f.row(req.delivery_id).state, 'dispatching');
  f.runs.set(7000, {id: 7000, run_attempt: 1, status: 'completed', conclusion: 'failure',
    event: 'workflow_dispatch', head_branch: 'trunk', path: '.github/workflows/runner.yml', display_title: `${req.repository} ${req.golem}`});
  await f.restart(); await f.call('tick');
  assert.equal(f.row(req.delivery_id).state, 'terminal');
  assert.equal(f.checkState.get(req.check_run_id).conclusion, 'failure');
  assert.equal(f.dispatches.length, 1);
});

await scenario('dispatch response missing workflow ID remains uncertain', async f => {
  f.dispatchStatus = 200;
  const req = request(); await f.enqueue(req);
  assert.equal(f.row(req.delivery_id).state, 'dispatch_uncertain');
  await f.restart(); await f.call('tick');
  assert.equal(f.dispatches.length, 1);
});

await scenario('bind rejects wrong workflow identity and cannot steal another run or attempt', async f => {
  const req = request(); await f.enqueue(req);
  await f.bind(req, 1000);
  const row = f.row(req.delivery_id);
  const identity = {request_id: row.id, generation: row.generation, run_id: 1000, attempt: 1};
  f.runs.get(1000).head_branch = 'other';
  await f.call('bind', identity, 409);
  f.runs.get(1000).head_branch = 'trunk';
  await f.call('bind', {...identity, run_id: 1001}, 409);
  await f.call('bind', {...identity, generation: randomUUID()}, 409);
  f.runs.get(1000).run_attempt = 2;
  await f.call('tick');
  assert.equal(f.row(req.delivery_id).state, 'bound');
});
await scenario('check repair failure retains owner without starving other completions across restarts', async f => {
  const requests = Array.from({length: 5}, (_, i) => request(`seat${i}`, `golem${i}`, {check_run_id: 10 + i}));
  for (let i = 0; i < requests.length; i++) {
    await f.enqueue(requests[i]); await f.bind(requests[i], 1000 + i);
    Object.assign(f.runs.get(1000 + i), {status: 'completed', conclusion: 'cancelled'});
  }
  f.checkFailure = 10;
  await f.call('tick'); await f.restart(); await f.call('tick');
  assert.equal(f.row(requests[0].delivery_id).state, 'bound');
  for (const req of requests.slice(1)) assert.equal(f.row(req.delivery_id).state, 'terminal');
});

await scenario('committed lost reservation, bind, terminal and retirement responses remain fenced', async f => {
  await f.call('tick');
  const a = request(), b = request();
  f.failWrite = {state: 'reserved'};
  await f.enqueue(a, 503);
  assert.equal(f.dispatches.length, 0);
  await f.restart(); await f.call('tick');
  assert.equal(f.dispatches.length, 1, 'reserved-only crash is safe to dispatch');
  f.failWrite = {state: 'bound'};
  await f.bind(a, 1000, {}, 503);
  await f.restart(); await f.call('tick');
  assert.equal(f.dispatches.length, 1);
  assert.equal(f.row(a.delivery_id).state, 'bound');
  await f.enqueue(b);
  f.failWrite = {state: 'terminal'};
  await f.complete(a, {}, 503);
  await f.restart(); await f.call('tick');
  assert.equal(f.dispatches.at(-1).delivery_id, b.delivery_id);
  f.failReceipt = true;
  // A lost receipt response defers retirement; it never refuses the new request, which no caller retries.
  const c = request(); await f.enqueue(c);
  assert.equal(f.row(a.delivery_id).state, 'terminal', 'row stays until its receipt is confirmed');
  assert.equal(f.row(c.delivery_id).state, 'pending');
  assert.equal(f.dispatches.length, 2);
  await f.restart();
  await f.enqueue(a);
  assert.equal(f.dispatches.length, 2, 'a terminal row deduplicates its own replay');
  const d = request(); await f.enqueue(d);
  assert.equal(f.row(a.delivery_id), undefined, 'the committed receipt is found and the row retires');
  assert.equal(f.dispatches.length, 2, 'same-seat successors are still pending');
});

await scenario('maintenance retires audited work without another admission', async f => {
  const req = request(); await f.enqueue(req); await f.bind(req); await f.complete(req);
  const tag = f.row(req.delivery_id).tag;
  await f.call('tick'); // Publish the audit.
  await f.restart(); await f.call('tick'); // Validate it before issuing the receipt.
  assert.equal(f.row(req.delivery_id), undefined);
  assert.equal(f.refs.get(`refs/tags/golem-terminal/${req.delivery_id}`), receipt(tag));
  assert.ok(f.refs.has(`refs/tags/golem-admin/${req.delivery_id}`));
  const before = f.puts.length;
  await f.restart(); await f.call('tick'); await f.enqueue(req);
  assert.equal(f.puts.length, before, 'idle maintenance and duplicate delivery write no journal');
  assert.equal(f.dispatches.length, 1);
});

await scenario('conflicting retirement receipt keeps the row and still admits', async f => {
  const a = request(); await f.enqueue(a); await f.bind(a); await f.complete(a);
  // Neither maintenance nor admission may replace a receipt naming a different request tag.
  f.refs.set(`refs/tags/golem-terminal/${a.delivery_id}`, 'f'.repeat(40));
  await f.call('tick');
  assert.equal(f.row(a.delivery_id).state, 'terminal');
  const b = request(); await f.enqueue(b);
  assert.equal(f.row(a.delivery_id).state, 'terminal', 'row stays while its receipt conflicts');
  assert.ok(f.row(b.delivery_id), 'the new request is admitted');
  assert.equal(f.refs.get(`refs/tags/golem-terminal/${a.delivery_id}`), 'f'.repeat(40), 'the conflicting receipt is never replaced');
});

await scenario('rows in flight across an ops workflow change still audit and retire', async f => {
  const a = request(); await f.enqueue(a);
  const tag = f.row(a.delivery_id).tag;
  assert.equal(f.rootType(tag), 'blob', 'request records are rooted in a blob, never a commit');
  await f.bind(a);
  f.pin(); // A runner pin lands while the run is in flight.
  await f.complete(a); await f.call('tick');
  assert.ok(f.refs.has(`refs/tags/golem-admin/${a.delivery_id}`), 'the audit is published after the change');
  const b = request(); await f.enqueue(b);
  assert.equal(f.row(a.delivery_id), undefined, 'the row retires after the change');
  assert.equal(f.refs.get(`refs/tags/golem-terminal/${a.delivery_id}`), receipt(tag));
});

await scenario('legacy commit-rooted rows retire with a blob receipt after an ops workflow change', async f => {
  const a = request(); await f.enqueue(a); await f.bind(a);
  const tag = f.row(a.delivery_id).tag;
  f.tags.get(tag).object = {type: 'commit', sha: head}; // As written before records were blob-rooted.
  await f.complete(a); await f.call('tick');
  assert.ok(f.refs.has(`refs/tags/golem-admin/${a.delivery_id}`), 'audited while workflows still matched');
  f.pin();
  const b = request(); await f.enqueue(b);
  assert.equal(f.row(a.delivery_id), undefined, 'a blob receipt never touches the old commit');
  assert.equal(f.refs.get(`refs/tags/golem-terminal/${a.delivery_id}`), receipt(tag));
});

await scenario('a receipt in the request-tag form still retires its row', async f => {
  const a = request(); await f.enqueue(a); await f.bind(a); await f.complete(a); await f.call('tick');
  const tag = f.row(a.delivery_id).tag;
  f.refs.set(`refs/tags/golem-terminal/${a.delivery_id}`, tag); // Written before receipts became blobs.
  const b = request(); await f.enqueue(b);
  assert.equal(f.row(a.delivery_id), undefined, 'the legacy receipt is accepted');
  assert.equal(f.refs.get(`refs/tags/golem-terminal/${a.delivery_id}`), tag, 'and never rewritten');
});

await scenario('a legacy commit-rooted row audited only after an ops workflow change waits without blocking admission', async f => {
  const a = request(); await f.enqueue(a); await f.bind(a);
  f.tags.get(f.row(a.delivery_id).tag).object = {type: 'commit', sha: head}; // As written before records were blob-rooted.
  await f.complete(a);
  f.pin(); // The pin lands before its audit is published.
  await f.call('tick');
  assert.ok(!f.refs.has(`refs/tags/golem-admin/${a.delivery_id}`), 'its audit cannot reach the old commit');
  const b = request(); await f.enqueue(b);
  assert.equal(f.row(a.delivery_id).state, 'terminal', 'it stays until someone resolves it');
  assert.ok(f.row(b.delivery_id), 'admission continues');
});

await scenario('incomplete legacy API metadata blocks grants', async f => {
  f.malformedList = true;
  const req = request();
  assert.equal((await f.enqueue(req)).state, 'pending');
  assert.equal(f.dispatches.length, 0);
  f.malformedList = false; await f.call('tick');
  assert.equal(f.dispatches.length, 1);
});
await scenario('stop selects latest active mention only; older mention, pending mention, events and schedules remain', async f => {
  const older = request('alice', 'older', {check_run_id: 101});
  const latest = request('bob', 'latest', {check_run_id: 102});
  const event = request('carol', 'event', {trigger: 'event', check_run_id: 103});
  const schedule = request('dave', 'schedule', {trigger: 'schedule', check_run_id: 104});
  const pending = request('bob', 'pending', {check_run_id: 105});
  const elsewhere = request('erin', 'elsewhere', {issue_number: 2, check_run_id: 106});
  for (const [i, req] of [older, latest, event, schedule, elsewhere].entries()) { await f.enqueue(req); await f.bind(req, 3000 + i); }
  await f.enqueue(pending);
  const result = await f.call('stop', {repository, issue_number: 1});
  assert.equal(result.count, 1);
  assert.equal(f.row(latest.delivery_id).state, 'stop_requested');
  assert.deepEqual(f.cancels, [3001]);
  for (const req of [older, event, schedule, elsewhere]) assert.equal(f.row(req.delivery_id).state, 'bound');
  assert.equal(f.row(pending.delivery_id).state, 'pending');
  await f.restart(); await f.call('tick');
  assert.ok(f.cancels.every(id => id === 3001));
  for (const req of [older, event, schedule, elsewhere]) assert.equal(f.row(req.delivery_id).state, 'bound');
});

await scenario('without active mention stop selects only latest pending mention, never unattended work', async f => {
  f.runs.set(1, {id: 1, status: 'queued'});
  const older = request('member', 'older', {check_run_id: 201});
  const latest = request('member', 'latest', {check_run_id: 202});
  const event = request('member', 'event', {trigger: 'event', check_run_id: 203});
  const schedule = request('member', 'schedule', {trigger: 'schedule', check_run_id: 204});
  for (const req of [older, latest, event, schedule]) await f.enqueue(req);
  assert.equal((await f.call('stop', {repository, issue_number: 1})).count, 1);
  assert.equal(f.row(latest.delivery_id).state, 'terminal');
  for (const req of [older, event, schedule]) assert.equal(f.row(req.delivery_id).state, 'pending');
  assert.equal(f.cancels.length, 0);
  assert.equal(f.dispatches.length, 0);
  assert.equal((await f.call('stop', {repository, issue_number: 99})).count, 0);
});

await scenario('stop in the dashboard issue selects the latest dashboard run like a mention, never events', async f => {
  const event = request('carol', 'event', {trigger: 'event', check_run_id: 301});
  const board = request('bob', 'board', {trigger: 'dashboard', comment_id: null, actor_login: 'bob', check_run_id: 302});
  for (const [i, req] of [event, board].entries()) { await f.enqueue(req); await f.bind(req, 4000 + i); }
  assert.equal((await f.call('stop', {repository, issue_number: 1})).count, 1);
  assert.equal(f.row(board.delivery_id).state, 'stop_requested');
  assert.deepEqual(f.cancels, [4001]);
  assert.equal(f.row(event.delivery_id).state, 'bound');
});

await scenario('crash after bind: successful and failed terminal workflows receive blocked audits before release', async f => {
  for (const [i, conclusion] of ['success', 'failure'].entries()) {
    const req = request('member', `crash${i}`, {check_run_id: 301 + i, model: 'explicit-model'});
    await f.enqueue(req); await f.bind(req, 4000 + i);
    const check = f.checkState.get(req.check_run_id);
    check.status = i === 0 ? 'queued' : 'in_progress';
    check.output = {summary: 'outcome: running'};
    Object.assign(f.runs.get(4000 + i), {status: 'completed', conclusion});
    f.onCheckPatch = id => {
      assert.equal(id, req.check_run_id);
      assert.equal(f.row(req.delivery_id).state, 'bound', 'repair must precede durable resource release');
    };
    await f.restart(); await f.call('tick');
    assert.equal(f.row(req.delivery_id).state, 'terminal');
    const repaired = f.checkState.get(req.check_run_id);
    assert.equal(repaired.status, 'completed'); assert.equal(repaired.conclusion, 'failure');
    const lines = repaired.output.summary.split('\n');
    for (const line of ['outcome: blocked', 'seat: member/anthropic', 'harness: claude', 'model: unobserved', 'budget: 1800s', `log: https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/${4000 + i}`]) assert.ok(lines.includes(line));
    assert.ok(lines.some(line => line.startsWith('reason: ') && line.includes(conclusion) && line.includes('unconfirmed')));
  }
});

await scenario('terminal reconciliation preserves valid native audits, repairs completed checks lacking valid audit', async f => {
  const req = request('member', 'native', {check_run_id: 401});
  await f.enqueue(req); await f.bind(req, 5000);
  const native = {...f.checkState.get(401), status: 'completed', conclusion: 'neutral', output: {summary: 'outcome: incomplete\nseat: member/anthropic\nharness: claude\nmodel: resolved-model\nbudget: 1800s\nlog: https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/5000\nreason: native budget exhausted'}};
  f.checkState.set(401, structuredClone(native));
  Object.assign(f.runs.get(5000), {status: 'completed', conclusion: 'failure'});
  await f.restart(); await f.call('tick');
  assert.equal(f.row(req.delivery_id).state, 'terminal');
  assert.deepEqual(f.checkState.get(401), native);
  assert.equal(f.checks.length, 0, 'valid completed native audit must not be overwritten');
  const cancelled = request('member', 'native-cancelled', {check_run_id: 403});
  await f.enqueue(cancelled); await f.bind(cancelled, 5002);
  const cancelledAudit = {...native, id: 403, name: 'golem/native-cancelled', output: {summary: native.output.summary.replace('/runs/5000', '/runs/5002')}};
  f.checkState.set(403, structuredClone(cancelledAudit));
  Object.assign(f.runs.get(5002), {status: 'completed', conclusion: 'cancelled'});
  await f.call('tick');
  assert.deepEqual(f.checkState.get(403), cancelledAudit, 'workflow cancellation after native publication must not erase valid audit');
  assert.equal(f.checks.length, 0);
  const malformed = request('member', 'missing-audit', {check_run_id: 402});
  await f.enqueue(malformed); await f.bind(malformed, 5001);
  f.checkState.set(402, {...f.checkState.get(402), status: 'completed', conclusion: 'success', output: null});
  Object.assign(f.runs.get(5001), {status: 'completed', conclusion: 'success'});
  await f.call('tick');
  assert.equal(f.row(malformed.delivery_id).state, 'terminal');
  assert.ok(f.checkState.get(402).output.summary.startsWith('outcome: blocked\n'));
});

await scenario('missing check or failed blocked-audit repair retains resources; fair cursor reaches other owners', async f => {
  const requests = Array.from({length: 5}, (_, i) => request(`seat${i}`, `crash${i}`, {check_run_id: 501 + i}));
  for (const [i, req] of requests.entries()) {
    await f.enqueue(req); await f.bind(req, 6000 + i);
    Object.assign(f.runs.get(6000 + i), {status: 'completed', conclusion: i % 2 ? 'failure' : 'success'});
  }
  f.checkMissing = 501;
  f.checkFailure = 502;
  const successor = request('seat0', 'successor', {check_run_id: 506});
  await f.enqueue(successor);
  await f.call('tick'); await f.restart(); await f.call('tick');
  assert.equal(f.row(requests[0].delivery_id).state, 'bound');
  assert.equal(f.row(requests[1].delivery_id).state, 'bound');
  assert.equal(f.row(successor.delivery_id).state, 'pending');
  for (const req of requests.slice(2)) assert.equal(f.row(req.delivery_id).state, 'terminal');
  assert.equal(f.dispatches.length, 5);
  f.checkMissing = null; f.checkFailure = null;
  await f.restart(); await f.call('tick'); await f.call('tick');
  for (const req of requests) assert.equal(f.row(req.delivery_id).state, 'terminal');
  assert.equal(f.row(successor.delivery_id).state, 'dispatching');
  assert.equal(f.dispatches.length, 6);
});
// The optional producer/consumer check invokes unchanged Github::check_reason, not a JS
// transcription of its six outcomes or DispatchV1::summary. Only transport is local.
async function nativeAudits() {
  const scratch = await mkdtemp(join(tmpdir(), 'golem-native-audits-'));
  const root = fileURLToPath(new URL('../../', import.meta.url));
  const rustString = value => JSON.stringify(value.replaceAll('\\', '/'));
  const captured = [];
  const server = createServer(async (req, res) => {
    try {
      assert.equal(req.method, 'PATCH');
      assert.equal(req.url, `/repos/${repository}/check-runs/10`);
      const chunks = [];
      let size = 0;
      for await (const chunk of req) { size += chunk.length; assert.ok(size <= 65536); chunks.push(chunk); }
      assert.ok(captured.length < 6);
      captured.push(JSON.parse(Buffer.concat(chunks)));
      res.writeHead(200, {'Content-Type': 'application/json'}); res.end('{}');
    } catch { res.writeHead(500); res.end('{}'); }
  });
  try {
    await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
    const url = `http://127.0.0.1:${server.address().port}`;
    const manifest = await readFile(new URL('../../runner/Cargo.toml', import.meta.url), 'utf8');
    const dependencies = manifest.split('[dependencies]')[1].split('[lints]')[0].replace('path = "../router"', `path = ${rustString(join(root, 'router'))}`);
    await writeFile(join(scratch, 'Cargo.toml'), `[package]\nname = "coordinator-native-audits"\nversion = "0.0.0"\nedition = "2024"\n[dependencies]\ngolem-runner = {path = ${rustString(join(root, 'runner'))}}\n${dependencies}`);
    await copyFile(join(root, 'Cargo.lock'), join(scratch, 'Cargo.lock'));
    await mkdir(join(scratch, 'src'));
    await writeFile(join(scratch, 'src/main.rs'), `#![allow(dead_code)]
mod github {
    include!(${rustString(join(root, 'runner/src/github.rs'))});
    pub fn fixture(base_url: String) -> Github {
        Github {client: reqwest::Client::builder().no_proxy().timeout(std::time::Duration::from_secs(5)).build().unwrap(), base_url}
    }
}
use std::io::Read;
#[tokio::main]
async fn main() {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input).unwrap();
    let request: golem_runner::DispatchV1 = serde_json::from_str(&input).unwrap();
    let github = github::fixture(std::env::args().nth(1).unwrap());
    for outcome in ["changed", "replied", "no_change", "incomplete", "blocked", "stopped"] {
        github.check_reason(&request, "synthetic-token", outcome, "runner-model", "7000", Some("runner-produced fixture reason"), &golem_runner::OutputGuard::default()).await.unwrap();
    }
}
`);
    const started = Date.now();
    await new Promise((resolve, reject) => {
      const child = spawn('cargo', ['run', '--offline', '--quiet', '--manifest-path', join(scratch, 'Cargo.toml'), '--target-dir', join(scratch, 'target'), '--', url], {cwd: root, stdio: ['pipe', 'inherit', 'inherit'], timeout: 300000});
      child.on('error', reject);
      child.on('close', code => code === 0 ? resolve() : reject(new Error(`native audit producer exited ${code}`)));
      child.stdin.end(JSON.stringify(request()));
    });
    assert.equal(captured.length, 6);
    assert.ok(captured.find(a => a.output.summary.startsWith('outcome: no_change\n')).output.summary.includes('\nreason: runner-produced fixture reason'));
    console.log(`Native Rust audit producer: six payloads captured in ${Date.now() - started}ms; temporary build removed after capture.`);
    return captured;
  } finally {
    await new Promise(resolve => server.close(resolve));
    await rm(scratch, {recursive: true, force: true, maxRetries: 5, retryDelay: 100});
  }
}
// Successor IDs are the sha256-derived UUID of `retry/<root delivery id>/<attempt>`.
// A quota resumption appends `/quota`; `attempt` counts transient retries used.
function retryId(root, attempt, quota = false) {
  const bytes = createHash('sha256').update(`retry/${root}/${attempt}${quota ? '/quota' : ''}`).digest().subarray(0, 16);
  bytes[6] = (bytes[6] & 0x0f) | 0x80;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const hex = bytes.toString('hex');
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}
const retrySummary = (req, runId) => `outcome: retrying\nseat: ${req.seat_login}/${req.provider}\nharness: ${req.harness}\nmodel: observed-model\nbudget: ${req.timeout_seconds}s\nlog: https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/${runId}`;
// As the runner will: a `retrying` check first, then the signed completion of the bound run.
async function retrying(f, req, retry = {class: 'transient'}, status = 200) {
  const row = f.row(req.delivery_id);
  Object.assign(f.runs.get(row.run_id), {status: 'completed', conclusion: 'success'});
  Object.assign(f.checkState.get(req.check_run_id), {status: 'completed', conclusion: 'neutral', output: {summary: retrySummary(req, row.run_id)}});
  // 'none' sends the `retrying` check without a retry request.
  return f.call('complete', {request_id: row.id, generation: row.generation, run_id: row.run_id, attempt: row.attempt, containers_destroyed: true, publication_complete: true, ...(retry === 'none' ? {} : {retry})}, status);
}
// Let scheduled delays and pauses elapse in the authoritative journal.
function elapse(f) {
  const q = f.queue();
  for (const row of q.records) if (row.retry?.at) row.retry.at = Date.now() - 1;
  for (const seat of Object.keys(q.paused ?? {})) q.paused[seat] = Date.now() - 1;
  f.index = {sha: f.sha(), content: Buffer.from(JSON.stringify(q)).toString('base64')};
}
async function ticks(f, done, limit = 4) { for (let i = 0; i < limit && !done(); i++) await f.call('tick'); assert.ok(done()); }

await scenario('a transient failure releases the seat at once, then one fresh run follows on a new check', async f => {
  f.enforceCallBudget = true;
  const req = request(), other = request('member', 'other', {check_run_id: 11});
  await f.enqueue(req); await f.enqueue(other);
  assert.equal((await f.bind(req, 1000)).retries_left, 2);
  const before = Date.now();
  const done = await retrying(f, req);
  const retry = f.row(req.delivery_id).retry;
  assert.equal(f.row(req.delivery_id).state, 'terminal');
  assert.deepEqual({...retry, at: undefined}, {state: 'pending', class: 'transient', retry_attempt: 1, quota_resumed: false, at: undefined});
  assert.ok(retry.at >= before + 5 * 60000 && retry.at <= Date.now() + 5 * 60000, 'first retry after five minutes');
  assert.deepEqual(done, {state: 'terminal', retry_at: new Date(retry.at).toISOString()});
  assert.equal(f.dispatches.at(-1).delivery_id, other.delivery_id, 'the seat is released at once');
  const journal = f.index.content;
  assert.deepEqual(await retrying(f, req), done);
  assert.equal(f.index.content, journal, 'a replayed completion changes nothing');
  await f.call('tick'); await f.call('tick');
  assert.equal(f.created, undefined, 'no successor before its delay');
  assert.ok(!f.refs.has(`refs/tags/golem-admin/${req.delivery_id}`), 'an open retry is neither audited nor retired');
  await f.bind(other, 1001); await f.complete(other);
  const resource = f.row(req.delivery_id).resource;
  elapse(f);
  const id = retryId(req.delivery_id, 1);
  await ticks(f, () => f.dispatches.at(-1).delivery_id === id);
  assert.equal(f.created.length, 1);
  const check = f.created[0];
  assert.deepEqual({name: check.name, head_sha: check.head_sha, status: check.status, external_id: check.external_id}, {name: 'golem/hello', head_sha: head, status: 'queued', external_id: id});
  assert.match(check.output.summary, /^retry: transient 1 of 2$/m);
  assert.match(check.output.summary, /^seat: member\/anthropic$/m);
  const successor = f.row(id);
  assert.deepEqual([successor.retry_of, successor.retry_attempt, successor.seat, successor.resource], [req.delivery_id, 1, 'member/anthropic', resource]);
  const [first, sent] = [f.dispatches[0], f.dispatches.at(-1)];
  const wire = ({delivery_id, check_run_id, queue_generation, ...rest}) => rest;
  assert.deepEqual(wire(sent), wire(first), 'same head, seat, golem, trigger and instructions; no new wire fields');
  assert.equal(sent.check_run_id, 500);
  // Once promoted, the original audits as `retrying` and retires like any terminal row.
  await ticks(f, () => f.row(req.delivery_id) === undefined, 8);
  assert.ok(f.refs.has(`refs/tags/golem-terminal/${req.delivery_id}`));
  assert.equal(JSON.parse(f.tags.get(f.refs.get(`refs/tags/golem-admin/${req.delivery_id}`)).message).outcome, 'retrying');
  assert.equal(f.created.length, 1);
  assert.equal(f.dispatches.filter(d => d.delivery_id === id).length, 1);
});

await scenario('at most two retries, after five and twenty minutes; a third request closes the check as blocked', async f => {
  f.enforceCallBudget = true;
  const req = request(); await f.enqueue(req); await f.bind(req, 1000); await retrying(f, req);
  elapse(f); await f.call('tick');
  const first = {...req, delivery_id: retryId(req.delivery_id, 1), check_run_id: 500};
  assert.equal((await f.bind(first, 1001)).retries_left, 1);
  const before = Date.now();
  await retrying(f, first);
  const retry = f.row(first.delivery_id).retry;
  assert.equal(retry.retry_attempt, 2);
  assert.ok(retry.at >= before + 20 * 60000 && retry.at <= Date.now() + 20 * 60000, 'second retry after twenty minutes');
  elapse(f); await f.call('tick');
  const second = {...req, delivery_id: retryId(req.delivery_id, 2), check_run_id: 501};
  assert.deepEqual([f.row(second.delivery_id).retry_of, f.row(second.delivery_id).retry_attempt], [req.delivery_id, 2], 'provenance names the original request');
  assert.equal((await f.bind(second, 1002)).retries_left, 0);
  assert.deepEqual(await retrying(f, second), {state: 'terminal'});
  assert.deepEqual(f.row(second.delivery_id).retry, {state: 'refused', class: 'transient', reason: 'retries exhausted'});
  await ticks(f, () => f.row(second.delivery_id).retry.closed === true);
  const check = f.checkState.get(501);
  assert.equal(check.conclusion, 'failure');
  assert.match(check.output.summary, /^outcome: blocked$/m);
  assert.match(check.output.summary, /^reason: transient failure; retry not scheduled \(retries exhausted\)$/m);
  elapse(f); await f.call('tick'); await f.call('tick');
  assert.equal(f.created.length, 2, 'no third successor');
  assert.equal(f.dispatches.length, 3);
});

await scenario('reconciled outcomes, stops and operator releases never retry', async f => {
  f.enforceCallBudget = true;
  // The workflow ends without a completion: reconciliation never promises the run the check names.
  const inferred = request('member'); await f.enqueue(inferred); await f.bind(inferred, 1000);
  Object.assign(f.runs.get(1000), {status: 'completed', conclusion: 'success'});
  Object.assign(f.checkState.get(10), {status: 'completed', conclusion: 'neutral', output: {summary: retrySummary(inferred, 1000)}});
  await f.call('tick');
  assert.equal(f.row(inferred.delivery_id).state, 'terminal');
  assert.match(f.checkState.get(10).output.summary, /^outcome: blocked$/m);
  const repaired = f.index.content;
  assert.deepEqual(await f.call('complete', {request_id: inferred.delivery_id, generation: f.row(inferred.delivery_id).generation, run_id: 1000, attempt: 1, retry: {class: 'transient'}}), {state: 'terminal'});
  assert.equal(f.row(inferred.delivery_id).retry, undefined, 'a late completion of a reconciled row is not retried');
  assert.equal(f.index.content, repaired);
  // A stop requested during the run wins over the runner's retry request.
  const stopped = request('stopper', 'stopped', {check_run_id: 11}); await f.enqueue(stopped); await f.bind(stopped, 1001);
  assert.equal((await f.call('stop', {repository, issue_number: 1})).count, 1);
  await retrying(f, stopped);
  assert.equal(f.row(stopped.delivery_id).retry, undefined);
  assert.match(f.checkState.get(11).output.summary, /^outcome: stopped$/m);
  // An operator release made the row terminal before the late signed completion arrived.
  const released = request('member', 'released', {check_run_id: 12}); await f.enqueue(released); await f.bind(released, 77);
  Object.assign(f.runs.get(77), {status: 'completed', conclusion: 'success'});
  completedCheck(f.checkState.get(12));
  await confirm(f, released, 'release', await preview(f, released, 'release'));
  assert.deepEqual(await f.call('complete', {request_id: released.delivery_id, generation: f.row(released.delivery_id).generation, run_id: 77, attempt: 1, retry: {class: 'quota'}}), {state: 'terminal'});
  assert.equal(f.row(released.delivery_id).retry, undefined);
  assert.equal(f.queue().paused, undefined, 'and pauses no seat');
  elapse(f); await f.call('tick');
  assert.equal(f.created, undefined);
});

await scenario('a stop or an operator cancellation cancels a pending retry and closes its checks', async f => {
  f.enforceCallBudget = true;
  const mention = request('member'); await f.enqueue(mention); await f.bind(mention, 1000); await retrying(f, mention);
  // The successor check exists, but its request tag does not yet.
  elapse(f);
  f.fault = {method: 'POST', path: /\/git\/blobs$/, mode: 'refused'};
  await f.call('tick');
  assert.equal(f.row(mention.delivery_id).retry.check_run_id, 500);
  assert.equal(f.row(retryId(mention.delivery_id, 1)), undefined);
  assert.deepEqual(await f.call('stop', {repository, issue_number: 1}), {state: 'stop_requested', count: 1});
  assert.equal(f.row(mention.delivery_id).retry.state, 'cancelled');
  await ticks(f, () => f.row(mention.delivery_id)?.retry?.closed === true);
  for (const id of [10, 500]) {
    assert.equal(f.checkState.get(id).conclusion, 'cancelled');
    assert.match(f.checkState.get(id).output.summary, /^outcome: stopped$/m);
  }
  // An owner cancels another pending retry from the queue view.
  const board = request('other', 'board', {check_run_id: 11, trigger: 'event', comment_id: null, actor_id: null, actor_login: null, owner: 'other'});
  await f.enqueue(board); await f.bind(board, 1001); await retrying(f, board);
  const view = await f.call('queue_view', {actor: operator});
  assert.deepEqual(view.rows.find(row => row.id === board.delivery_id).retry, {state: 'pending', at: new Date(f.row(board.delivery_id).retry.at).toISOString()});
  assert.equal((await f.call('stop', {repository, issue_number: 1})).count, 0, 'a stop never selects unattended work');
  const proof = await preview(f, board, 'cancel');
  assert.equal(proof.eligible, true);
  await confirm(f, board, 'cancel', proof);
  assert.equal(f.row(board.delivery_id).retry.state, 'cancelled');
  assert.equal(f.row(board.delivery_id).operator_action.actor_login, 'fixture-owner');
  assert.equal((await preview(f, board, 'cancel')).reason, 'terminal');
  await ticks(f, () => f.row(board.delivery_id)?.retry?.closed === true);
  assert.match(f.checkState.get(11).output.summary, /^outcome: stopped$/m);
  elapse(f); await f.call('tick'); await f.call('tick');
  assert.equal(f.created.length, 1, 'no successor after cancellation');
  assert.equal(f.dispatches.length, 2);
});

await scenario('a quota pause holds the seat until reset, then retries the original once', async f => {
  f.enforceCallBudget = true;
  const req = request(), queued = request('member', 'other', {check_run_id: 11});
  await f.enqueue(req); await f.enqueue(queued); await f.bind(req, 1000);
  const resume = Math.floor(Date.now() / 1000) + 7200;
  assert.deepEqual(await retrying(f, req, {class: 'quota', resume_at: resume}), {state: 'terminal', retry_at: new Date(resume * 1000).toISOString()});
  assert.deepEqual(f.queue().paused, {'member/anthropic': resume * 1000});
  assert.deepEqual(f.row(req.delivery_id).retry, {state: 'pending', class: 'quota', at: resume * 1000, retry_attempt: 0, quota_resumed: true});
  await f.call('tick');
  assert.equal(f.dispatches.length, 1, 'queued runs of a paused seat wait');
  assert.equal(f.row(queued.delivery_id).state, 'pending');
  const elsewhere = request('other', 'third', {check_run_id: 12}); await f.enqueue(elsewhere);
  assert.equal(f.dispatches.at(-1).delivery_id, elsewhere.delivery_id, 'other seats keep running');
  const view = await f.call('queue_view', {actor: operator});
  assert.deepEqual(view.paused, [{seat: 'member/anthropic', until: new Date(resume * 1000).toISOString()}]);
  assert.ok(!view.next.includes(queued.delivery_id));
  elapse(f); await f.call('tick');
  assert.equal(f.queue().paused['member/anthropic'], undefined, 'an ended pause is pruned');
  assert.equal(f.dispatches.find(d => d.delivery_id === queued.delivery_id) !== undefined, true, 'waiting work resumes in journal order');
  const resumed = f.row(retryId(req.delivery_id, 0, true));
  assert.deepEqual([resumed.state, resumed.retry_attempt, resumed.quota_resumed], ['pending', 0, true], 'the resumption waits behind it for the seat');
  assert.match(f.created[0].output.summary, /^retry: resumed after a provider quota reset$/m);
  // An unknown reset pauses for an hour; a runner reset within a week is honoured; a later one is capped at seven days.
  const week = Math.floor(Date.now() / 1000) + 6 * 86400;
  for (const [i, seat, retry, bounds] of [
    [0, 'hour', {class: 'quota'}, (start, end) => [start + 3600000, end + 3600000]],
    [1, 'week', {class: 'quota', resume_at: week}, () => [week * 1000, week * 1000]],
    [2, 'month', {class: 'quota', resume_at: week + 30 * 86400}, (start, end) => [start + 7 * 86400000, end + 7 * 86400000]],
  ]) {
    const run = request(seat, seat, {check_run_id: 13 + i});
    await f.enqueue(run); await f.bind(run, 1003 + i);
    const start = Date.now();
    await retrying(f, run, retry);
    const [low, high] = bounds(start, Date.now());
    const until = f.queue().paused[`${seat}/anthropic`];
    assert.ok(until >= low && until <= high, `${seat} pause bound`);
    assert.equal(f.row(run.delivery_id).retry.at, until, 'the resumption follows the reset');
  }
});

await scenario('quota resumption and transient retries are separate budgets; a second quota stop ends blocked', async f => {
  f.enforceCallBudget = true;
  const req = request(); await f.enqueue(req);
  // Transient, then quota: the resumption keeps the transient budget left.
  assert.deepEqual(await f.bind(req, 1000), {state: 'granted', retries_left: 2, quota_resumable: true});
  await retrying(f, req);
  elapse(f); await f.call('tick');
  const transient = {...req, delivery_id: retryId(req.delivery_id, 1), check_run_id: 500};
  assert.deepEqual(await f.bind(transient, 1001), {state: 'granted', retries_left: 1, quota_resumable: true});
  await retrying(f, transient, {class: 'quota'});
  assert.deepEqual({...f.row(transient.delivery_id).retry, at: undefined}, {state: 'pending', class: 'quota', at: undefined, retry_attempt: 1, quota_resumed: true});
  elapse(f); await f.call('tick');
  const resumed = {...req, delivery_id: retryId(req.delivery_id, 1, true), check_run_id: 501};
  assert.deepEqual([f.row(resumed.delivery_id).retry_of, f.row(resumed.delivery_id).retry_attempt, f.row(resumed.delivery_id).quota_resumed], [req.delivery_id, 1, true]);
  assert.match(f.created[1].output.summary, /^retry: transient 1 of 2, resumed after a provider quota reset$/m);
  assert.deepEqual(await f.bind(resumed, 1002), {state: 'granted', retries_left: 1, quota_resumable: false});
  // A resumed run still has its transient retry left.
  await retrying(f, resumed);
  assert.equal(f.row(resumed.delivery_id).retry.state, 'pending');
  elapse(f); await f.call('tick');
  const last = {...req, delivery_id: retryId(req.delivery_id, 2, true), check_run_id: 502};
  assert.deepEqual(await f.bind(last, 1003), {state: 'granted', retries_left: 0, quota_resumable: false});
  // Quota used up again after its one resumption: the seat still pauses, the run ends blocked.
  const queued = request('member', 'other', {check_run_id: 11}); await f.enqueue(queued);
  const reset = Math.floor(Date.now() / 1000) + 3600;
  assert.deepEqual(await retrying(f, last, {class: 'quota', resume_at: reset}), {state: 'terminal'});
  assert.deepEqual(f.row(last.delivery_id).retry, {state: 'refused', class: 'quota', reason: 'quota already resumed once'});
  assert.equal(f.queue().paused['member/anthropic'], reset * 1000);
  assert.equal(f.row(queued.delivery_id).state, 'pending', 'the seat waits for its reset');
  await ticks(f, () => f.row(last.delivery_id)?.retry?.closed === true);
  const check = f.checkState.get(502);
  assert.equal(check.conclusion, 'failure');
  assert.match(check.output.summary, /^outcome: blocked$/m);
  assert.match(check.output.summary, /^reason: provider quota used up; run not resumed \(quota already resumed once\)$/m);
  elapse(f); await f.call('tick'); await f.call('tick');
  assert.equal(f.created.length, 3, 'at most four runs per request');
  assert.ok(f.dispatches.some(d => d.delivery_id === queued.delivery_id), 'queued work runs after the reset');
});

await scenario('a quota stop after both transient retries still resumes once', async f => {
  f.enforceCallBudget = true;
  const req = request(); await f.enqueue(req); await f.bind(req, 1000); await retrying(f, req);
  elapse(f); await f.call('tick');
  const first = {...req, delivery_id: retryId(req.delivery_id, 1), check_run_id: 500};
  await f.bind(first, 1001); await retrying(f, first);
  elapse(f); await f.call('tick');
  const second = {...req, delivery_id: retryId(req.delivery_id, 2), check_run_id: 501};
  assert.deepEqual(await f.bind(second, 1002), {state: 'granted', retries_left: 0, quota_resumable: true});
  await retrying(f, second, {class: 'quota'});
  assert.equal(f.row(second.delivery_id).retry.state, 'pending');
  elapse(f); await f.call('tick');
  const resumed = {...req, delivery_id: retryId(req.delivery_id, 2, true), check_run_id: 502};
  assert.deepEqual(await f.bind(resumed, 1003), {state: 'granted', retries_left: 0, quota_resumable: false});
  assert.deepEqual(await retrying(f, resumed), {state: 'terminal'});
  assert.deepEqual(f.row(resumed.delivery_id).retry, {state: 'refused', class: 'transient', reason: 'retries exhausted'});
});

await scenario('a malformed retry request is refused before any journal write', async f => {
  const req = request(); await f.enqueue(req); await f.bind(req, 1000);
  const journal = f.index.content;
  for (const retry of [null, [], 'transient', {}, {class: 'later'}, {class: 'transient', resume_at: 1}, {class: 'quota', after_s: 1}, {class: 'quota', resume_at: -1}, {class: 'transient', after_s: 1.5}, {class: 'transient', extra: true}]) {
    await retrying(f, req, retry, 400);
    assert.equal(f.index.content, journal);
  }
  assert.equal(f.row(req.delivery_id).state, 'bound');
});

await scenario('a crash after each retry persist step converges on one check, tag and successor', async f => {
  f.enforceCallBudget = true;
  const req = request(); await f.enqueue(req); await f.bind(req, 1000);
  // The granting save is lost: the runner's communication retry grants exactly once.
  f.journalFaults = Array.from({length: 3}, () => ({match: journal => journal.records.some(row => row.retry?.state === 'pending'), mode: 'transient'}));
  await retrying(f, req, {class: 'transient'}, 503);
  assert.equal(f.row(req.delivery_id).state, 'bound');
  const blocker = request('member', 'blocker', {check_run_id: 11}); await f.enqueue(blocker);
  await retrying(f, req);
  assert.equal(f.row(req.delivery_id).retry.state, 'pending');
  await f.bind(blocker, 1001); // Holds the seat, so journal surgery below never meets a dispatched successor.
  elapse(f);
  const id = retryId(req.delivery_id, 1);
  // The check is created, its response lost: the replay finds it by external ID.
  f.fault = {method: 'POST', path: /\/check-runs$/, mode: 'lost'};
  await f.call('tick');
  assert.equal(f.row(req.delivery_id).retry.check_run_id, undefined);
  assert.ok(f.row(req.delivery_id).retry.at > Date.now(), 'a failed promotion yields to other due retries');
  elapse(f); await f.restart(); await f.call('tick');
  assert.equal(f.created.length, 1);
  assert.equal(f.row(id).retry_attempt, 1);
  const tag = f.row(id).tag;
  assert.equal(JSON.parse(f.tags.get(tag).message).check_run_id, 500, 'the request tag names the found check');
  // Rebuild the state before the request ref existed: lose that ref's response, then the final save.
  const q = f.queue();
  q.records = q.records.filter(row => row.id !== id);
  q.records.find(row => row.id === req.delivery_id).retry.state = 'pending';
  f.index = {sha: f.sha(), content: Buffer.from(JSON.stringify(q)).toString('base64')};
  for (const ref of [`golem-request/${id}`, `golem-admin/${req.delivery_id}`, 'golem-run/1000']) f.refs.delete(`refs/tags/${ref}`);
  f.fault = {method: 'POST', path: /\/git\/refs$/, mode: 'lost'};
  await f.call('tick');
  assert.ok(f.refs.has(`refs/tags/golem-request/${id}`));
  assert.equal(f.row(id), undefined);
  const recovered = f.refs.get(`refs/tags/golem-request/${id}`);
  const failures = f.row(req.delivery_id).retry.failures;
  // The one write admitting the successor and closing the retry fails all its attempts: neither half lands.
  f.journalFaults = Array.from({length: 3}, () => ({match: journal => journal.records.some(row => row.id === id), mode: 'transient'}));
  elapse(f); await f.restart(); await f.call('tick');
  assert.equal(f.journalFaults.length, 0);
  assert.equal(f.row(id), undefined);
  assert.deepEqual([f.row(req.delivery_id).retry.state, f.row(req.delivery_id).retry.failures], ['pending', failures + 1]);
  assert.equal(f.refs.get(`refs/tags/golem-request/${id}`), recovered);
  elapse(f); await f.restart(); await f.call('tick'); await f.call('tick');
  assert.equal(f.row(id).tag, recovered, 'the recovered request tag is reused, never replaced');
  assert.notEqual(recovered, tag);
  const original = f.row(req.delivery_id);
  assert.ok(original ? original.retry.state === 'enqueued' : f.refs.has(`refs/tags/golem-terminal/${req.delivery_id}`), 'promoted, or retired with a receipt');
  assert.equal(f.queue().records.filter(row => row.id === id).length, 1);
  assert.equal(f.created.length, 1, 'never a second check');
  assert.equal(f.row(id).state, 'pending', 'the successor waits for its seat');
  promotedAtomically(f);
});

// No journal write ever holds a successor whose original still waits to promote it.
function promotedAtomically(f) {
  for (const records of f.puts) {
    for (const row of records.filter(row => row.retry_of)) {
      const origin = records.find(other => other.retry?.state === 'pending' && retryId(other.retry_of ?? other.id, other.retry.retry_attempt, other.retry.quota_resumed) === row.id);
      assert.equal(origin, undefined, 'successor and enqueued state share one write');
    }
  }
}

await scenario('a cancel after a failed successor admission never dispatches it', async f => {
  f.enforceCallBudget = true;
  const req = request(); await f.enqueue(req); await f.bind(req, 1000); await retrying(f, req);
  const id = retryId(req.delivery_id, 1);
  elapse(f);
  f.journalFaults = Array.from({length: 3}, () => ({match: journal => journal.records.some(row => row.id === id), mode: 'transient'}));
  await f.call('tick');
  assert.equal(f.journalFaults.length, 0);
  assert.equal(f.row(id), undefined);
  assert.equal(f.row(req.delivery_id).retry.state, 'pending');
  assert.equal((await f.call('stop', {repository, issue_number: 1})).count, 1);
  elapse(f);
  await ticks(f, () => f.row(req.delivery_id)?.retry?.closed === true);
  for (let i = 0; i < 3; i++) await f.call('tick');
  assert.equal(f.queue().records.some(row => row.id === id), false);
  assert.equal(f.dispatches.some(sent => sent.delivery_id === id), false, 'the cancelled successor never runs');
  for (const check of [10, 500]) assert.match(f.checkState.get(check).output.summary, /^outcome: stopped$/m);
  promotedAtomically(f);
});

await scenario('a promotion failing on its last allowed attempt is refused without a successor', async f => {
  f.enforceCallBudget = true;
  const req = request(); await f.enqueue(req); await f.bind(req, 1000); await retrying(f, req);
  const id = retryId(req.delivery_id, 1);
  f.rewrite(req.delivery_id, row => { row.retry.failures = 47; row.retry.at = Date.now() - 1; });
  f.journalFaults = Array.from({length: 3}, () => ({match: journal => journal.records.some(row => row.id === id), mode: 'transient'}));
  await f.call('tick');
  assert.equal(f.journalFaults.length, 0);
  assert.deepEqual([f.row(req.delivery_id).retry.state, f.row(req.delivery_id).retry.reason, f.row(req.delivery_id).retry.failures], ['refused', 'promotion failed', 48]);
  assert.equal(f.row(id), undefined, 'the refusal never lands beside a successor');
  await ticks(f, () => f.row(req.delivery_id)?.retry?.closed === true);
  assert.match(f.checkState.get(10).output.summary, /^reason: transient failure; retry not scheduled \(promotion failed\)$/m);
  assert.match(f.checkState.get(500).output.summary, /^outcome: stopped$/m, 'its created successor check is closed');
  assert.match(f.checkState.get(500).output.summary, /^log: https:\/\/github.com\/isp-insoft-gmbh\/isp-golem-xiv-ops\/actions$/m, 'a check without a run links no run');
  for (let i = 0; i < 2; i++) { elapse(f); await f.call('tick'); }
  assert.equal(f.dispatches.some(sent => sent.delivery_id === id), false);
  promotedAtomically(f);
});

await scenario('a refused retry closes and retires even when the orphan-check listing keeps failing', async f => {
  f.enforceCallBudget = true;
  const req = request(); await f.enqueue(req); await f.bind(req, 1000); await retrying(f, req);
  f.checkListFailure = 422; // Promotion and the closing lookup both need this listing.
  f.rewrite(req.delivery_id, row => { row.retry.failures = 47; row.retry.at = Date.now() - 1; });
  await f.call('tick');
  assert.deepEqual([f.row(req.delivery_id).retry.state, f.row(req.delivery_id).retry.reason], ['refused', 'promotion failed']);
  await ticks(f, () => f.row(req.delivery_id) === undefined, 8);
  assert.match(f.checkState.get(10).output.summary, /^reason: transient failure; retry not scheduled \(promotion failed\)$/m);
  assert.ok(f.refs.has(`refs/tags/golem-terminal/${req.delivery_id}`));
  assert.equal(f.created, undefined);
});

await scenario('promotion failures back off and give up after about a day', async f => {
  f.enforceCallBudget = true;
  const req = request(); await f.enqueue(req); await f.bind(req, 1000); await retrying(f, req);
  // The successor check creation keeps failing; its lost response is never seen.
  f.checkCreateFailure = true;
  for (const failures of [1, 2]) {
    elapse(f); const before = Date.now(); await f.call('tick');
    const retry = f.row(req.delivery_id).retry;
    assert.equal(retry.failures, failures);
    assert.ok(retry.at >= before + failures * 60000, 'each failure waits one minute longer');
  }
  f.rewrite(req.delivery_id, row => { row.retry.failures = 47; row.retry.at = Date.now() - 1; });
  await f.call('tick');
  assert.deepEqual([f.row(req.delivery_id).retry.state, f.row(req.delivery_id).retry.reason], ['refused', 'promotion failed']);
  await ticks(f, () => f.row(req.delivery_id)?.retry?.closed === true);
  assert.match(f.checkState.get(10).output.summary, /^outcome: blocked$/m);
  assert.equal(f.created, undefined, 'no check was ever created');
});

await scenario('new work for a quota-paused seat is refused at admission; queued work and the resumption wait', async f => {
  f.enforceCallBudget = true;
  const req = request(), queued = request('member', 'queued', {check_run_id: 11});
  await f.enqueue(req); await f.enqueue(queued); await f.bind(req, 1000);
  // One second into a minute: the stated end rounds up, never before the pause really ends.
  const minuteMs = (Math.floor(Date.now() / 60000) + 120) * 60000;
  const reset = minuteMs / 1000 + 1;
  await retrying(f, req, {class: 'quota', resume_at: reset});
  const minute = `${new Date(minuteMs + 60000).toISOString().slice(0, 16)}Z`;
  const text = `seat paused until ${minute.slice(0, 10)} ${minute.slice(11, 16)} UTC`;
  // Completing the refused check fails once: maintenance still completes it.
  const fresh = request('member', 'fresh', {check_run_id: 12, trigger: 'schedule', comment_id: null, actor_id: null, actor_login: null, owner: 'member'});
  f.fault = {method: 'PATCH', path: /\/check-runs\/12$/, mode: 'refused'};
  assert.deepEqual(await f.enqueue(fresh), {state: 'refused', request_id: fresh.delivery_id, paused_until: minute});
  assert.equal(f.checkState.get(12).status, 'queued');
  assert.deepEqual([f.row(fresh.delivery_id).state, f.row(fresh.delivery_id).outcome, f.row(fresh.delivery_id).reason], ['terminal', 'blocked', text]);
  const tags = f.tags.size;
  assert.deepEqual(await f.enqueue(fresh), {state: 'refused', request_id: fresh.delivery_id, paused_until: minute}, 'a replay is deduplicated');
  assert.equal(f.tags.size, tags);
  await ticks(f, () => f.checkState.get(12).status === 'completed');
  assert.equal(f.checkState.get(12).conclusion, 'failure');
  assert.match(f.checkState.get(12).output.summary, new RegExp(`^reason: ${text}$`, 'm'));
  assert.equal(f.row(queued.delivery_id).state, 'pending', 'already queued work waits for the reset');
  // Other seats are admitted as usual.
  assert.equal((await f.enqueue(request('other', 'elsewhere', {check_run_id: 13}))).state, 'dispatched');
  elapse(f); await f.call('tick');
  assert.ok(f.row(retryId(req.delivery_id, 0, true)), 'the scheduled resumption is admitted, not refused');
  assert.ok(f.dispatches.some(sent => sent.delivery_id === queued.delivery_id));
  assert.equal(f.dispatches.some(sent => sent.delivery_id === fresh.delivery_id), false, 'refused work never runs');
  await ticks(f, () => f.row(fresh.delivery_id) === undefined, 8);
  assert.equal(JSON.parse(f.tags.get(f.refs.get(`refs/tags/golem-admin/${fresh.delivery_id}`)).message).outcome, 'blocked');
});

await scenario('retry timing honours after_s and resume_at within their caps', async f => {
  const now = () => Date.now();
  const cases = [
    ['later', {class: 'transient', after_s: 3600}, start => [start + 3600000, now() + 3600000]],
    ['capped', {class: 'transient', after_s: 30 * 86400}, start => [start + 86400000, now() + 86400000]],
    ['past', {class: 'quota', resume_at: Math.floor(Date.now() / 1000) - 60}, start => [start + 3600000, now() + 3600000]],
    ['millis', {class: 'quota', resume_at: Date.now() + 3600000}, start => [start + 7 * 86400000, now() + 7 * 86400000]],
  ];
  for (const [i, [seat, retry, bounds]] of cases.entries()) {
    const req = request(seat, seat, {check_run_id: 20 + i}); await f.enqueue(req); await f.bind(req, 1000 + i);
    const start = now();
    await retrying(f, req, retry);
    const [low, high] = bounds(start);
    const at = f.row(req.delivery_id).retry.at;
    assert.ok(at >= low && at <= high, `${seat}: ${at} within ${low}..${high}`);
    if (retry.class === 'quota') assert.equal(f.queue().paused[`${seat}/anthropic`], at);
  }
});

await scenario('a replayed completion with another retry request changes nothing', async f => {
  const req = request(); await f.enqueue(req); await f.bind(req, 1000);
  await retrying(f, req);
  const journal = f.index.content;
  for (const retry of [{class: 'quota', resume_at: Math.floor(Date.now() / 1000) + 3600}, {class: 'transient', after_s: 7200}, 'none']) {
    assert.equal((await retrying(f, req, retry)).state, 'terminal');
    assert.equal(f.index.content, journal);
  }
  assert.equal(f.queue().paused, undefined);
});

await scenario('a retrying check without a scheduled successor is closed as blocked', async f => {
  f.enforceCallBudget = true;
  const req = request(); await f.enqueue(req); await f.bind(req, 1000);
  await retrying(f, req, 'none'); // The runner wrote `retrying` but asked for nothing.
  assert.equal(f.row(req.delivery_id).retry, undefined);
  await ticks(f, () => f.row(req.delivery_id) === undefined, 8);
  assert.match(f.checkState.get(10).output.summary, /^outcome: blocked$/m);
  assert.match(f.checkState.get(10).output.summary, /^reason: runner reported a retry the coordinator did not schedule$/m);
  assert.equal(JSON.parse(f.tags.get(f.refs.get(`refs/tags/golem-admin/${req.delivery_id}`)).message).outcome, 'blocked');
});

await scenario('journal retry fields load when valid and halt the coordinator only when malformed', async f => {
  const req = request(); await f.enqueue(req); await f.bind(req, 1000); await retrying(f, req, {class: 'quota'});
  const other = request('other', 'later', {check_run_id: 11}); await f.enqueue(other);
  const valid = f.queue();
  valid.records.push({...valid.records[1], id: randomUUID(), retry_of: req.delivery_id, retry_attempt: 1, quota_resumed: true});
  const write = q => { f.index = {sha: f.sha(), content: Buffer.from(JSON.stringify(q)).toString('base64')}; };
  write(valid);
  await f.call('tick');
  for (const [name, mutate] of [
    ['retry on an active row', q => { q.records[1].retry = {...q.records[0].retry}; }],
    ['attempt beyond the budget', q => { q.records[2].retry_attempt = 3; }],
    ['provenance using no budget', q => { q.records[2].retry_attempt = 0; delete q.records[2].quota_resumed; }],
    ['resumed without provenance', q => { q.records[1].quota_resumed = true; }],
    ['unknown retry state', q => { q.records[0].retry.state = 'waiting'; }],
    ['too many failures', q => { q.records[0].retry.failures = 49; }],
    ['pause for a malformed seat', q => { q.paused = {'Member/anthropic': Date.now() + 60000}; }],
    ['pause list', q => { q.paused = []; }],
  ]) {
    const broken = structuredClone(valid);
    mutate(broken);
    write(broken);
    const failed = await f.call('tick', {}, 503);
    assert.equal(failed.error, 'queue operation failed', name);
  }
  write(valid);
  await f.call('tick');
});

await scenario('a conflicting successor request is refused without parking later retries', async f => {
  f.enforceCallBudget = true;
  const poisoned = request('member'), healthy = request('other', 'other', {check_run_id: 11});
  for (const [i, req] of [poisoned, healthy].entries()) { await f.enqueue(req); await f.bind(req, 1000 + i); }
  for (const req of [poisoned, healthy]) await retrying(f, req);
  // An immutable request tag already claims the poisoned successor's ID with other content.
  const sha = f.sha();
  f.tags.set(sha, {sha, tag: `golem-request/${retryId(poisoned.delivery_id, 1)}`, message: JSON.stringify({...poisoned, instructions: 'other', queue_generation: randomUUID()}), object: {type: 'blob', sha: gitBlobSha('x')}});
  f.refs.set(`refs/tags/golem-request/${retryId(poisoned.delivery_id, 1)}`, sha);
  elapse(f);
  await ticks(f, () => f.row(retryId(healthy.delivery_id, 1)) !== undefined);
  const {state, reason, check_run_id: successorCheck} = f.row(poisoned.delivery_id).retry;
  assert.deepEqual([state, reason], ['refused', 'conflicting request']);
  await ticks(f, () => f.row(poisoned.delivery_id)?.retry?.closed === true);
  for (const id of [10, successorCheck]) assert.notEqual(f.checkState.get(id).status, 'queued', 'no check promises a run');
});

await scenario('a retry reserves its successor slot; a full journal refuses the retry, never drops work', async f => {
  f.enforceCallBudget = true;
  const req = request(); await f.enqueue(req); await f.bind(req, 1000);
  const waiting = Array.from({length: 30}, (_, i) => request('member', `wait-${i}`, {check_run_id: 100 + i}));
  for (const item of waiting) await f.enqueue(item);
  assert.equal(f.queue().records.length, 31);
  await retrying(f, req);
  assert.equal(f.row(req.delivery_id).retry.state, 'pending');
  await f.enqueue(request('other', 'late', {check_run_id: 200}), 429);
  elapse(f); await f.call('tick');
  assert.equal(f.queue().records.length, 32, 'the reserved slot admits the successor');
  assert.equal(f.row(retryId(req.delivery_id, 1)).state, 'pending');
  // A completion in a full journal has no slot to reserve: it is refused and its check closed.
  const bound = waiting.find(item => item.delivery_id === f.dispatches.at(-1).delivery_id);
  await f.bind(bound, 1001);
  await retrying(f, bound);
  assert.deepEqual(f.row(bound.delivery_id).retry, {state: 'refused', class: 'transient', reason: 'queue full'});
  await ticks(f, () => f.row(bound.delivery_id)?.retry?.closed === true);
  assert.match(f.checkState.get(bound.check_run_id).output.summary, /^outcome: blocked$/m);
  assert.match(f.checkState.get(bound.check_run_id).output.summary, /^reason: transient failure; retry not scheduled \(queue full\)$/m);
  assert.ok(waiting.every(item => item === bound || f.row(item.delivery_id)), 'queued work stays');
  assert.ok(f.row(retryId(req.delivery_id, 1)));
});

if (process.argv.includes('--runner-contract')) {
  const audits = await nativeAudits();
  for (const audit of audits) {
    const outcome = audit.output.summary.split('\n')[0].slice(9);
    await scenario(`actual Rust ${outcome} audit survives terminal reconciliation unchanged`, async f => {
      const req = request(); await f.enqueue(req); await f.bind(req, 7000);
      const check = {...f.checkState.get(10), ...audit};
      f.checkState.set(10, structuredClone(check));
      Object.assign(f.runs.get(7000), {status: 'completed', conclusion: 'success'});
      await f.restart(); await f.call('tick');
      assert.equal(f.row(req.delivery_id).state, 'terminal');
      assert.deepEqual(f.checkState.get(10), check);
      assert.equal(f.checks.length, 0, 'reconciliation must not PATCH a valid runner-produced audit');
      await f.call('tick');
      const sha = f.refs.get(`refs/tags/golem-run/7000`);
      assert.ok(sha, 'actual Rust check produces a durable sanitized run alias');
      const sanitized = JSON.parse(f.tags.get(sha).message);
      assert.equal(sanitized.version,3);
      assert.equal(sanitized.outcome,outcome);
      assert.equal(sanitized.model,outcome === 'stopped' ? null : 'runner-model');
      assert.equal(sanitized.duration_s,42);
      assert.ok(!f.tags.get(sha).message.includes('runner-produced fixture reason'));
      assert.ok(!f.tags.get(sha).message.includes('synthetic-token'));
    });
  }
  const noChange = audits.find(a => a.output.summary.startsWith('outcome: no_change\n'));
  await scenario('actual Rust no_change audit without its required reason is not preserved', async f => {
    const req = request(); await f.enqueue(req); await f.bind(req, 7000);
    const invalid = structuredClone(noChange);
    invalid.output.summary = invalid.output.summary.split('\n').filter(line => !line.startsWith('reason: ')).join('\n');
    f.checkState.set(10, {...f.checkState.get(10), ...invalid});
    Object.assign(f.runs.get(7000), {status: 'completed', conclusion: 'success'});
    await f.call('tick');
    assert.equal(f.row(req.delivery_id).state, 'terminal');
    assert.ok(f.checkState.get(10).output.summary.startsWith('outcome: blocked\n'));
    assert.equal(f.checks.length, 1);
  });
}
await runScenarios();
console.log('Coordinator: real Miniflare SQLite class + mock GitHub journal scenarios passed.');
