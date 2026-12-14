// Native Workers WebCrypto: no wasm clock, RSA bigint implementation, or Node API.
const encoder = new TextEncoder();
// Timer handles are deliberately opaque: Workers can return numbers or objects.
export function makeDeadline(milliseconds) {
  let handle;
  const promise = new Promise(resolve => { handle = setTimeout(resolve, milliseconds); });
  return {promise, handle};
}
export function deadlinePromise(deadline) { return deadline.promise; }
export function cancelDeadline(deadline) { clearTimeout(deadline.handle); }
const b64url = bytes => btoa(String.fromCharCode(...bytes)).replaceAll('+', '-').replaceAll('/', '_').replaceAll('=', '');
function der(tag, bytes) {
  const size = bytes.length;
  const length = size < 128 ? [size] : size < 256 ? [0x81, size] : [0x82, size >> 8, size & 255];
  return new Uint8Array([tag, ...length, ...bytes]);
}
export function randomState() { return crypto.randomUUID(); }

export async function appJwt(pem) {
  if (pem.length > 16384) throw new Error('key limit');
  const pkcs1 = pem.includes('-----BEGIN RSA PRIVATE KEY-----');
  const encoded = pem.replace(/-----[^-]+-----/g, '').replace(/\s/g, '');
  let bytes = Uint8Array.from(atob(encoded), char => char.charCodeAt(0));
  if (pkcs1) {
    const rsaIdentifier = [0x30, 0x0d, 0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01, 0x05, 0x00];
    bytes = der(0x30, [0x02, 0x01, 0x00, ...rsaIdentifier, ...der(0x04, bytes)]);
  }
  const key = await crypto.subtle.importKey('pkcs8', bytes, {name: 'RSASSA-PKCS1-v1_5', hash: 'SHA-256'}, false, ['sign']);
  const now = Math.floor(Date.now() / 1000);
  const header = b64url(encoder.encode(JSON.stringify({alg: 'RS256', typ: 'JWT'})));
  const claims = b64url(encoder.encode(JSON.stringify({iat: now - 60, exp: now + 540, iss: '4605060'})));
  const message = `${header}.${claims}`;
  const signature = await crypto.subtle.sign('RSASSA-PKCS1-v1_5', key, encoder.encode(message));
  return `${message}.${b64url(new Uint8Array(signature))}`;
}

// Git smart HTTP is used only for compare-and-delete: REST DELETE ref has no expected-old-OID field.
export async function deleteLeasedBranch(repository, branch, expected, token) {
  if (!/^isp-insoft-gmbh\/[A-Za-z0-9_.-]{1,100}$/.test(repository) || ['.', '..'].includes(repository.split('/')[1])
    || !/^[A-Za-z0-9/_.-]{1,200}$/.test(branch) || branch.includes('..')
    || branch.split('/').some(s => !s || s.startsWith('.') || s.endsWith('.') || s.endsWith('.lock'))
    || !/^[a-f0-9]{40}$/.test(expected) || /^0+$/.test(expected)) throw new Error('invalid branch lease');
  const ref = `refs/heads/${branch}`;
  const pkt = text => (text.length + 4).toString(16).padStart(4,'0') + text; // Commands are ASCII.
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 5000);
  async function request(path, type, body, limit) {
    const response = await fetch(`https://github.com/${repository}.git/${path}`, {method:body ? 'POST' : 'GET', redirect:'manual', signal:controller.signal,
      headers:{Authorization:`Basic ${btoa(`x-access-token:${token}`)}`, Accept:`application/x-git-receive-pack-${type}`, 'User-Agent':'isp-golem-xiv', ...(body ? {'Content-Type':'application/x-git-receive-pack-request'} : {})}, body});
    if (response.status !== 200 || response.headers.get('content-type') !== `application/x-git-receive-pack-${type}` || !response.body) {
      await response.body?.cancel(); throw new Error('git service unavailable');
    }
    const reader = response.body.getReader();
    const chunks = []; let size = 0;
    try {
      for (let count = 0; count < 4096; count++) {
        const {value,done} = await reader.read();
        if (done) {
          const bytes = new Uint8Array(size); let offset = 0;
          for (const chunk of chunks) { bytes.set(chunk,offset); offset += chunk.length; }
          return bytes;
        }
        size += value.length;
        if (size > limit) break;
        chunks.push(value);
      }
      throw new Error('git response limit');
    } finally { await reader.cancel(); }
  }
  try {
    const advertised = await request('info/refs?service=git-receive-pack','advertisement',undefined,524288);
    const decode = new TextDecoder(); const lines = [];
    for (let at=0; at<advertised.length;) {
      const header = decode.decode(advertised.subarray(at,at+4));
      if (!/^[0-9a-f]{4}$/.test(header)) throw new Error('invalid git packet');
      const length = parseInt(header,16); at+=4;
      if (length === 0) { lines.push(null); continue; }
      if (length < 4 || at+length-4 > advertised.length) throw new Error('invalid git packet');
      lines.push(decode.decode(advertised.subarray(at,at+length-4)).replace(/\n$/,'')); at+=length-4;
    }
    if (lines[0] !== '# service=git-receive-pack' || lines[1] !== null || lines.at(-1) !== null || typeof lines[2] !== 'string') throw new Error('invalid git advertisement');
    const [first,features] = lines[2].split('\0');
    if (!features?.split(' ').includes('delete-refs') || !features.split(' ').includes('report-status')) throw new Error('git lease unavailable');
    lines[2] = first;
    if (!lines.slice(2,-1).includes(`${expected} ${ref}`)) return false;
    const result = await request('git-receive-pack','result',pkt(`${expected} ${'0'.repeat(40)} ${ref}\0report-status\n`)+'0000',8192);
    if (decode.decode(result) !== pkt('unpack ok\n')+pkt(`ok ${ref}\n`)+'0000') throw new Error('git lease rejected');
    return true;
  } finally { clearTimeout(timer); }
}

// Fixed activity labels plus an optional excerpt of an already-published typed reply.
const sessionEvents = new Set([
  'started', 'assistant', 'turn_started', 'turn_finished', 'harness_error', 'turn_limit',
  'budget_limit', 'result_reported', 'reported_blocked', 'harness_settled',
  'agent_exited', 'agent_timeout', 'agent_memory_limit', 'agent_killed', 'agent_failed',
  'input_omitted', 'tool_finished', 'tool_failed',
]);
const sessionTools = new Set(['read', 'search', 'shell', 'edit', 'write', 'task', 'report', 'mcp', 'other']);
const validEvents = events => Array.isArray(events) && events.length > 0 && events.length <= 32
  && events.every(event => typeof event === 'string' && (sessionEvents.has(event)
    || (event.startsWith('tool:') && sessionTools.has(event.slice(5)))));
const sessionStates = new Set(['open', 'finished', 'partial', 'truncated']);
const chunkBytesMax = 16384;
const decodedBytesMax = 4096;
const replyBytesMax = 1024;
const safeReply = reply => reply !== null && typeof reply === 'object' && Object.keys(reply).length === 3
  && ['report', 'blocked'].includes(reply.kind) && typeof reply.truncated === 'boolean'
  && typeof reply.text === 'string' && reply.text.trim().length > 0 && encoder.encode(reply.text).length <= replyBytesMax
  && !/[\x00-\x08\x0b-\x1f\x7f-\x9f\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/u.test(reply.text);
const retentionMs = 7 * 86400000;

async function sessionTransform(input, transform, limit) {
  const reader = new Blob([input]).stream().pipeThrough(transform).getReader();
  const result = new Uint8Array(limit);
  let length = 0;
  try {
    // Bound fragments as well as output bytes, including malformed stored data.
    for (let count = 0; count <= limit; count++) {
      const {value, done} = await reader.read();
      if (done) return result.slice(0, length);
      if (length + value.length > limit) break;
      result.set(value, length);
      length += value.length;
    }
    throw new Error('session chunk limit');
  } finally { await reader.cancel(); }
}

export async function writeSession(env, body) {
  const {run_id, attempt, request_id, generation, harness, sequence, state, events, reply} = JSON.parse(body);
  if (!['claude', 'codex', 'pi'].includes(harness) || !Number.isInteger(sequence) || sequence < 0 || sequence > 15
    || !sessionStates.has(state) || !validEvents(events) || (sequence === 0 && (state !== 'open' || events.length !== 1 || events[0] !== 'started'))
    || (sequence !== 0 && events.includes('started')) || (sequence === 15 && state === 'open')
    || (reply !== undefined && (state === 'open' || !safeReply(reply)))) return false;
  const db = env.SESSION_CACHE;
  const now = Date.now();
  const raw = encoder.encode(JSON.stringify(reply === undefined ? events : {events, reply}));
  if (raw.length > decodedBytesMax) return false;
  const gzip = await sessionTransform(raw, new CompressionStream('gzip'), chunkBytesMax);
  const statements = [];
  if (sequence === 0) {
    statements.push(db.prepare(`INSERT INTO session_attempts VALUES (?, ?, ?, ?, ?, ?, ?)
      ON CONFLICT (run_id, attempt) DO NOTHING`).bind(run_id, attempt, request_id, generation, harness, now, now + retentionMs));
  }
  statements.push(db.prepare(`INSERT INTO session_chunks (run_id, attempt, sequence, state, payload)
    SELECT run_id, attempt, ?, ?, ? FROM session_attempts AS a
    WHERE run_id = ? AND attempt = ? AND request_id = ? AND generation = ? AND harness = ? AND expires_at > ?
      AND (? = 0 OR EXISTS (SELECT 1 FROM session_chunks
        WHERE run_id = a.run_id AND attempt = a.attempt AND sequence = ? AND state = 'open'))
    ON CONFLICT (run_id, attempt, sequence) DO NOTHING`)
    .bind(sequence, state, gzip.buffer, run_id, attempt, request_id, generation, harness, now, sequence, sequence - 1));
  const results = await db.batch(statements);
  return results.at(-1)?.meta.changes === 1;
}

export async function readSession(env, runId) {
  const {results} = await env.SESSION_CACHE.prepare(`SELECT a.harness, a.expires_at, c.sequence, c.state, c.payload
    FROM session_attempts AS a JOIN session_chunks AS c USING (run_id, attempt)
    WHERE a.run_id = ? AND a.attempt = 1 AND a.expires_at > ?
    ORDER BY c.sequence LIMIT 16`).bind(Number(runId), Date.now()).all();
  if (!results.length) return 'null';
  const events = [];
  let state = 'open';
  let reply;
  for (const [sequence, row] of results.entries()) {
    if (row.sequence !== sequence || state !== 'open' || !sessionStates.has(row.state)
      || !Array.isArray(row.payload) || !row.payload.length || row.payload.length > chunkBytesMax) throw new Error('invalid cached chunk');
    const raw = await sessionTransform(Uint8Array.from(row.payload), new DecompressionStream('gzip'), decodedBytesMax);
    const decoded = JSON.parse(new TextDecoder('utf-8', {fatal: true}).decode(raw));
    const batch = Array.isArray(decoded) ? decoded : decoded?.events;
    if (!validEvents(batch)) throw new Error('invalid cached events');
    if (!Array.isArray(decoded)) {
      if (row.state === 'open' || !safeReply(decoded.reply)) throw new Error('invalid cached reply');
      reply = decoded.reply;
    }
    events.push(...batch);
    state = row.state;
  }
  const {harness, expires_at} = results[0];
  return JSON.stringify(expires_at > Date.now() ? {harness, expires_at, state, events, reply} : null);
}

// Authoritative profile/grant state: one dedicated object per immutable target repo ID.
// This object never receives a decryption key or plaintext. Only the Rust edge can call it.
const profileName = /^[a-z][a-z0-9]*(?:-[a-z0-9]+)*$/;
const profileSha = /^[a-f0-9]{40}$/;
const profileGolem = /^[a-z0-9_-]{1,64}$/;
const sealedEnvelope = /^(?:[A-Za-z0-9+/]{4})+(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/;
const isProfileName = name => typeof name === 'string' && name.length <= 64 && profileName.test(name);
const jsonProfile = (value, status = 200) => Response.json(value, {status, headers: {'Cache-Control': 'no-store'}});

export class CredentialProfiles {
  constructor(ctx) { this.storage = ctx.storage; }

  async fetch(request) {
    try {
      if (request.method !== 'POST') return jsonProfile(null, 405);
      // Requests are bounded by the edge. Bind a stored state to its numeric repository identity.
      const input = await request.json();
      if (!Number.isSafeInteger(input.repoId) || input.repoId < 1) return jsonProfile(null, 400);
      return await this.storage.transaction(async txn => {
        const state = await txn.get('profiles') ?? {repoId: input.repoId, revision: null, profiles: []};
        if (state.repoId !== input.repoId || typeof input.key !== 'string') return jsonProfile(null, 409);
        if (state.revision !== null && state.key !== input.key) {
          const rotated = state.key !== undefined;
          let cleared = false;
          for (const profile of state.profiles) {
            if ((rotated || profile.key !== input.key) && profile.grants.length) {
              profile.grants = [];
              cleared = true;
            }
          }
          state.key = input.key;
          if (rotated || cleared) state.revision = crypto.randomUUID();
          await txn.put('profiles', state);
        }
        const view = () => jsonProfile({revision: state.revision, profiles: state.profiles.map(({name, grants, key}) => ({name, grants, current_key: key === input.key}))});
        if (input.action === 'list') return view();
        if (['authorize', 'release'].includes(input.action)) {
          if (typeof input.key !== 'string' || !profileGolem.test(input.golem) || !profileSha.test(input.head)
            || !Array.isArray(input.names) || input.names.length === 0 || input.names.length > 16
            || !input.names.every(isProfileName) || new Set(input.names).size !== input.names.length
            || (input.action === 'release' && input.revision !== state.revision)) return jsonProfile(null, 409);
          const profiles = input.names.map(name => state.profiles.find(row => row.name === name));
          if (!profiles.every(profile => profile?.key === input.key
            && profile.grants.some(grant => grant.golem === input.golem && grant.head === input.head))) return jsonProfile(null, 409);
          if (input.action === 'authorize') return jsonProfile({revision: state.revision});
          return jsonProfile({profiles: profiles.map(({name, sealed, sealedAt}) => ({name, sealed, sealed_at: sealedAt}))});
        }
        if (!isProfileName(input.name)) return jsonProfile(null, 400);
        if (input.revision !== state.revision) return jsonProfile(null, 409);
        const profile = state.profiles.find(row => row.name === input.name);
        switch (input.action) {
          case 'replace': {
            // Fixed header overhead for sealed boxes, plus the bounded UTF-8 envelope.
            if (typeof input.sealed !== 'string' || input.sealed.length > 8192 || !sealedEnvelope.test(input.sealed)
              || atob(input.sealed).length <= 48 || (!profile && state.profiles.length >= 16)) return jsonProfile(null, 400);
            if (profile) state.profiles = state.profiles.filter(row => row !== profile);
            state.profiles.push({name: input.name, key: input.key, sealed: input.sealed, sealedAt: input.revision, grants: []});
            break;
          }
          case 'delete':
            if (!profile) return jsonProfile(null, 404);
            state.profiles = state.profiles.filter(row => row !== profile);
            break;
          case 'grant':
            if (!profile || profile.key !== input.key) return jsonProfile(null, 409);
            if (!profileGolem.test(input.golem) || !profileSha.test(input.head)) return jsonProfile(null, 400);
            profile.grants = profile.grants.filter(grant => grant.golem !== input.golem);
            if (profile.grants.length >= 20) return jsonProfile(null, 400);
            profile.grants.push({golem: input.golem, head: input.head});
            break;
          case 'revoke':
            if (!profile) return jsonProfile(null, 404);
            if (!profileGolem.test(input.golem)) return jsonProfile(null, 400);
            profile.grants = profile.grants.filter(grant => grant.golem !== input.golem);
            break;
          default: return jsonProfile(null, 400);
        }
        state.revision = crypto.randomUUID();
        await txn.put('profiles', state);
        return view();
      });
    } catch { return jsonProfile(null, 503); }
  }
}

export async function expireSessions(env) {
  await env.SESSION_CACHE.prepare(`DELETE FROM session_attempts WHERE (run_id, attempt) IN (
    SELECT run_id, attempt FROM session_attempts WHERE expires_at <= ? ORDER BY expires_at, run_id, attempt LIMIT 128
  )`).bind(Date.now()).run();
}
