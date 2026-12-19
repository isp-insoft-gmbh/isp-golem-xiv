import {appJwt} from './runtime.js';

const ops = '/repos/isp-insoft-gmbh/isp-golem-xiv-ops';
const indexPath = `${ops}/contents/queue.json`;
const capacity = 32;
const credentialWorkflow = '.github/workflows/credential-runner.yml';
const opsName = ops.slice('/repos/'.length);
const issuer = 'https://token.actions.githubusercontent.com';
const bodyLimit = 65536;
const journalLimit = 131072;
// Three PUT attempts and their readbacks per save. Check again after reservation:
// the irreversible intent must leave room for both journal saves and the dispatch fetch.
const saveCallsMax = 6;
const preflightHeadroom = 2 + saveCallsMax;
const intentHeadroom = 2 * saveCallsMax + 1;
// A stopped, dispatched row with no persisted bind may retire only after its workflow
// had time to appear and no matching runner run remains active to bind it.
const fenceGraceMs = 15 * 60000;
const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const states = new Set(['pending', 'reserved', 'dispatching', 'bound', 'dispatch_uncertain', 'stop_requested', 'terminal']);
const positive = value => Number.isSafeInteger(value) && value > 0;
const terminalConclusions = new Set(['success', 'failure', 'cancelled', 'timed_out', 'action_required', 'neutral', 'skipped', 'startup_failure', 'stale']);
const activeStatuses = ['queued', 'in_progress', 'waiting', 'pending', 'requested'];
const terminalRun = run => run?.status === 'completed' && terminalConclusions.has(run.conclusion) && utc(run.updated_at)
  ? {id: run.id, attempt: run.run_attempt, conclusion: run.conclusion, updated_at: run.updated_at} : null;
const sha = /^[0-9a-f]{40}$/;
const login = /^[A-Za-z0-9-]{1,39}$/;
const queueSeat = /^[a-z0-9-]{1,39}\/(?:anthropic|openai-codex)$/;
const queueResource = /^isp-insoft-gmbh\/[a-z0-9_.-]{1,100}\/[A-Za-z0-9_-]{1,64}$/;
const previewLifetime = 60000; // Same freshness window as signed queue callbacks.
const utc = value => typeof value === 'string' && /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d{3})?Z$/.test(value) && Number.isFinite(Date.parse(value)) && new Date(value).toISOString() === value.replace(/Z$/, value.includes('.') ? 'Z' : '.000Z');
const observedModel = value => typeof value === 'string' && !['unobserved', 'default'].includes(value) && /^[A-Za-z0-9][A-Za-z0-9._:/+@-]{0,127}$/.test(value);
const outcomes = {changed: 'success', replied: 'success', no_change: 'success', incomplete: 'neutral', retrying: 'neutral', blocked: 'failure', stopped: 'cancelled'};
// Execution is retried only as a fresh run after a runner-attested failure: a signed `complete`
// of a bound run arrives after its containers were destroyed, and its `retry` field attests
// that nothing was published (`publication_complete` only says publication attempts ended).
// Two separate budgets per original request, so at most four runs: two transient retries, each
// delayed from that callback by the index of the transient retries already used, and one
// resumption after a provider quota reset. A successor inherits the budget its original left.
const retryDelaysMs = [5 * 60000, 20 * 60000];
const retryDelayMaxMs = 24 * 3600000;
const quotaPauseMaxMs = 7 * 86400000; // Weekly provider limits; queued runs of that seat wait as long.
const quotaFallbackMs = 3600000;
const retryStates = new Set(['pending', 'enqueued', 'cancelled', 'refused']);
// Until promoted, closed or retired, a retry keeps its original row and reserves one journal slot.
const retryOpen = row => row.retry !== undefined && (row.retry.state === 'pending' || (['cancelled', 'refused'].includes(row.retry.state) && row.retry.closed !== true));
const retryReserved = records => records.filter(row => row.retry?.state === 'pending').length;
// Rounded up, so a stated "until" minute is never before the pause really ends.
const untilMinute = ms => new Date(Math.ceil(ms / 60000) * 60000).toISOString().slice(0, 16);
const utcText = ms => `${untilMinute(ms).replace('T', ' ')} UTC`;
// A failing promotion backs off one more minute each time; after this many it gives up (about 20 hours).
const promotionFailuresMax = 48;
// Closing a retry: request, two check repairs with their saves, PATCHes and 404 probes, one listing, and maintenance's closing save.
const closeCallsMax = 1 + 2 * (saveCallsMax + 2) + 1 + saveCallsMax;
// Closing a paused-seat refusal: request, the repair's save, PATCH and 404 probe, its closing save, and maintenance's.
const refusalCallsMax = 1 + saveCallsMax + 2 + 2 * saveCallsMax;
const paused = (queue, seat, now = Date.now()) => Number.isSafeInteger(queue.paused?.[seat]) && queue.paused[seat] > now;
const shares = (a, b) => a.seat === b.seat || a.resource === b.resource;
const waiting = row => ['pending', 'reserved'].includes(row.state) && !row.dispatched && row.run_id === null && row.attempt === null;
const blocks = (row, i, other, j) => other !== row && other.state !== 'terminal' && shares(row, other) && (j < i || other.state !== 'pending');
const dispatchEligible = (row, i, records) => ['pending', 'reserved'].includes(row.state) && !row.dispatched && row.run_id === null
  && !records.some((other, j) => blocks(row, i, other, j));
// Deterministic, so a replayed promotion finds the same request tag, check and receipt.
// Each step raises one budget's use, so the pair is unique along a request's chain of successors.
async function retryId(root, attempt, quotaResumed) {
  const name = `retry/${root}/${attempt}${quotaResumed ? '/quota' : ''}`;
  const bytes = new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(name))).slice(0, 16);
  bytes[6] = (bytes[6] & 0x0f) | 0x80; // RFC 9562 version 8: custom, name-derived.
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const hex = [...bytes].map(byte => byte.toString(16).padStart(2, '0')).join('');
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}
// The runner's retry request; malformed input is refused before any journal write.
function retryRequest(retry) {
  if (retry === undefined) return null;
  const keys = retry !== null && typeof retry === 'object' && !Array.isArray(retry) ? Object.keys(retry) : [];
  const optional = (key, value) => keys.every(name => name === 'class' || name === key) && (value === undefined || positive(value));
  if (retry?.class === 'transient' && optional('after_s', retry.after_s)) return {class: 'transient', after_s: retry.after_s ?? null};
  if (retry?.class === 'quota' && optional('resume_at', retry.resume_at)) return {class: 'quota', resume_at: retry.resume_at ?? null};
  throw new Failure(400, 'retry');
}
function validRetry(retry) {
  if (retry === null || typeof retry !== 'object' || !retryStates.has(retry.state) || !['transient', 'quota'].includes(retry.class)
    || (retry.closed !== undefined && retry.closed !== true) || (retry.check_run_id !== undefined && !positive(retry.check_run_id))
    || (retry.failures !== undefined && (!positive(retry.failures) || retry.failures > promotionFailuresMax))) return false;
  if (retry.state === 'refused') return typeof retry.reason === 'string' && retry.reason.length <= 64;
  return positive(retry.at) && validProvenance(retry.retry_attempt, retry.quota_resumed === true || undefined) && typeof retry.quota_resumed === 'boolean';
}
// A successor used at least one budget: transient retries 0 to 2, and the quota resumption once.
const validProvenance = (attempt, quotaResumed) => Number.isSafeInteger(attempt) && attempt >= 0 && attempt <= retryDelaysMs.length
  && (quotaResumed === undefined || quotaResumed === true) && (attempt > 0 || quotaResumed === true);
const encode = value => btoa(String.fromCharCode(...new TextEncoder().encode(JSON.stringify(value))));
const decode = value => JSON.parse(new TextDecoder('utf-8', {fatal: true}).decode(Uint8Array.from(atob(value.replace(/\s/g, '')), c => c.charCodeAt(0))));
class Failure extends Error {
  constructor(status, stage = 'upstream', upstreamStatus = null) { super('coordinator unavailable'); this.status = status; this.stage = stage; this.upstreamStatus = upstreamStatus; }
}
// Git's object id of a blob, so a receipt can be checked without reading it back.
async function blobSha(text) {
  const body = new TextEncoder().encode(text);
  const header = new TextEncoder().encode(`blob ${body.length}\0`);
  const bytes = new Uint8Array(header.length + body.length);
  bytes.set(header); bytes.set(body, header.length);
  return [...new Uint8Array(await crypto.subtle.digest('SHA-1', bytes))].map(byte => byte.toString(16).padStart(2, '0')).join('');
}
// Records are rooted in blobs, never in a commit: GitHub refuses an App without `workflows`
// permission new refs to a commit whose workflows differ from the default branch, which would
// strand every row in flight across a runner pin. A retirement receipt is a blob naming the
// request tag; receipts that point at the request tag itself predate this and stay valid.
const receiptText = row => `${row.tag}\n`;
// Static fields only, so the log shows why maintenance waits without exposing request data.
const deferred = (what, error) => console.warn('coordinator maintenance deferred', JSON.stringify({what, stage: error instanceof Failure ? error.stage : 'unexpected', upstream: error instanceof Failure ? error.upstreamStatus : null}));
async function bounded(response, limit) {
  if (!response.body) return '';
  const reader = response.body.getReader();
  const chunks = [];
  let size = 0;
  try {
    for (let count = 0; count < limit; count++) {
      const {value, done} = await reader.read();
      if (done) {
        const decoder = new TextDecoder('utf-8', {fatal: true});
        if (chunks.length === 1) return decoder.decode(chunks[0]);
        const bytes = new Uint8Array(size);
        let offset = 0;
        for (const chunk of chunks) { bytes.set(chunk, offset); offset += chunk.length; }
        return decoder.decode(bytes);
      }
      size += value.length;
      if (size > limit) throw new Failure(413);
      if (value.length) chunks.push(value);
    }
    throw new Failure(413);
  } finally { await reader.cancel(); }
}

async function verifyCredentialOidc(jwt, request, run, repository) {
  if (typeof jwt !== 'string' || jwt.length > 10000 || !/^[\w-]+\.[\w-]+\.[\w-]+$/.test(jwt)) return false;
  const b64 = value => Uint8Array.from(atob(value.replaceAll('-', '+').replaceAll('_', '/')), byte => byte.charCodeAt(0));
  const [header, payload, signature] = jwt.split('.');
  const decodeJson = value => JSON.parse(new TextDecoder('utf-8', {fatal:true}).decode(b64(value)));
  const {alg, kid} = decodeJson(header);
  if (alg !== 'RS256' || typeof kid !== 'string' || !/^[A-Za-z0-9._-]{1,128}$/.test(kid)) return false;
  const claims = decodeJson(payload);
  const now = Math.floor(Date.now() / 1000);
  const workflow = `${opsName}/${credentialWorkflow}@refs/heads/trunk`;
  const [ownerName, repoName] = opsName.split('/');
  const subject = `repo:${ownerName}@${repository.owner.id}/${repoName}@${repository.id}:environment:credential-execution`;
  if (claims.iss !== issuer || claims.aud !== `isp-golem-credential:${request.delivery_id}:${request.queue_generation}`
    || claims.repository !== opsName || claims.repository_id !== String(repository.id) || claims.repository_owner_id !== String(repository.owner.id)
    || claims.sub !== subject || claims.environment !== 'credential-execution'
    || claims.event_name !== 'workflow_dispatch' || claims.ref !== 'refs/heads/trunk' || claims.workflow_ref !== workflow
    || (claims.job_workflow_ref !== undefined && claims.job_workflow_ref !== workflow)
    || claims.workflow_sha !== request.workflow_sha || claims.sha !== request.workflow_sha
    || claims.run_id !== String(run) || claims.run_attempt !== '1'
    || ![claims.iat, claims.nbf, claims.exp].every(Number.isSafeInteger) || claims.iat > now + 30
    || claims.nbf > now + 30 || claims.exp <= now || claims.exp - claims.iat > 600 || claims.exp <= claims.iat) return false;
  let response;
  try { response = await fetch(`${issuer}/.well-known/jwks`, {redirect:'manual', signal:AbortSignal.timeout(5000)}); }
  catch { throw new Failure(503, 'oidc_jwks_fetch'); }
  if (!response.ok) return false;
  const {keys} = JSON.parse(await bounded(response, 32768));
  if (!Array.isArray(keys) || keys.length > 32) return false;
  const matches = keys.filter(key => key.kid === kid && key.kty === 'RSA' && (key.alg === undefined || key.alg === 'RS256') && (key.use === undefined || key.use === 'sig'));
  if (matches.length !== 1) return false;
  try {
    const key = await crypto.subtle.importKey('jwk', matches[0], {name:'RSASSA-PKCS1-v1_5', hash:'SHA-256'}, false, ['verify']);
    return await crypto.subtle.verify('RSASSA-PKCS1-v1_5', key, b64(signature), new TextEncoder().encode(`${header}.${payload}`));
  } catch { throw new Failure(503, 'oidc_jwks_key'); }
}

// GitHub is authoritative. SQL is a rebuildable projection of the validated journal.
// Serialize external I/O explicitly: DO input gates alone do not serialize fetch awaits.
export class Coordinator {
  constructor(ctx, env) {
    this.ctx = ctx;
    this.env = env;
    this.tail = Promise.resolve();
    this.waiters = 0;
    ctx.storage.sql.exec('CREATE TABLE IF NOT EXISTS queue_projection (id TEXT PRIMARY KEY, record TEXT NOT NULL)');
    ctx.storage.sql.exec('CREATE TABLE IF NOT EXISTS credential_requests (id TEXT PRIMARY KEY, digest TEXT NOT NULL, request TEXT NOT NULL, created_ms INTEGER NOT NULL, retired INTEGER NOT NULL DEFAULT 0)');
  }
  async serial(fn) {
    if (this.waiters >= 16) throw new Failure(503);
    this.waiters++;
    const previous = this.tail;
    let release;
    this.tail = new Promise(resolve => { release = resolve; });
    await previous;
    try { return await fn(); }
    finally { this.requestCache?.clear(); this.waiters--; release(); }
  }
  async api(path, method = 'GET', body, missing = false, jwt = false, expectedStatus = null) {
    if (++this.calls > 45 || Date.now() >= this.deadline) throw new Failure(503, 'upstream');
    const dispatch = path.endsWith("/dispatches");
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), Math.max(1, Math.min(10000, this.deadline - Date.now())));
    try {
      const response = await fetch(`https://api.github.com${path}`, {
        method, redirect: 'manual', signal: controller.signal,
        headers: {Authorization: `Bearer ${jwt ? this.jwt : this.token}`, Accept: 'application/vnd.github+json', 'X-GitHub-Api-Version': dispatch ? '2026-03-10' : '2022-11-28', 'User-Agent': 'isp-golem-xiv', 'Content-Type': 'application/json'},
        body: body === undefined ? undefined : JSON.stringify(body),
      });
      if (response.status === 404 && missing) { await response.body?.cancel(); return null; }
      if (!response.ok || (expectedStatus !== null && response.status !== expectedStatus) || (dispatch && response.status !== 200 && response.status !== 204)) { await response.body?.cancel(); throw new Failure(response.status === 409 || response.status === 422 ? 409 : 503, 'upstream', response.status); }
      if (response.status === 204) return null;
      return JSON.parse(await bounded(response, 524288));
    } finally { clearTimeout(timer); }
  }
  async connect() {
    this.calls = 0;
    this.requestCache = new Map(); // Immutable request tags only, cleared when this operation exits.
    this.deadline = Date.now() + 25000;
    this.jwt = await appJwt(this.env.APP_PRIVATE_KEY);
    // No repository_ids or permissions override: preserve this installation's all-repo permissions.
    this.token = (await this.api('/app/installations/153964219/access_tokens', 'POST', {}, false, true)).token;
    if (typeof this.token !== 'string' || this.token.length > 4096) throw new Failure(503);
  }
  project() {
    if (this.projectedSha === this.sha) return;
    const sql = this.ctx.storage.sql;
    this.ctx.storage.transactionSync(() => {
      const existing = new Map(sql.exec('SELECT id, record FROM queue_projection').toArray().map(row => [row.id, row.record]));
      for (const row of this.queue.records) {
        const record = JSON.stringify(row);
        if (!existing.has(row.id)) sql.exec('INSERT INTO queue_projection VALUES (?, ?)', row.id, record);
        else if (existing.get(row.id) !== record) sql.exec('UPDATE queue_projection SET record = ? WHERE id = ?', record, row.id);
        existing.delete(row.id);
      }
      for (const id of existing.keys()) sql.exec('DELETE FROM queue_projection WHERE id = ?', id);
    });
    this.projectedSha = this.sha;
  }
  async load(operational = true) {
    let file = await this.api(`${indexPath}?ref=golem-state`, 'GET', undefined, true);
    if (!file) {
      const branch = await this.api(`${ops}/git/ref/heads/golem-state`, 'GET', undefined, true);
      if (branch) throw new Failure(503); // An existing journal must never silently reset.
      if (!operational) { this.queue = {version: 2, records: []}; this.sha = null; return; }
      const trunk = await this.api(`${ops}/git/ref/heads/trunk`);
      const commit = await this.api(`${ops}/git/commits/${trunk.object.sha}`);
      const tree = await this.api(`${ops}/git/trees`, 'POST', {base_tree: commit.tree.sha, tree: [{path: 'queue.json', mode: '100644', type: 'blob', content: JSON.stringify({version: 2, records: []})}]});
      const initial = await this.api(`${ops}/git/commits`, 'POST', {message: 'Initialize golem queue', tree: tree.sha, parents: [trunk.object.sha]});
      // Publish branch + journal atomically. Interrupted object creation leaves only unreachable objects.
      await this.api(`${ops}/git/refs`, 'POST', {ref: 'refs/heads/golem-state', sha: initial.sha});
      file = await this.api(`${indexPath}?ref=golem-state`);
    }
    if (file.encoding !== 'base64' || typeof file.content !== 'string' || file.content.length > journalLimit * 2) throw new Failure(503);
    this.queue = decode(file.content);
    this.journalBytes = atob(file.content.replace(/\s/g, ''));
    this.sha = file.sha;
    if (!/^[0-9a-f]{40}$/.test(this.sha)) throw new Failure(503);
    const q = this.queue;
    if (q.version !== 2 || !Array.isArray(q.records) || q.records.length > capacity) throw new Failure(503);
    const ids = new Set();
    for (const r of q.records) {
      if (typeof r?.id !== 'string' || !uuid.test(r.id) || typeof r.generation !== 'string' || !uuid.test(r.generation) || ids.has(r.id) || !states.has(r.state) || typeof r.seat !== 'string' || typeof r.resource !== 'string' || !/^[0-9a-f]{40}$/.test(r.tag) || (r.run_id !== null && !positive(r.run_id)) || (r.attempt !== null && !positive(r.attempt)) || typeof r.dispatched !== 'boolean') throw new Failure(503);
      if ((r.retry !== undefined && (r.state !== 'terminal' || !validRetry(r.retry))) || (r.retry_of === undefined) !== (r.retry_attempt === undefined)
        || (r.retry_of === undefined && r.quota_resumed !== undefined)
        || (r.retry_of !== undefined && (!uuid.test(r.retry_of) || !validProvenance(r.retry_attempt, r.quota_resumed)))) throw new Failure(503);
      ids.add(r.id);
    }
    // Keyed by seat, so seats bound their number; ticks and each new pause prune ended ones, and the
    // journal size limit bounds the rest. Load accepts every well-formed entry, ended or not.
    if (q.paused !== undefined && (q.paused === null || typeof q.paused !== 'object' || Array.isArray(q.paused)
      || !Object.entries(q.paused).every(([seat, until]) => queueSeat.test(seat) && positive(until)))) throw new Failure(503);
    if (operational) this.project();
  }
  async save() {
    const content = encode(this.queue);
    if (content.length > journalLimit) throw new Failure(503);
    const originalSha = this.sha;
    const originalBytes = this.journalBytes;
    const intended = atob(content);
    const body = {branch: 'golem-state', message: 'Update golem queue', content, sha: originalSha};
    const until = Math.min(this.deadline, Date.now() + 5000);
    for (let attempt = 0; attempt < 3 && Date.now() < until; attempt++) {
      try {
        const result = await this.api(indexPath, 'PUT', body);
        if (!/^[0-9a-f]{40}$/.test(result?.content?.sha)) throw new Failure(503);
        this.sha = result.content.sha;
        this.journalBytes = intended;
        this.project();
        return;
      } catch (error) {
        if (error instanceof Failure && error.upstreamStatus !== null && error.upstreamStatus !== 409 && error.upstreamStatus < 500) throw error;
      }
      // Do not load/project: readback must not replace the frozen mutation.
      let file;
      try { file = await this.api(`${indexPath}?ref=golem-state`); }
      catch { throw new Failure(503, 'journal_conflict'); }
      if (file?.encoding !== 'base64' || typeof file.content !== 'string' || file.content.length > journalLimit * 2 || !/^[0-9a-f]{40}$/.test(file.sha)) throw new Failure(503, 'journal_conflict');
      let bytes;
      try { bytes = atob(file.content.replace(/\s/g, '')); JSON.parse(new TextDecoder('utf-8', {fatal: true}).decode(Uint8Array.from(bytes, c => c.charCodeAt(0)))); }
      catch { throw new Failure(503, 'journal_conflict'); }
      if (bytes.length > journalLimit) throw new Failure(503, 'journal_conflict');
      if (bytes === intended) { this.sha = file.sha; this.journalBytes = intended; this.project(); return; }
      if (file.sha !== originalSha || bytes !== originalBytes) throw new Failure(503, 'journal_conflict');
    }
    throw new Failure(503, 'journal_conflict');
  }
  // Maintenance only: an idle tick must not rewrite an unchanged journal every minute.
  async saveChanged() {
    if (atob(encode(this.queue)) !== this.journalBytes) await this.save();
  }
  validate(request) {
    if (!request || ![2, 3].includes(request.version) || !uuid.test(request.delivery_id) || !/^isp-insoft-gmbh\/[A-Za-z0-9_.-]{1,100}$/.test(request.repository) || !/^[A-Za-z0-9_-]{1,64}$/.test(request.golem) || !/^[A-Za-z0-9-]{1,39}$/.test(request.seat_login) || !['anthropic', 'openai-codex'].includes(request.provider) || !/^[0-9a-f]{40}$/.test(request.head_sha) || !positive(request.check_run_id) || (request.issue_number !== null && !positive(request.issue_number)) || (request.comment_id !== null && !positive(request.comment_id))) throw new Failure(400);
  }
  async request(row, operator = false) {
    if (row.credential === true) {
      const [saved] = this.ctx.storage.sql.exec('SELECT request, digest FROM credential_requests WHERE id = ?', row.id).toArray();
      if (!saved || saved.digest !== row.tag || await blobSha(saved.request) !== row.tag) throw new Failure(503);
      const request = JSON.parse(saved.request);
      this.validateCredential(request);
      if (request.delivery_id !== row.id || request.queue_generation !== row.generation || `${request.repository.toLowerCase()}/${request.golem}` !== row.resource || `${request.seat_login.toLowerCase()}/${request.provider}` !== row.seat) throw new Failure(503);
      return operator ? {request, requestDate: new Date(request.created_ms).toISOString()} : request;
    }
    let request = this.requestCache.get(row.tag);
    let requestDate = null;
    if (!request || operator) {
      const tag = await this.api(`${ops}/git/tags/${row.tag}`);
      if (typeof tag.message !== 'string' || tag.message.length > bodyLimit) throw new Failure(503);
      if (operator && (tag.sha !== row.tag || tag.tag !== `golem-request/${row.id}`)) throw new Failure(409, 'mismatch');
      request = JSON.parse(tag.message);
      this.validate(request);
      if (request.version !== 2) throw new Failure(503);
      if (operator && utc(tag.tagger?.date)) requestDate = tag.tagger.date;
    }
    // Cache hits still validate this row, not just the tag's shape.
    if (request.delivery_id !== row.id || request.queue_generation !== row.generation || `${request.repository.toLowerCase()}/${request.golem}` !== row.resource || `${request.seat_login.toLowerCase()}/${request.provider}` !== row.seat) throw new Failure(503);
    this.requestCache.set(row.tag, Object.freeze(request));
    return operator ? {request, requestDate} : request;
  }
  validateCredential(request) {
    this.validate(request);
    const manual = request.trigger === 'manual';
    if (request.version !== 3 || (!manual && request.trigger !== 'schedule') || !positive(request.repository_id)
      || !sha.test(request.workflow_sha) || !uuid.test(request.credential_revision) || !positive(request.created_ms) || request.created_ms > Date.now() + 60000
      || request.instructions !== '' || request.verify !== null || request.issue_number !== null || request.comment_id !== null
      || request.provider !== 'anthropic' || !['claude', 'pi'].includes(request.harness)
      || (manual ? !positive(request.actor_id) || request.actor_login !== request.seat_login : request.actor_id !== null || request.actor_login !== null || request.owner !== request.seat_login)
      || !Array.isArray(request.profiles) || request.profiles.length < 1 || request.profiles.length > 16
      || !request.profiles.every(name => typeof name === 'string' && /^[a-z][a-z0-9]*(?:-[a-z0-9]+)*$/.test(name) && name.length <= 64)) throw new Failure(400);
  }
  async enqueueCredential(request) {
    this.validateCredential(request);
    const existing = this.queue.records.find(row => row.id === request.delivery_id);
    if (existing) {
      if (!existing.credential) throw new Failure(409);
      return existing;
    }
    const [saved] = this.ctx.storage.sql.exec('SELECT request, digest, retired FROM credential_requests WHERE id = ?', request.delivery_id).toArray();
    if (saved?.retired) return {id: request.delivery_id, state:'terminal'};
    if (request.created_ms < Date.now() - 86400000) throw new Failure(409);
    this.ctx.storage.sql.exec('DELETE FROM credential_requests WHERE (retired > 0 AND retired < ?) OR (retired = 0 AND created_ms < ? AND id NOT IN (SELECT id FROM queue_projection))', Date.now() - 172800000, Date.now() - 86400000);
    const [usage] = this.ctx.storage.sql.exec('SELECT COUNT(*) AS used FROM credential_requests').toArray();
    if (this.queue.records.length + retryReserved(this.queue.records) >= capacity || (!saved && usage.used >= 1024)) throw new Failure(429);
    if (saved) {
      // A coordinator restart after writing SQLite but before publishing queue.json may resume only exact bytes.
      const {queue_generation, ...prior} = JSON.parse(saved.request);
      if (JSON.stringify(prior) !== JSON.stringify(request) || !uuid.test(queue_generation) || await blobSha(saved.request) !== saved.digest) throw new Failure(409);
      request = {...prior, queue_generation};
    } else {
      request = {...request, queue_generation: crypto.randomUUID()};
    }
    const text = JSON.stringify(request);
    const tag = await blobSha(text);
    if (!saved) this.ctx.storage.sql.exec('INSERT INTO credential_requests (id, digest, request, created_ms) VALUES (?, ?, ?, ?)', request.delivery_id, tag, text, request.created_ms);
    const row = {id: request.delivery_id, generation:request.queue_generation, seat:`${request.seat_login.toLowerCase()}/${request.provider}`, resource:`${request.repository.toLowerCase()}/${request.golem}`, tag, credential:true, state:'pending', dispatched:false, run_id:null, attempt:null};
    this.queue.records.push(row);
    await this.save();
    return row;
  }
  async ensureReceipt(row) {
    const path = `${ops}/git/ref/tags/golem-terminal/${row.id}`;
    const expected = await blobSha(receiptText(row));
    const prior = await this.api(path, 'GET', undefined, true);
    if (!prior) {
      const blob = await this.api(`${ops}/git/blobs`, 'POST', {content: receiptText(row), encoding: 'utf-8'});
      if (blob?.sha !== expected) throw new Failure(503, 'receipt_blob');
      await this.api(`${ops}/git/refs`, 'POST', {ref: `refs/tags/golem-terminal/${row.id}`, sha: expected});
    } else if (!(prior.object?.type === 'blob' && prior.object.sha === expected) && !(prior.object?.type === 'tag' && prior.object.sha === row.tag)) {
      throw new Failure(409, 'receipt_conflict');
    }
  }
  // A retry successor passes its provenance and original; it uses the slot its original reserved and
  // leaves retirement to maintenance, which keeps a promotion within one operation's call budget.
  async enqueue(request, retry = null, origin = null) {
    this.validate(request);
    if (request.version === 3) return this.enqueueCredential(request);
    const existing = this.queue.records.find(r => r.id === request.delivery_id);
    if (existing) return existing;
    const receipt = await this.api(`${ops}/git/ref/tags/golem-terminal/${request.delivery_id}`, 'GET', undefined, true);
    if (receipt) return {id: request.delivery_id, state: 'terminal'};
    // Retire only durably terminal records, after an immutable deduplication receipt exists.
    const retired = [];
    const terminal = retry ? [] : this.queue.records.filter(r => r.state === 'terminal' && !retryOpen(r));
    const start = Number.isSafeInteger(this.queue.retire_cursor) && this.queue.retire_cursor >= 0 && terminal.length ? this.queue.retire_cursor % terminal.length : 0;
    const candidates = terminal.slice(start).concat(terminal.slice(0, start)).slice(0, 2);
    if (candidates.length) {
      this.queue.retire_cursor = (start + candidates.length) % terminal.length;
      await this.save(); // Failed audit I/O must not pin the next admission to these candidates.
    }
    for (const row of candidates) {
      if (row.credential) continue;
      try { if (await this.adminAudit(row)) retired.push(row); }
      catch (error) { deferred('audit', error); /* Audit publication or validation failure forbids retirement. */ }
    }
    // A row leaves the journal only after its immutable receipt exists. A failed or conflicting
    // receipt defers that retirement; it must never refuse the new request, which no caller retries.
    const receipted = [];
    for (const row of retired) {
      try { await this.ensureReceipt(row); receipted.push(row); }
      catch (error) { deferred('receipt', error); }
    }
    if (receipted.length) {
      this.queue.records = this.queue.records.filter(r => !receipted.includes(r));
      await this.save();
    }
    if (this.queue.records.length + retryReserved(this.queue.records) - (retry ? 1 : 0) >= capacity) throw new Failure(429);
    const refPath = `${ops}/git/ref/tags/golem-request/${request.delivery_id}`;
    let ref = await this.api(refPath, 'GET', undefined, true);
    let tag;
    if (ref) {
      if (ref.object.type !== 'tag') throw new Failure(409);
      tag = await this.api(`${ops}/git/tags/${ref.object.sha}`);
      const saved = JSON.parse(tag.message);
      const {queue_generation, ...original} = saved;
      const {queue_generation: ignored, ...incoming} = request;
      // A tag created before an interrupted admission is recoverable, but never replaceable.
      if (JSON.stringify(original) !== JSON.stringify(incoming) || !uuid.test(queue_generation)) throw new Failure(409);
      request = saved;
    } else {
      request = {...request, queue_generation: crypto.randomUUID()};
      const blob = await this.api(`${ops}/git/blobs`, 'POST', {content: JSON.stringify(request), encoding: 'utf-8'});
      if (!/^[0-9a-f]{40}$/.test(blob?.sha)) throw new Failure(503);
      tag = await this.api(`${ops}/git/tags`, 'POST', {tag: `golem-request/${request.delivery_id}`, message: JSON.stringify(request), object: blob.sha, type: 'blob'});
      await this.api(`${ops}/git/refs`, 'POST', {ref: `refs/tags/golem-request/${request.delivery_id}`, sha: tag.sha});
    }
    const row = {id: request.delivery_id, generation: request.queue_generation, seat: `${request.seat_login.toLowerCase()}/${request.provider}`, resource: `${request.repository.toLowerCase()}/${request.golem}`, tag: tag.sha, state: 'pending', dispatched: false, run_id: null, attempt: null, ...retry};
    // New work for a seat out of provider quota ends blocked at once instead of waiting up to a week.
    // Queued rows and scheduled successors still wait; the row keeps admission deduplicated.
    if (!retry && paused(this.queue, row.seat)) {
      const until = this.queue.paused[row.seat];
      Object.assign(row, {state: 'terminal', outcome: 'blocked', reason: `seat paused until ${utcText(until)}`, paused_until: `${untilMinute(until)}Z`, terminal_at: new Date().toISOString(), paused_refusal: true});
    }
    // One CAS write admits the successor and closes its original's retry, so no cancel can race between.
    const prior = origin?.retry.state;
    if (origin) origin.retry.state = 'enqueued';
    this.requestCache.set(row.tag, Object.freeze(request));
    this.queue.records.push(row);
    try { await this.save(); }
    catch (error) {
      // Leave no half of an unconfirmed admission in memory for a later save in this operation.
      this.queue.records = this.queue.records.filter(other => other !== row);
      if (origin) origin.retry.state = prior;
      throw error;
    }
    if (row.paused_refusal) {
      try { await this.closeRefusal(row, request); } catch (error) { deferred('refusal', error); /* Maintenance completes it. */ }
    }
    return row;
  }
  // `check_repaired` is persisted before the PATCH; only `refusal_closed` proves the check completed.
  async closeRefusal(row, request = null) {
    await this.repairCheck(row, 'blocked', row.reason, request);
    row.refusal_closed = true;
    await this.saveChanged();
  }
  async legacyActive() {
    // Unknown runs include legacy v1 and unbound dispatches. Pagination overflow fails closed.
    for (const status of ['queued', 'in_progress', 'waiting', 'pending', 'requested']) {
      const page = await this.api(`${ops}/actions/workflows/runner.yml/runs?status=${status}&per_page=100`);
      if (!Array.isArray(page.workflow_runs) || page.workflow_runs.length > 100 || !Number.isSafeInteger(page.total_count) || page.total_count < 0 || page.total_count > 100 || page.total_count !== page.workflow_runs.length) return true;
      if (page.workflow_runs.some(run => !this.queue.records.some(r => r.run_id === run.id && r.state !== 'terminal'))) return true;
    }
    return false;
  }
  async activeTitle(title) {
    // Overflow or malformed listings fail closed as possibly active.
    for (const status of ['queued', 'in_progress', 'waiting', 'pending', 'requested']) {
      const page = await this.api(`${ops}/actions/workflows/runner.yml/runs?status=${status}&per_page=100`);
      if (!Array.isArray(page.workflow_runs) || page.workflow_runs.length > 100 || !Number.isSafeInteger(page.total_count) || page.total_count < 0 || page.total_count > 100 || page.total_count !== page.workflow_runs.length) return true;
      if (page.workflow_runs.some(run => typeof run.display_title !== 'string' || run.display_title === title)) return true;
    }
    return false;
  }
  async releaseCredential(body) {
    if (!uuid.test(body.request_id) || !uuid.test(body.generation) || !positive(body.run_id) || body.attempt !== 1) throw new Failure(400);
    const row = this.queue.records.find(row => row.credential && row.id === body.request_id);
    if (!row || row.state !== 'dispatching' || row.generation !== body.generation || row.run_id !== body.run_id || row.attempt !== 1) throw new Failure(409, 'state');
    const request = await this.request(row);
    const opsRepo = await this.api(ops);
    if (!positive(opsRepo?.id) || opsRepo.full_name !== opsName || !positive(opsRepo.owner?.id) || opsRepo.owner.login !== 'isp-insoft-gmbh') throw new Failure(403, 'identity');
    let verified;
    try { verified = await verifyCredentialOidc(body.jwt, request, row.run_id, opsRepo); }
    catch (error) { throw error instanceof Failure ? error : new Failure(503, 'oidc_unavailable'); }
    if (!verified) throw new Failure(403, 'identity');
    const run = await this.run(row, row.run_id);
    if (run?.status !== 'in_progress' || run.run_attempt !== 1) throw new Failure(409, 'state');
    const checked = await this.checkIdentity(request);
    if (checked?.status !== 'queued') throw new Failure(409, 'state');
    // Record exact binding once. No replay if the response or subsequent policy lookup is lost.
    row.state = 'bound';
    await this.save();
    const repository = await this.api(`/repos/${request.repository}`, 'GET', undefined, true);
    let released;
    try { released = await this.credentialPolicy(request, repository, true); }
    catch (error) { throw error instanceof Failure ? error : new Failure(503, 'profile_unavailable'); }
    if (!released) throw new Failure(403, 'policy');
    return released;
  }
  async credentialPolicy(request, repository, release = false) {
    const key = this.env.CREDENTIAL_PROFILE_PUBLIC_KEY;
    if (!key || !this.env.CREDENTIAL_PROFILES || this.env.CREDENTIAL_WORKFLOW_SHA !== request.workflow_sha
      || typeof this.env.CREDENTIAL_SEAT_LOGIN !== 'string' || request.seat_login.toLowerCase() !== this.env.CREDENTIAL_SEAT_LOGIN.toLowerCase()
      || request.created_ms < Date.now() - 86400000
      || repository?.id !== request.repository_id || repository.full_name !== request.repository || repository.archived || repository.disabled) return null;
    if (typeof repository.default_branch !== 'string' || repository.default_branch.length > 255) return null;
    if (request.trigger === 'manual') {
      const permission = await this.api(`/repos/${request.repository}/collaborators/${request.actor_login}/permission`, 'GET', undefined, true);
      if (permission?.permission !== 'admin' || permission.user?.id !== request.actor_id || permission.user?.login?.toLowerCase() !== request.actor_login.toLowerCase()) return null;
    }
    const membership = await this.api(`/orgs/isp-insoft-gmbh/memberships/${request.seat_login}`, 'GET', undefined, true);
    if (membership?.state !== 'active' || membership.user?.login?.toLowerCase() !== request.seat_login.toLowerCase()
      || (request.trigger === 'manual' && membership.user.id !== request.actor_id)) return null;
    const opsHead = await this.api(`${ops}/git/ref/heads/trunk`);
    if (opsHead?.object?.type !== 'commit' || opsHead.object.sha !== request.workflow_sha) return null;
    const branch = repository.default_branch.split('/').map(encodeURIComponent).join('/');
    const tip = await this.api(`/repos/${request.repository}/git/ref/heads/${branch}`, 'GET', undefined, true);
    if (tip?.object?.type !== 'commit' || tip.object.sha !== request.head_sha) return null;
    const store = this.env.CREDENTIAL_PROFILES.get(this.env.CREDENTIAL_PROFILES.idFromName(String(request.repository_id)));
    const reply = await store.fetch('https://profiles.internal/', {method:'POST', body:JSON.stringify({
      action: release ? 'release' : 'authorize', repoId:request.repository_id, key, golem:request.golem,
      head:request.head_sha, names:request.profiles, revision:request.credential_revision,
    })});
    if (reply.status === 409) { await reply.body?.cancel(); return null; }
    if (!reply.ok) throw new Failure(503);
    const result = JSON.parse(await bounded(reply, 131072));
    return release ? {key, profiles:result.profiles} : result.revision === request.credential_revision ? result : null;
  }
  async finishCredentialCheck(row, request, outcome, latest = null) {
    // Never derive check text, an audit or an artifact from the agent container.
    const check = await this.checkIdentity(request);
    const log = row.run_id === null ? `https://github.com/${opsName}/actions` : `https://github.com/${opsName}/actions/runs/${row.run_id}`;
    if (check) await this.api(`/repos/${request.repository}/check-runs/${request.check_run_id}`, 'PATCH', {status:'completed', conclusion:outcomes[outcome], output:{title:outcome, summary:`outcome: ${outcome}\nseat: ${request.seat_login}/${request.provider}\nharness: ${request.harness}\nmodel: unobserved\nbudget: ${request.timeout_seconds}s\nlog: ${log}\nreason: credential run records only workflow status`}});
    else if (await this.api(`/repos/${request.repository}`, 'GET', undefined, true)) throw new Failure(503);
    // As with operator release, a rerun during the check write must keep the seat held.
    if (latest && JSON.stringify(terminalRun(await this.run(row, row.run_id))) !== JSON.stringify(latest)) return;
    row.state = 'terminal';
    row.outcome = outcome;
    await this.save();
  }
  // A seat paused for provider quota keeps its queued runs waiting; nothing is dropped.
  dispatchable(row, i, records) { return dispatchEligible(row, i, records) && !paused(this.queue, row.seat); }
  async advance() {
    if (!this.queue.records.some((row, i, records) => this.dispatchable(row, i, records))) return;
    if (await this.legacyActive()) return;
    let dispatched = 0;
    const count = this.queue.records.length;
    const start = Number.isSafeInteger(this.queue.advance_cursor) && this.queue.advance_cursor >= 0 ? this.queue.advance_cursor % count : 0;
    for (let offset = 0; offset < count && dispatched < 2; offset++) {
      const i = (start + offset) % count;
      const row = this.queue.records[i];
      if (!this.dispatchable(row, i, this.queue.records)) continue;
      if (this.calls + preflightHeadroom > 45) {
        this.queue.advance_cursor = i;
        await this.save();
        break;
      }
      const request = await this.request(row);
      let repository;
      try { repository = await this.api(`/repos/${request.repository}`, 'GET', undefined, true, false, 200); }
      catch { continue; }
      if (row.credential) {
        // Unlike ordinary dispatch, an unknown return ID never authorizes a credential consumer.
        try {
          if (!await this.credentialPolicy(request, repository)) {
            await this.finishCredentialCheck(row, request, 'blocked');
            continue;
          }
        } catch { continue; }
        if (this.calls + preflightHeadroom > 45) break;
      }
      if (repository === null) {
        row.state = 'terminal';
        row.outcome = 'blocked';
        row.reason = 'target unavailable at dispatch preflight';
        row.terminal_at = new Date().toISOString();
        await this.save();
        continue;
      }
      if (!positive(request.repository_id) || repository.id !== request.repository_id) continue;
      row.state = 'reserved';
      this.queue.advance_cursor = i;
      await this.save(); // Both resources + generation + retry cursor are one guarded GitHub write.
      if (this.calls + intentHeadroom > 45) break; // Durable reservation can resume; an intent cannot.
      row.state = 'dispatching';
      row.dispatched = true;
      await this.save(); // A crash after this point must never redispatch.
      try {
        const workflow = row.credential ? 'credential-runner.yml' : 'runner.yml';
        const {profiles, credential_revision, created_ms, workflow_sha, ...wire} = request;
        const result = await this.api(`${ops}/actions/workflows/${workflow}/dispatches`, 'POST', {
          ref: 'trunk', return_run_details: true,
          inputs: {repo: request.repository, golem: request.golem, request: JSON.stringify(row.credential ? wire : request)},
        });
        // Track the workflow even if startup fails before the runner can bind.
        // A legacy 204 still needs the ordinary runner's authenticated callback.
        if (result !== null || row.credential) {
          if (!positive(result?.workflow_run_id) || this.queue.records.some(other => other !== row && other.run_id === result.workflow_run_id)) throw new Failure(503);
          row.run_id = result.workflow_run_id;
          row.attempt = 1;
          await this.save();
        }
      } catch {
        row.state = 'dispatch_uncertain';
        await this.save();
      }
      dispatched++;
      if (positive(request.comment_id) && this.calls < 45) {
        try { await this.api(`/repos/${request.repository}/issues/comments/${request.comment_id}/reactions`, 'POST', {content: 'rocket'}); } catch { /* Feedback cannot revoke an execution reservation. */ }
      }
    }
  }
  async run(row, runId, attempt = null) {
    const attemptPath = attempt === null ? '' : `/attempts/${attempt}`;
    const run = await this.api(`${ops}/actions/runs/${runId}${attemptPath}`, 'GET', undefined, true, false, row.credential ? 200 : null);
    if (!run) return null;
    const request = await this.request(row);
    if (run.id !== runId || run.event !== 'workflow_dispatch' || run.head_branch !== 'trunk'
      || run.path !== (row.credential ? credentialWorkflow : '.github/workflows/runner.yml')
      || run.display_title !== (row.credential ? `credential ${request.delivery_id}` : `${request.repository} ${request.golem}`)
      || (row.credential && run.head_sha !== request.workflow_sha) || !positive(run.run_attempt)
      || (attempt !== null && run.run_attempt !== attempt)) throw new Failure(409, 'mismatch');
    return run;
  }
  async callback(body) {
    const row = this.queue.records.find(r => r.id === body.request_id);
    if (!row || row.credential) throw new Failure(409, 'row');
    if (row.generation !== body.generation) throw new Failure(409, 'generation');
    if (!positive(body.run_id) || !positive(body.attempt)) throw new Failure(409, 'attempt');
    if (body.action === 'bind') {
      if (!['dispatching', 'dispatch_uncertain', 'bound', 'stop_requested'].includes(row.state) || !row.dispatched) throw new Failure(409, 'state');
      if (row.run_id !== null && (row.run_id !== body.run_id || row.attempt !== body.attempt)) throw new Failure(409, 'mismatch');
      if (this.queue.records.some(r => r !== row && r.run_id === body.run_id)) throw new Failure(409, 'mismatch');
      const run = await this.run(row, body.run_id);
      if (!run) throw new Failure(503, 'run_missing');
      if (run.status === 'completed') throw new Failure(409, 'state');
      if (run.run_attempt !== body.attempt || body.attempt !== 1) throw new Failure(409, 'attempt');
      row.run_id = body.run_id;
      row.attempt = body.attempt;
      const stopped = row.state === 'stop_requested';
      row.state = stopped ? 'stop_requested' : 'bound';
      await this.save();
      if (stopped) {
        try { await this.api(`${ops}/actions/runs/${row.run_id}/cancel`, 'POST'); } catch { /* Retain until terminal. */ }
      }
      // The runner learns before any agent work which failures could still be retried.
      return stopped ? {state: 'stop_requested'} : {state: 'granted', retries_left: retryDelaysMs.length - (row.retry_attempt ?? 0), quota_resumable: row.quota_resumed !== true};
    }
    if (!['bound', 'stop_requested', 'terminal'].includes(row.state) || row.run_id !== body.run_id || row.attempt !== body.attempt) throw new Failure(409);
    const retry = retryRequest(body.retry);
    if (row.state === 'stop_requested') await this.stoppedCheck(row);
    // Only the first completion of a bound run may pause a seat or request a fresh run. A replay,
    // a stop, an operator release or an outcome inferred by reconciliation never retries.
    else if (retry && row.state === 'bound') this.grantRetry(row, retry);
    row.state = 'terminal';
    await this.save();
    await this.advance();
    return row.retry?.state === 'pending' ? {state: 'terminal', retry_at: new Date(row.retry.at).toISOString()} : {state: 'terminal'};
  }
  grantRetry(row, retry) {
    const now = Date.now();
    const used = row.retry_attempt ?? 0;
    const resumed = row.quota_resumed === true;
    let at, reason = null;
    if (retry.class === 'quota') {
      // Queued runs of this seat wait for the provider's reset even when this run is not resumed again.
      // A reset already past says nothing about the next one, so it counts as unknown.
      const reset = retry.resume_at === null || retry.resume_at * 1000 <= now ? now + quotaFallbackMs : retry.resume_at * 1000;
      at = Math.min(now + quotaPauseMaxMs, reset);
      for (const seat of Object.keys(this.queue.paused ?? {})) if (!paused(this.queue, seat, now)) delete this.queue.paused[seat];
      this.queue.paused = {...this.queue.paused, [row.seat]: Math.max(this.queue.paused?.[row.seat] ?? 0, at)};
      if (resumed) reason = 'quota already resumed once';
    } else if (used >= retryDelaysMs.length) reason = 'retries exhausted';
    else at = now + Math.min(retryDelayMaxMs, Math.max(retryDelaysMs[used], (retry.after_s ?? 0) * 1000));
    // The successor needs a slot; reserving it at grant keeps every promotion possible.
    if (!reason && this.queue.records.length + retryReserved(this.queue.records) >= capacity) reason = 'queue full';
    row.retry = reason ? {state: 'refused', class: retry.class, reason}
      : {state: 'pending', class: retry.class, at, retry_attempt: retry.class === 'quota' ? used : used + 1, quota_resumed: resumed || retry.class === 'quota'};
  }
  stoppedCheck(row, reason = null, known = null) { return this.repairCheck(row, 'stopped', reason, known); }
  async repairCheck(row, outcome, reason, known = null, checkId = null) {
    const request = known ?? await this.request(row);
    row.check_repaired = true;
    await this.saveChanged(); // Persist non-observation before a repair can become externally visible.
    row.outcome = outcome;
    // A successor check never had a run; like a queued check it links the ops workflow runs.
    const log = checkId ? `https://github.com/${opsName}/actions` : `https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/${row.run_id ?? ''}`;
    try { await this.api(`/repos/${request.repository}/check-runs/${checkId ?? request.check_run_id}`, 'PATCH', {status: 'completed', conclusion: outcomes[outcome], output: {title: outcome, summary: `outcome: ${outcome}\nseat: ${request.seat_login}/${request.provider}\nharness: ${request.harness}\nmodel: unobserved\nbudget: ${request.timeout_seconds}s\nlog: ${log}${reason ? `\nreason: ${reason}` : ''}`}}); }
    catch (error) {
      if (!(error instanceof Failure) || error.upstreamStatus !== 404 || !positive(request.repository_id)) throw error;
      const repository = await this.api(`/repos/${request.repository}`, 'GET', undefined, true, false, 200);
      if (repository !== null) throw error;
    }
  }
  // A cancelled or refused retry completes the original's `retrying` check, and a successor check
  // created before the cancellation, before the original row may retire.
  async closeRetry(row) {
    const cancelled = row.retry.state === 'cancelled';
    const request = await this.request(row);
    await this.repairCheck(row, cancelled ? 'stopped' : 'blocked', cancelled ? 'pending retry stopped before its run'
      : row.retry.class === 'quota' ? `provider quota used up; run not resumed (${row.retry.reason})` : `transient failure; retry not scheduled (${row.retry.reason})`, request);
    let successor = row.retry.check_run_id;
    // A lost creation response leaves a queued check that only the listing finds. A retry refused
    // at grant never had a check; a vanished target has nothing left to close.
    // Best effort: a listing that keeps failing must not keep the retry, and its row, open forever.
    if (!positive(successor) && row.retry.at !== undefined && row.retry.reason !== 'target unavailable') {
      try {
        const found = await this.retryCheck(request, await this.successorId(row));
        if (found && found.status !== 'completed') successor = found.id;
      } catch (error) { deferred('retry_orphan', error); }
    }
    if (positive(successor)) await this.repairCheck(row, 'stopped', 'retry stopped before its run', request, successor);
    row.outcome = cancelled ? 'stopped' : 'blocked';
    row.retry.closed = true;
  }
  successorId(row) { return retryId(row.retry_of ?? row.id, row.retry.retry_attempt, row.retry.quota_resumed); }
  // Listing defaults to the latest check per name; successors share the name and head.
  // Beyond one page an earlier lost creation stays invisible and can leave an orphaned queued check.
  async retryCheck(request, id) {
    const name = `golem/${request.golem}`;
    const listing = await this.api(`/repos/${request.repository}/commits/${request.head_sha}/check-runs?check_name=${encodeURIComponent(name)}&filter=all&app_id=4605060&per_page=100`);
    if (!Array.isArray(listing?.check_runs)) throw new Failure(503, 'retry_check');
    return listing.check_runs.find(check => check.external_id === id && check.name === name && check.head_sha === request.head_sha && check.app?.id === 4605060) ?? null;
  }
  // Persist each step before the next non-idempotent call. A replay finds the check by its external
  // ID, recovers the request tag, and deduplicates the row or its receipt, so one successor exists.
  async promote() {
    const row = this.queue.records.filter(row => row.state === 'terminal' && row.retry?.state === 'pending' && row.retry.at <= Date.now())
      .sort((a, b) => a.retry.at - b.retry.at)[0];
    if (!row || this.calls + 4 + saveCallsMax > 45) return;
    try { await this.promoteRow(row); }
    catch (error) {
      // A conflicting immutable request can never become this successor; close it instead of parking every later retry.
      if (error instanceof Failure && error.status === 409 && error.upstreamStatus === null) {
        Object.assign(row.retry, {state: 'refused', reason: 'conflicting request'});
        await this.save();
        return;
      }
      // Back off so other due retries go first, and give up instead of trying every minute forever.
      const failures = (row.retry.failures ?? 0) + 1;
      if (failures >= promotionFailuresMax) Object.assign(row.retry, {state: 'refused', reason: 'promotion failed', failures});
      else Object.assign(row.retry, {at: Date.now() + failures * 60000, failures});
      // Maintenance persists either. A failure that also leaves no budget or time to save is not
      // counted; promotion starts each step only with headroom, so that needs GitHub to stall.
      throw error;
    }
  }
  async promoteRow(row) {
    const retry = row.retry;
    const request = await this.request(row);
    const root = row.retry_of ?? row.id;
    const id = await this.successorId(row);
    if (retry.check_run_id === undefined) {
      const repository = await this.api(`/repos/${request.repository}`, 'GET', undefined, true, false, 200);
      if (!positive(request.repository_id) || repository?.id !== request.repository_id) {
        Object.assign(row.retry, {state: 'refused', reason: 'target unavailable'});
        await this.save();
        return;
      }
      const name = `golem/${request.golem}`;
      // Retries run on the original commit, even after the default branch moved.
      const check = await this.retryCheck(request, id) ?? await this.api(`/repos/${request.repository}/check-runs`, 'POST', {name, head_sha: request.head_sha, status: 'queued', external_id: id, output: {title: 'Golem queued',
        summary: `outcome: queued\nseat: ${request.seat_login}/${request.provider}\nharness: ${request.harness}\nmodel: ${request.model ?? 'default'}\nbudget: ${request.timeout_seconds}s\nlog: https://github.com/${opsName}/actions${request.fallback ? `\nfallback: ${request.fallback}` : ''}\nretry: ${[retry.retry_attempt ? `transient ${retry.retry_attempt} of ${retryDelaysMs.length}` : '', retry.quota_resumed ? 'resumed after a provider quota reset' : ''].filter(Boolean).join(', ')}\nStop: @isp-golem-xiv stop`}});
      if (!positive(check?.id)) throw new Failure(503, 'retry_check');
      retry.check_run_id = check.id;
      await this.save(); // The request tag names this check; never create another.
    }
    if (this.calls + 5 + 2 * saveCallsMax > 45) return;
    const {queue_generation, ...original} = request;
    // Key order follows the immutable original, so a replay rebuilds identical tag text.
    await this.enqueue({...original, delivery_id: id, check_run_id: retry.check_run_id}, {retry_of: root, retry_attempt: retry.retry_attempt, ...(retry.quota_resumed ? {quota_resumed: true} : {})}, row);
    // An existing successor row or its receipt deduplicated the admission: only close the retry.
    if (retry.state !== 'enqueued') {
      retry.state = 'enqueued';
      await this.save();
    }
  }
  // Every v2 grant follows a persisted bind on a non-terminal row, and a stopped row
  // never grants. A durable stop fence with null run/attempt therefore proves no agent
  // was admitted; terminal rows reject late binds. Unknown or active runs retain it.
  async fenced(row) {
    if (row.state !== 'stop_requested' || !row.dispatched || row.run_id !== null || row.attempt !== null) return false;
    if (!Number.isSafeInteger(row.stop_requested_at) || row.stop_requested_at <= 0) {
      row.stop_requested_at = Date.now();
      return false;
    }
    if (Date.now() - row.stop_requested_at < fenceGraceMs) return false;
    // Request, five listings and the check update must fit before the closing save.
    if (this.calls > 36) return false;
    const request = await this.request(row);
    if (await this.activeTitle(`${request.repository} ${request.golem}`)) return false;
    await this.stoppedCheck(row, 'stopped before runner admission; no agent execution was granted', request);
    row.outcome = 'stopped';
    row.reason = 'stopped before runner admission';
    return true;
  }
  async stop(body) {
    if (typeof body.repository !== 'string' || !positive(body.issue_number)) throw new Failure(400);
    let selected = null;
    for (let i = this.queue.records.length - 1; i >= 0; i--) {
      const row = this.queue.records[i];
      const retrying = row.state === 'terminal' && row.retry?.state === 'pending';
      if ((row.state === 'terminal' && !retrying) || !row.resource.startsWith(`${body.repository.toLowerCase()}/`)) continue;
      const request = await this.request(row);
      if (!['mention', 'dashboard'].includes(request.trigger) || request.issue_number !== body.issue_number) continue;
      if (retrying || row.state === 'pending' || (row.state === 'stop_requested' && !row.dispatched)) {
        selected ??= row;
      } else {
        selected = row;
        break; // Latest active mention wins over any newer pending mentions.
      }
    }
    if (selected?.state === 'terminal') {
      selected.retry.state = 'cancelled'; // Maintenance completes its checks; no successor follows.
      await this.save();
    } else if (selected) {
      if (selected.state !== 'stop_requested' || !Number.isSafeInteger(selected.stop_requested_at)) selected.stop_requested_at = Date.now();
      selected.state = 'stop_requested';
      await this.save();
    }
    await this.reconcile();
    return {state: 'stop_requested', count: selected ? 1 : 0};
  }
  async terminalCheck(row, run) {
    const request = await this.request(row);
    const path = `/repos/${request.repository}/check-runs/${request.check_run_id}`;
    const check = await this.api(path, 'GET', undefined, true);
    if (!check && run.conclusion === 'cancelled' && positive(request.repository_id)) {
      const repository = await this.api(`/repos/${request.repository}`, 'GET', undefined, true, false, 200);
      if (repository !== null) throw new Failure(503);
      row.outcome = 'stopped';
      return;
    }
    if (!check) {
      if (run.conclusion !== 'failure' || !positive(request.repository_id)) throw new Failure(503);
      const repository = await this.api(`/repos/${request.repository}`, 'GET', undefined, true, false, 200);
      if (repository !== null) throw new Failure(503);
      const audit = {version: 2, request_id: row.id, request_tag: row.tag, generation: row.generation, repository: request.repository, repository_id: request.repository_id, check_run_id: request.check_run_id, run_id: row.run_id, attempt: row.attempt, seat: row.seat, outcome: 'blocked', model: 'unobserved', reason: 'target unavailable to installation; execution/publication unconfirmed'};
      const message = JSON.stringify(audit);
      const refPath = `${ops}/git/ref/tags/golem-audit/${row.id}`;
      const prior = await this.api(refPath, 'GET', undefined, true);
      let tag;
      if (prior) {
        if (prior.object?.type !== 'tag') throw new Failure(503);
        tag = await this.api(`${ops}/git/tags/${prior.object.sha}`);
        if (tag.sha !== prior.object.sha || tag.tag !== `golem-audit/${row.id}` || tag.object?.type !== 'tag' || tag.object.sha !== row.tag || tag.message !== message) throw new Failure(503);
      } else {
        tag = await this.api(`${ops}/git/tags`, 'POST', {tag: `golem-audit/${row.id}`, message, object: row.tag, type: 'tag'});
        if (!/^[0-9a-f]{40}$/.test(tag.sha)) throw new Failure(503);
        const published = await this.api(`${ops}/git/refs`, 'POST', {ref: `refs/tags/golem-audit/${row.id}`, sha: tag.sha});
        if (published?.object?.sha !== tag.sha) throw new Failure(503);
      }
      row.auditTag = tag.sha;
      row.outcome = audit.outcome;
      row.reason = audit.reason;
      return;
    }
    // A bound run may have failed before native target validation. Verify the
    // immutable target and check before accepting an audit or writing a repair.
    if (check.id !== request.check_run_id || check.name !== `golem/${request.golem}` || check.app?.id !== 4605060 || check.head_sha !== request.head_sha) throw new Failure(503);
    const repository = await this.api(`/repos/${request.repository}`, 'GET', undefined, true, false, 200);
    if (!positive(request.repository_id) || repository?.id !== request.repository_id) throw new Failure(503);
    const lines = typeof check.output?.summary === 'string' ? check.output.summary.split('\n') : [];
    const outcome = lines.find(line => line.startsWith('outcome: '))?.slice(9);
    // Without a runner `complete`, a `retrying` check promises a run that never follows.
    const valid = check.status === 'completed' && Object.hasOwn(outcomes, outcome) && outcome !== 'retrying' && check.conclusion === outcomes[outcome]
      && lines.includes(`seat: ${request.seat_login}/${request.provider}`) && lines.includes(`harness: ${request.harness}`)
      && lines.some(line => /^model: \S[^\r\n]*$/.test(line)) && lines.includes(`budget: ${request.timeout_seconds}s`)
      && lines.includes(`log: https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/${row.run_id}`)
      && (outcome !== 'no_change' || lines.some(line => /^reason: \S/.test(line)));
    if (valid) return; // Never replace a completed native audit with an inferred outcome.
    if (row.state === 'stop_requested' || run.conclusion === 'cancelled') {
      await this.stoppedCheck(row);
      return;
    }
    row.check_repaired = true;
    await this.save();
    await this.api(path, 'PATCH', {status: 'completed', conclusion: 'failure', output: {title: 'blocked', summary: `outcome: blocked\nseat: ${request.seat_login}/${request.provider}\nharness: ${request.harness}\nmodel: unobserved\nbudget: ${request.timeout_seconds}s\nlog: https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/${row.run_id}\nreason: workflow ended (${run.conclusion}) without a valid completed native audit; execution/publication outcome unconfirmed`}});
  }
  async adminAudit(row, inspect = false, knownRun = null) {
    const request = await this.request(row);
    if (!positive(request.repository_id) || !['mention', 'dashboard', 'event', 'schedule'].includes(request.trigger)) throw new Failure(503);
    const log = row.run_id === null ? null : `https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/${row.run_id}`;
    const identity = {version: 3, request_id: row.id, request_tag: row.tag, generation: row.generation, repository: request.repository, repository_id: request.repository_id, golem: request.golem, trigger: request.trigger, check_run_id: request.check_run_id, run_id: row.run_id, attempt: row.attempt, seat: row.seat};
    if ((row.run_id === null) !== (row.attempt === null)) throw new Failure(503);
    const name = `golem-admin/${row.id}`;
    const prior = await this.api(`${ops}/git/ref/tags/${name}`, 'GET', undefined, true);
    let auditSha;
    if (prior) {
      if (prior.object?.type !== 'tag' || !/^[0-9a-f]{40}$/.test(prior.object.sha)) throw new Failure(503);
      const tag = await this.api(`${ops}/git/tags/${prior.object.sha}`);
      if (tag.sha !== prior.object.sha || tag.tag !== name || tag.object?.type !== 'tag' || tag.object.sha !== row.tag || typeof tag.message !== 'string' || tag.message.length > 4096) throw new Failure(503);
      const audit = JSON.parse(tag.message);
      // Early v3 records copied this placeholder. It is unknown, not an observation;
      // never rewrite an immutable audit merely to normalize the read representation.
      const reportedModel = audit.model === 'default' ? null : audit.model;
      const keys = [...Object.keys(identity), 'outcome', 'model', 'duration_s', 'completed_at', 'log'];
      if (Object.keys(audit).length !== keys.length || !keys.every(key => Object.hasOwn(audit, key)) || !Object.entries(identity).every(([key, value]) => audit[key] === value)
        || (audit.outcome !== null && !Object.hasOwn(outcomes, audit.outcome)) || (reportedModel !== null && (!observedModel(reportedModel) || row.check_repaired))
        || (audit.duration_s !== null && (row.run_id === null || typeof audit.duration_s !== 'number' || !Number.isFinite(audit.duration_s) || audit.duration_s < 0)) || !utc(audit.completed_at) || audit.log !== log) throw new Failure(503);
      if (inspect) return audit.outcome === null ? null : {audit, sha: tag.sha};
      auditSha = tag.sha;
    } else {
      let run = null;
      if (row.run_id !== null) {
        run = knownRun ?? await this.run(row, row.run_id);
        if (!run || run.run_attempt !== row.attempt || run.status !== 'completed' || !['success', 'failure', 'cancelled', 'timed_out', 'action_required', 'neutral', 'skipped', 'startup_failure', 'stale'].includes(run.conclusion)) return false;
      }
      const check = await this.api(`/repos/${request.repository}/check-runs/${request.check_run_id}`, 'GET', undefined, true);
      let outcome = null, model = null, duration = null, completed;
      if (check) {
        if (check.id !== request.check_run_id || check.name !== `golem/${request.golem}` || check.app?.id !== 4605060 || check.head_sha !== request.head_sha || check.status !== 'completed' || !utc(check.completed_at)) return false;
        const repository = await this.api(`/repos/${request.repository}`, 'GET', undefined, true, false, 200);
        if (repository?.id !== request.repository_id) throw new Failure(503);
        const lines = typeof check.output?.summary === 'string' ? check.output.summary.split('\n') : [];
        const single = prefix => { const found = lines.filter(line => line.startsWith(prefix)); return found.length === 1 ? found[0].slice(prefix.length) : null; };
        if (single('seat: ') !== `${request.seat_login}/${request.provider}` || single('harness: ') !== request.harness || single('budget: ') !== `${request.timeout_seconds}s` || single('log: ') !== (log ?? 'https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/')) throw new Failure(503);
        const reported = single('outcome: ');
        // A `retrying` check without a scheduled successor promises a run that never follows.
        if (reported === 'retrying' && row.retry?.state !== 'enqueued') {
          // The repair and maintenance's closing save need room; otherwise a later pass repairs it.
          if (!inspect && row.state === 'terminal' && this.calls + 2 + 2 * saveCallsMax <= 45) await this.repairCheck(row, 'blocked', 'runner reported a retry the coordinator did not schedule', request);
          return inspect ? null : false;
        }
        if (Object.hasOwn(outcomes, reported) && check.conclusion === outcomes[reported] && (reported !== 'no_change' || lines.some(line => /^reason: \S/.test(line)))) outcome = reported;
        const observed = single('model: ');
        // Legacy stopped/repair checks can echo a preference without an observation.
        const repaired = row.check_repaired || lines.some(line => /^reason: workflow ended \(.+\) without a valid completed native audit; execution\/publication outcome unconfirmed$/.test(line));
        if (row.run_id !== null && !repaired && outcome !== null && outcome !== 'stopped' && observedModel(observed)) model = observed;
        completed = check.completed_at;
        if (utc(run?.run_started_at) && Date.parse(completed) >= Date.parse(run.run_started_at)) duration = (Date.parse(completed) - Date.parse(run.run_started_at)) / 1000;
      } else {
        const repository = await this.api(`/repos/${request.repository}`, 'GET', undefined, true, false, 200);
        if (repository !== null) return false;
        if (run && !(row.auditTag && row.outcome === 'blocked') && !(row.outcome === 'stopped' && (run.conclusion === 'cancelled' || (Number.isSafeInteger(row.stop_requested_at) && row.stop_requested_at > 0)))) return false;
        outcome = Object.hasOwn(outcomes, row.outcome) ? row.outcome : null;
        completed = run?.updated_at ?? row.terminal_at;
        if (!completed && Number.isSafeInteger(row.stop_requested_at) && row.stop_requested_at > 0) completed = new Date(row.stop_requested_at).toISOString();
        if (!utc(completed)) return false;
      }
      const audit = {...identity, outcome, model, duration_s: duration, completed_at: completed, log};
      if (inspect) return check && outcome !== null && typeof check.output?.summary === 'string' && check.output.summary.split('\n').filter(line => /^model: \S[^\r\n]*$/.test(line)).length === 1 ? {audit, sha: null, check} : null;
      auditSha = await this.publishAdminAudit(row, audit);
    }
    await this.aliasAdminAudit(row, auditSha);
    return prior ? 'validated' : 'published';
  }
  async publishAdminAudit(row, audit) {
    const name = `golem-admin/${row.id}`;
    const tag = await this.api(`${ops}/git/tags`, 'POST', {tag: name, message: JSON.stringify(audit), object: row.tag, type: 'tag'});
    if (!sha.test(tag?.sha ?? '')) throw new Failure(503);
    const published = await this.api(`${ops}/git/refs`, 'POST', {ref: `refs/tags/${name}`, sha: tag.sha});
    if (published?.object?.sha !== tag.sha) throw new Failure(503);
    return tag.sha;
  }
  async aliasAdminAudit(row, auditSha) {
    if (row.run_id !== null) {
      const alias = `golem-run/${row.run_id}`;
      const ref = await this.api(`${ops}/git/ref/tags/${alias}`, 'GET', undefined, true);
      if (ref) { if (ref.object?.type !== 'tag' || ref.object.sha !== auditSha) throw new Failure(503); }
      else {
        const published = await this.api(`${ops}/git/refs`, 'POST', {ref: `refs/tags/${alias}`, sha: auditSha});
        if (published?.object?.sha !== auditSha) throw new Failure(503);
      }
    }
  }
  async reconcile() {
    const rows = this.queue.records;
    if (!rows.length) return;
    const start = Number.isSafeInteger(this.queue.cursor) ? this.queue.cursor % rows.length : 0;
    let checked = 0;
    let retired = null;
    // An audit uses at most ten ordinary calls with immutable request reads reused.
    // Leave the closing save + five legacy listings + reserve retries + dispatch and its receipt.
    // A resource-blocked successor needs reconciliation, not dispatch headroom yet.
    const dispatchWaiting = rows.some((row, i, records) => this.dispatchable(row, i, records));
    const maintenanceLimit = dispatchWaiting ? 14 : 30;
    for (let offset = 0; offset < rows.length && checked < 4; offset++) {
      if (this.calls > maintenanceLimit) break;
      const position = (start + offset) % rows.length;
      const row = rows[position];
      this.queue.cursor = (position + 1) % rows.length;
      if (!row.run_id && !['stop_requested', 'terminal'].includes(row.state) && !(row.credential && row.dispatched)) continue;
      checked++;
      // Commit scan progress before fallible I/O, so one irreparable check cannot starve others.
      await this.saveChanged();
      try {
        if (row.credential) {
          const request = await this.request(row);
          if (row.state === 'terminal') {
            this.ctx.storage.sql.exec('UPDATE credential_requests SET retired = ? WHERE id = ?', Date.now(), row.id);
            this.queue.records = this.queue.records.filter(candidate => candidate !== row);
            await this.save();
          } else if (row.dispatched && row.run_id === null) {
            // No dispatch ID means no credentials could have been issued even if Actions accepted it.
            await this.finishCredentialCheck(row, request, 'blocked');
          } else if (row.dispatched && row.attempt === 1) {
            const latest = terminalRun(await this.run(row, row.run_id));
            if (!latest) continue;
            const first = terminalRun(await this.run(row, row.run_id, 1));
            if (!first || (latest.attempt === 1 && JSON.stringify(first) !== JSON.stringify(latest))) continue;
            const outcome = first.conclusion === 'success' && row.state === 'bound' ? 'no_change' : 'blocked';
            await this.finishCredentialCheck(row, request, outcome, latest);
          } else if (row.state === 'stop_requested' && !row.dispatched) {
            await this.finishCredentialCheck(row, request, 'stopped');
          }
          continue;
        }
        if (row.state === 'terminal') {
          // An open retry keeps its row unaudited: the original check can still change outcome.
          // Paused-seat refusals complete their queued check here if admission could not.
          if (row.paused_refusal && !row.refusal_closed) {
            if (this.calls + refusalCallsMax <= 45) await this.closeRefusal(row);
            continue;
          }
          if (retryOpen(row)) {
            if (row.retry.state !== 'pending' && this.calls + closeCallsMax <= 45) await this.closeRetry(row);
            continue;
          }
          if (await this.adminAudit(row) === 'validated' && !retired && !dispatchWaiting && this.calls + 3 + saveCallsMax <= 45) {
            await this.ensureReceipt(row);
            retired = row;
          }
          continue;
        }
        if (!row.dispatched) {
          if (row.operator_action?.operation === 'cancel') {
            const request = await this.request(row);
            const check = await this.checkIdentity(request);
            if (check?.status !== 'queued' && !(row.check_repaired && check?.status === 'completed' && check.conclusion === 'cancelled' && check.output?.summary?.startsWith('outcome: stopped\n'))) continue;
          }
          await this.stoppedCheck(row);
          row.state = 'terminal';
        } else if (row.run_id === null) {
          if (await this.fenced(row)) row.state = 'terminal';
        } else {
          const run = await this.run(row, row.run_id);
          if (!run || run.run_attempt !== row.attempt || run.status !== 'completed' || !['success', 'failure', 'cancelled', 'timed_out', 'action_required', 'neutral', 'skipped', 'startup_failure', 'stale'].includes(run.conclusion)) {
            if (row.state === 'stop_requested' && run && run.run_attempt === row.attempt) {
              try { await this.api(`${ops}/actions/runs/${row.run_id}/cancel`, 'POST'); } catch { /* Retry reconciliation, never release on cancel acknowledgment. */ }
            }
            continue;
          }
          await this.terminalCheck(row, run);
          row.state = 'terminal';
        }
      } catch { /* Unknown execution or failed check repair retains ownership; scan other resources. */ }
    }
    // Keep scan positions stable and commit removal only after the immutable receipt exists.
    if (retired) this.queue.records = this.queue.records.filter(candidate => candidate !== retired);
    await this.saveChanged();
  }
  nextRequests(records, verified) {
    return records.filter((row, index) => waiting(row) && verified.has(row.id) && this.dispatchable(row, index, records)).map(row => row.id);
  }
  publicQueueRow(row) {
    if (!queueSeat.test(row.seat) || !queueResource.test(row.resource)) throw new Failure(503);
    return {id: row.id, resource: row.resource, seat: row.seat, state: row.state, run_id: row.run_id, attempt: row.attempt, dispatched: row.dispatched,
      ...(row.retry_of ? {retry_of: row.retry_of, retry_attempt: row.retry_attempt, quota_resumed: row.quota_resumed === true} : {}),
      ...(retryOpen(row) ? {retry: {state: row.retry.state, at: positive(row.retry.at) ? new Date(row.retry.at).toISOString() : null}} : {})};
  }
  async queueView() {
    const verified = new Set();
    const records = this.queue.records;
    const snapshot_at = new Date().toISOString();
    const rows = [];
    for (const [index, row] of records.entries()) {
      const result = this.publicQueueRow(row);
      const blockers = waiting(row) ? records.flatMap((other, j) => blocks(row, index, other, j) ? [{...this.publicQueueRow(other), on: row.seat === other.seat && row.resource === other.resource ? 'seat and repository/golem' : row.seat === other.seat ? 'seat' : 'repository/golem'}] : []) : [];
      let metadata;
      try { metadata = await this.request(row, true); } catch { /* List journal evidence even if request metadata is unavailable. */ }
      const request = metadata?.request;
      if (positive(request?.repository_id)) verified.add(row.id);
      rows.push({...result, blockers, waiting_since: waiting(row) ? metadata?.requestDate ?? null : null, request_verified: Boolean(request), check_id: request?.check_run_id ?? null,
        trigger: ['mention', 'event', 'schedule', 'dashboard'].includes(request?.trigger) ? request.trigger : null,
        harness: ['claude', 'codex', 'pi'].includes(request?.harness) ? request.harness : null});
    }
    const pauses = Object.entries(this.queue.paused ?? {}).filter(([seat]) => paused(this.queue, seat)).map(([seat, until]) => ({seat, until: new Date(until).toISOString()}));
    return {snapshot_at, rows, next: this.nextRequests(records, verified), paused: pauses};
  }
  async checkIdentity(request) {
    const repo = await this.api(`/repos/${request.repository}`, 'GET', undefined, true, false, 200);
    if (!positive(request.repository_id) || repo?.id !== request.repository_id) return null;
    const check = await this.api(`/repos/${request.repository}/check-runs/${request.check_run_id}`, 'GET', undefined, true);
    return check?.id === request.check_run_id && check.name === `golem/${request.golem}` && check.app?.id === 4605060 && check.head_sha === request.head_sha ? check : null;
  }
  async queueProof(row, operation) {
    if (row.credential && operation === 'release') return {reason:'identity'};
    if (row.state === 'terminal' && operation === 'cancel' && row.retry?.state === 'pending') {
      // The original check already completed as `retrying`; only the request identity is rechecked.
      try { await this.request(row, true); } catch { return {reason: 'identity'}; }
      return {reason: null, retry: {at: row.retry.at, retry_attempt: row.retry.retry_attempt, quota_resumed: row.retry.quota_resumed}};
    }
    if (row.state === 'terminal') return {reason: 'terminal'};
    if (operation === 'cancel' && (row.state !== 'pending' || !waiting(row))) return {reason: 'not_pending'};
    if (operation === 'release' && (row.run_id === null || !row.dispatched || !['bound', 'stop_requested'].includes(row.state))) return {reason: waiting(row) ? 'not_running' : 'unbound'};
    if (operation === 'release' && (row.attempt !== 1 || this.queue.records.some(other => other !== row && other.run_id === row.run_id))) return {reason: 'identity'};
    let request;
    try { ({request} = await this.request(row, true)); } catch { return {reason: 'identity'}; }
    if (operation === 'cancel') {
      const check = await this.checkIdentity(request);
      return check && check.status === 'queued' ? {check, reason: null} : {reason: 'check'};
    }
    let run;
    try { run = await this.run(row, row.run_id); } catch { return {reason: 'identity'}; }
    if (!run) return {reason: 'missing_run'};
    if (run.run_attempt !== row.attempt) return {reason: 'identity'};
    if (run.status !== 'completed') return {reason: 'not_terminal', run: activeStatuses.includes(run.status) ? {id: run.id, attempt: run.run_attempt, status: run.status} : null};
    const summary = terminalRun(run);
    if (!summary) return {reason: 'not_terminal'};
    let evidence;
    try { evidence = await this.adminAudit(row, true, run); } catch { return {reason: 'audit', run: summary}; }
    if (!evidence) return {reason: 'audit', run: summary};
    const alias = await this.api(`${ops}/git/ref/tags/golem-run/${row.run_id}`, 'GET', undefined, true);
    if (alias && (!evidence.sha || alias.object?.type !== 'tag' || alias.object.sha !== evidence.sha)) return {reason: 'audit', run: summary};
    return {reason: null, run: summary, evidence, alias: alias?.object.sha ?? null};
  }
  async operator(body) {
    const actor = body.actor;
    if (!positive(actor?.id) || typeof actor.login !== 'string' || !login.test(actor.login)) throw new Failure(400);
    const view = body.action === 'queue_view';
    const confirm = body.action === 'queue_confirm';
    const input = body.input;
    if (!view && (!input || typeof input.request_id !== 'string' || !uuid.test(input.request_id) || !['release', 'cancel'].includes(input.operation)
        || Object.keys(input).length !== (confirm ? 4 : 2) || (confirm && (!positive(input.expires) || typeof input.token !== 'string' || !/^[0-9a-f]{64}$/.test(input.token))))) throw new Failure(400);
    await this.connect();
    await this.load(false);
    if (view) return this.queueView();
    const row = this.queue.records.find(row => row.id === input.request_id);
    if (!row) throw new Failure(confirm ? 409 : 404, 'row');
    const request = this.publicQueueRow(row);
    const proof = await this.queueProof(row, input.operation);
    if (proof.reason !== null) {
      if (confirm) throw new Failure(409, 'preview_changed');
      return {eligible: false, request, reason: proof.reason, run: proof.run ?? null};
    }
    const expires = confirm ? input.expires : Date.now() + previewLifetime;
    const deduced = this.queue.records.filter(other => other !== row);
    // Highlight newly unblocked resources, not dispatch promises. These rows have not had metadata preflight.
    const unblocked = deduced.filter((other, i) => waiting(other) && dispatchEligible(other, i, deduced)
      && !dispatchEligible(other, this.queue.records.indexOf(other), this.queue.records)).map(other => this.publicQueueRow(other));
    const binding = new TextEncoder().encode(JSON.stringify(['queue-operator-v1', actor.id, actor.login, input.operation, row.id, row.generation, row.tag, this.sha, expires, proof]));
    const key = await crypto.subtle.importKey('raw', new TextEncoder().encode(this.env.APP_PRIVATE_KEY.trim()), {name: 'HMAC', hash: 'SHA-256'}, false, ['sign', 'verify']);
    if (!confirm) {
      const token = [...new Uint8Array(await crypto.subtle.sign('HMAC', key, binding))].map(byte => byte.toString(16).padStart(2, '0')).join('');
      return {eligible: true, request, run: proof.run ?? null, outcome: proof.evidence?.audit.outcome ?? null, unblocked, expires, token};
    }
    if (Date.now() >= expires || expires > Date.now() + previewLifetime || !await crypto.subtle.verify('HMAC', key, Uint8Array.from(input.token.match(/../g), hex => Number.parseInt(hex, 16)), binding)) throw new Failure(409, 'preview_changed');
    // The outer Worker checks before handing off to the serial queue; recheck
    // here before writes in case confirmation waited behind another operation.
    const membership = await this.api(`/orgs/isp-insoft-gmbh/memberships/${actor.login}`, 'GET', undefined, true);
    if (membership?.state !== 'active' || membership.role !== 'admin' || membership.user?.id !== actor.id
        || typeof membership.user.login !== 'string' || membership.user.login.toLowerCase() !== actor.login.toLowerCase()) throw new Failure(403, 'owner');
    const current = await this.api(`${indexPath}?ref=golem-state`);
    if (Date.now() >= expires || current?.sha !== this.sha || current.encoding !== 'base64' || typeof current.content !== 'string' || current.content.length > journalLimit * 2 || atob(current.content.replace(/\s/g, '')) !== this.journalBytes) throw new Failure(409, 'preview_changed');
    const audit = {operation: input.operation, actor_id: actor.id, actor_login: actor.login, at: new Date().toISOString(), preview_sha: this.sha};
    if (input.operation === 'cancel' && row.state === 'terminal') {
      row.retry.state = 'cancelled';
    } else if (input.operation === 'cancel') {
      row.state = 'stop_requested';
      row.stop_requested_at = Date.now();
    } else {
      const auditSha = proof.evidence.sha ?? await this.publishAdminAudit(row, proof.evidence.audit);
      await this.aliasAdminAudit(row, auditSha);
      // A rerun can start during immutable audit I/O. Never release if this last
      // observation changed; a published audit is evidence, not a release receipt.
      if (JSON.stringify(terminalRun(await this.run(row, row.run_id))) !== JSON.stringify(proof.run)) throw new Failure(409, 'preview_changed');
      audit.evidence_sha = auditSha;
      audit.run = proof.run;
      row.state = 'terminal';
    }
    row.operator_action = audit;
    await this.save(); // Actor and transition share the same authoritative CAS commit.
    return {request: this.publicQueueRow(row), audit, journal_sha: this.sha};
  }
  arm() { return this.ctx.storage.setAlarm(Date.now() + 60000); }
  async operate(body) {
    if (['queue_view', 'queue_preview', 'queue_confirm'].includes(body?.action)) return this.operator(body);
    if (!body || !['enqueue', 'bind', 'complete', 'stop', 'tick', 'credential_release'].includes(body.action)) throw new Failure(400);
    const tick = body.action === 'tick';
    if (!tick) await this.arm(); // Durable recovery precedes admission and callbacks.
    try { await this.connect(); await this.load(); }
    catch (error) { if (tick) await this.arm(); throw error; }
    if (tick) {
      // Cron keeps checking GitHub. Do not perpetuate another wakeup for a known empty journal.
      if (this.queue.records.length) {
        await this.arm();
        for (const seat of Object.keys(this.queue.paused ?? {})) if (!paused(this.queue, seat)) delete this.queue.paused[seat];
        // A due retry goes first so maintenance cannot starve it; reconciliation adapts to the remaining budget.
        try { await this.promote(); } catch (error) { deferred('retry', error); }
        await this.reconcile();
        await this.advance();
      }
      return {state: 'ok'};
    }
    if (body.action === 'credential_release') return this.releaseCredential(body);
    if (body.action === 'enqueue') {
      const row = await this.enqueue(body.request);
      await this.advance();
      if (row.paused_refusal) return {state: 'refused', request_id: row.id, paused_until: row.paused_until};
      return {state: ['pending', 'reserved'].includes(row.state) ? 'pending' : 'dispatched', request_id: row.id};
    }
    if (body.action === 'bind' || body.action === 'complete') return this.callback(body);
    if (body.action === 'stop') return this.stop(body);
    throw new Failure(400);
  }
  // Read only the persisted projection: no GitHub traffic, alarms, or queue transitions.
  // A missing projection (e.g. after rebuilding) loses recording, never grants access.
  sessionBound(body) {
    if (typeof body.request_id !== 'string' || !uuid.test(body.request_id) || !positive(body.run_id) || body.attempt !== 1) return false;
    const [cached] = this.ctx.storage.sql.exec('SELECT record FROM queue_projection WHERE id = ?', body.request_id).toArray();
    const row = cached ? JSON.parse(cached.record) : null;
    return row?.state === 'bound' && !row.credential && row.dispatched && row.generation === body.generation
      && row.run_id === body.run_id && row.attempt === body.attempt;
  }
  async fetch(request) {
    if (request.method !== 'POST') return Response.json({error: 'method'}, {status: 405});
    try {
      const body = JSON.parse(await bounded(request, bodyLimit));
      if (body?.action === 'session_bound') return new Response(null, {status: this.sessionBound(body) ? 204 : 409});
      if (body?.action === 'credential_release') {
        if (typeof body.request_id !== 'string' || !uuid.test(body.request_id) || !positive(body.run_id) || body.attempt !== 1) throw new Failure(400);
        // Reject anonymous noise without a GitHub read; a hit still requires signed identity and the authoritative journal.
        const [cached] = this.ctx.storage.sql.exec('SELECT record FROM queue_projection WHERE id = ?', body.request_id).toArray();
        const row = cached ? JSON.parse(cached.record) : null;
        if (!row?.credential || row.state !== 'dispatching' || row.generation !== body.generation || row.run_id !== body.run_id) throw new Failure(409, 'state');
      }
      return Response.json(await this.serial(() => this.operate(body)));
    } catch (error) {
      // Static fields only: never request bodies, tokens or GitHub responses.
      console.error('coordinator operation failed', JSON.stringify({status: error instanceof Failure ? error.status : 503, stage: error instanceof Failure ? error.stage : 'unexpected', upstream: error instanceof Failure ? error.upstreamStatus : null}));
      return Response.json({error: 'queue operation failed', safeFailure: error instanceof Failure ? error.stage : 'upstream'}, {status: error instanceof Failure ? error.status : 503});
    }
  }
  async alarm() {
    try { await this.serial(() => this.operate({action: 'tick'})); }
    catch (error) { await this.arm(); throw error; } // Includes failure to enter the serial queue.
  }
}
