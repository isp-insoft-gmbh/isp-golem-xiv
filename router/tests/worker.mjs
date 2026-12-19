// Executes the delivered worker-build artifact in workerd via Miniflare 5.
// Usage: node router/tests/worker.mjs <miniflare module path> <worker-build output>
// GitHub is a stateful HTTP double; this proves runtime wiring, not live GitHub behavior.
import assert from 'node:assert/strict';
import {verifyAdminPage} from './admin-page.mjs';
import {proveCredentialSandbox} from './credential-sandbox.mjs';
import {createHash, createHmac, generateKeyPairSync, sign} from 'node:crypto';
import {readdir, readFile} from 'node:fs/promises';
import {join, relative, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {setTimeout as sleep} from 'node:timers/promises';

const {Miniflare, Response: RuntimeResponse} = await import(pathToFileURL(process.argv[2]).href);
const ResponseType = RuntimeResponse ?? Response;
const artifact = resolve(process.argv[3]);
const modules = {};
for (const file of await readdir(artifact, {recursive: true, withFileTypes: true})) {
  if (!file.isFile()) continue;
  const path = join(file.parentPath, file.name);
  const name = relative(artifact, path).replaceAll('\\', '/');
  if (name.endsWith('.wasm')) modules[name] = {type: 'wasm', contents: new Uint8Array(await readFile(path))};
  else if (name.endsWith('.js') || name.endsWith('.mjs')) modules[name] = {type: 'esm', contents: await readFile(path, 'utf8')};
}
assert.ok(modules['index.js'], 'worker-build entry missing');
const repository = 'isp-insoft-gmbh/isp-golem-xiv-test-fixture';
const ops = 'isp-insoft-gmbh/isp-golem-xiv-ops';
let head = 'a'.repeat(40);
const privateKey = generateKeyPairSync('rsa', {modulusLength: 2048}).privateKey.export({type:'pkcs1', format:'pem'});
const secret = 'fixture-webhook-secret';
const credentialDefinition = '---\ncredentials: [staging-read]\nschedule: daily\nowner: member\n---\nSynthetic task.';
const files = new Map([
  ['hello.md', '---\n---\nRead the private fixture repository.'],
  ['broken.md', '---\nschedule: someday\n---\nInvalid schedule.'],
  ['stop.md', '---\n---\nReserved name.'],
]);
const onboardRepo = 'isp-insoft-gmbh/isp-golem-xiv-test-onboard';
const state = {onboard: {golems: null, writes: [], branches: [], pulls: [], issues: [], pins: [], patches: 0, comments: []}, oauthExchanges: [], seatWrites: [], seatSecrets: new Set(), secretReads: [], variables: new Map(), variableWrites: [], removedMembers: new Set(), calls: 0, dispatches: [], checks: [], comments: [], reactions: [], refs: new Map(), tags: new Map(), tagId: 1, queue: [], enqueueAttempts: [], internal: [], documents: new Map()};
let protocol2 = false;
let installation = [{id:99, full_name:repository, default_branch:'trunk', topics:[]}];
const repository2 = 'isp-insoft-gmbh/isp-golem-xiv-test-second';
const repository3 = 'isp-insoft-gmbh/isp-golem-xiv-test-late';
const repositoryFiles = new Map([[repository, files]]);
const adminRepositoryFailures = new Set();
let adminInstallationFailure = false;
let defaultBranch = 'trunk';
let headReference;
let headStatus = 200;
state.headReads = [];
state.contentRefs = [];
state.definitionReads = [];
state.fullCommitReads = 0;
const metadata = name => ({id:name === repository ? 99 : name === repository2 ? 100 : 101, full_name:name, default_branch:defaultBranch, topics:[]});
let installed = true;
let dispatchStatus = 204;
// Invented X25519 secret keys are SHA-256 of these labels. `sealed` was produced by libsodium
// (PyNaCl 1.6.2) as crypto_box_seal of `message` for the recipient with that ephemeral key, and
// opened by libsodium's crypto_box_seal_open; `recipientPublic` is libsodium's derived public key.
const sealedFixture = {
  recipientSecret: 'isp-golem-xiv fixture recipient',
  ephemeralSecret: 'isp-golem-xiv fixture ephemeral',
  recipientPublic: '8Y6dzHa/TUrXLhsilriU0wZWao+8W28LRjg8kve/4TI=',
  message: 'sk-ant-oat01-fixture-not-a-credential',
  sealed: '7dLGTa59piM3xAIJnP0ZXl2Y5Czbt2NB/IbWELSN8DOJHCKQYI2Vrl5PnUhXpOkywAdElx2D9uJ+Yq8iu0dAnuiyjby9ABukJJW/PPy1RMrrKZ5bZA==',
};
const answer = (status, body) => new ResponseType(body === null ? null : JSON.stringify(body), {status, headers: {'Content-Type':'application/json'}});
async function github(request) {
  state.calls++;
  const url = new URL(request.url);
  if (url.origin === 'https://fixture-coordinator.invalid') {
    const body = await request.json();
    if (body.action.startsWith('queue_')) {
      (state.operatorCalls ??= []).push(body);
      return answer(200, {rows:[], next:[], snapshot_at:'2030-01-01T00:00:00Z'});
    }
    if (body.action === 'enqueue') {
      state.enqueueAttempts.push(structuredClone(body.request));
      if (state.rejectNextEnqueue > 0) {state.rejectNextEnqueue--; state.rejectedAdmission = body.request; return answer(429,{});}
      const existing = state.queue.find(request => request.delivery_id === body.request.delivery_id);
      if (existing) assert.deepEqual(body.request,existing,'admission replay must preserve exact check/request');
      else state.queue.push(body.request);
      if (state.pauseNextEnqueue) {
        const until = state.pauseNextEnqueue; state.pauseNextEnqueue = null;
        return answer(200, {state:'refused', request_id:body.request.delivery_id, paused_until:until});
      }
    } else {
      state.internal.push(body);
      if (body.action === 'tick') state.refs.set('refs/heads/golem-state', head);
    }
    return answer(200, {state:body.action === 'enqueue' ? 'pending' : 'granted', request_id:body.request?.delivery_id});
  }
  if (url.origin === 'https://github.com' && url.pathname === '/login/oauth/access_token' && request.method === 'POST') {
    assert.equal(request.headers.get('Accept'), 'application/json');
    const form = new URLSearchParams(await request.text());
    state.oauthExchanges.push(Object.fromEntries(form));
    const token = {'member-code':'oauth-member-token', 'other-code':'oauth-other-token', 'outsider-code':'oauth-outsider-token'}[form.get('code')];
    return answer(200, token && form.get('client_secret') === 'fixture-client-secret' ? {access_token:token, token_type:'bearer', scope:''} : {error:'bad_verification_code'});
  }
  const close = state.branchClose;
  if (close && url.origin === 'https://github.com' && url.pathname.startsWith(`/${repository}.git/`)) {
    assert.equal(request.headers.get('Authorization'),`Basic ${btoa('x-access-token:scoped-fixture')}`);
    const ref = `refs/heads/${close.pull.head.ref}`;
    const pkt = s => (s.length+4).toString(16).padStart(4,'0')+s;
    const adv = request.method === 'GET';
    if (!adv) {
      assert.equal(await request.text(),pkt(`${head} ${'0'.repeat(40)} ${ref}\0report-status\n`)+'0000');
      close.posts++;
    }
    return new ResponseType(adv ? '001f# service=git-receive-pack\n0000'+pkt(`${head} ${ref}\0delete-refs report-status\n`)+'0000' : pkt('unpack ok\n')+pkt(`ok ${ref}\n`)+'0000',{headers:{'Content-Type':`application/x-git-receive-pack-${adv?'advertisement':'result'}`}});
  }
  const credential = state.credentialWorkflow;
  if (url.origin === 'https://token.actions.githubusercontent.com' && url.pathname === '/.well-known/jwks' && credential) {
    return answer(200, {keys:[credential.jwk]});
  }
  assert.equal(url.origin, 'https://api.github.com');
  const path = url.pathname;
  const method = request.method;
  if (state.readOnlyPreview && method !== 'GET' && !/^\/app\/installations\/\d+\/access_tokens$/.test(path)) {
    state.previewWrites.push([method, path]);
    return answer(500, {});
  }
  const body = (['POST','PUT'].includes(method) || (method === 'DELETE' && path.includes('/contents/'))) ? await request.json() : null;
  if (close) {
    if (path === '/app/installations/153964219/access_tokens' && body?.permissions) {
      assert.deepEqual(body,{repository_ids:[99],permissions:{contents:'write'}});
      close.tokens++; return answer(201,{token:'scoped-fixture'});
    }
    if (path === `/repos/${repository}/branches/golems%2Fretained`) return answer(200,close.branch);
    if (path === `/repos/${repository}/pulls`) {
      if (url.searchParams.get('state') === 'all') {close.lookups++; return answer(200,[close.latest]);}
      return answer(200,close.open);
    }
    if (path === `/repos/${repository}/issues/43/comments`) { close.reports.push(body.body); return answer(201,{}); }
  }
  if (path.startsWith(`/repos/${ops}/contents/`) && ['PUT','DELETE'].includes(method) && body?.branch === 'golem-state' && !state.refs.has('refs/heads/golem-state')) return answer(404, {message:'Branch not found'});
  if (credential) {
    if (path === `/repos/${ops}`) return answer(200, {id:500, full_name:ops,owner:{login:'isp-insoft-gmbh',id:600}});
    if (path === `/repos/${ops}/git/ref/heads/trunk`) return answer(200, {object:{sha:credential.tips.shift() ?? credential.tip, type:'commit'}});
    if (path === `/repos/${ops}/contents/queue.json`) {
      if (method === 'GET') return answer(200, {...credential.journal, encoding:'base64'});
      if (body.sha !== credential.journal.sha) return answer(409, {});
      const sha = String(state.tagId++).padStart(40, '0');
      credential.journal = {sha,content:body.content};
      return answer(200, {content:{sha}});
    }
    if (path === `/repos/${ops}/actions/workflows/runner.yml/runs` && url.searchParams.has('status')) return answer(200, {total_count:0,workflow_runs:[]});
    if (path === `/repos/${ops}/actions/workflows/credential-runner.yml/dispatches`) {
      assert.equal(request.headers.get('X-GitHub-Api-Version'), '2026-03-10');
      assert.equal(body.return_run_details, true);
      const wire = JSON.parse(body.inputs.request);
      assert.equal(wire.version, 3);
      assert.ok(!('profiles' in wire) && !('credential_revision' in wire) && !('sealed' in wire));
      const id = 10000 + credential.runs.size;
      credential.runs.set(id, {id, wire, event:'workflow_dispatch',path:'.github/workflows/credential-runner.yml',head_branch:'trunk',head_sha:credential.tip,
        display_title:`credential ${wire.delivery_id}`,run_attempt:1,status:'in_progress',updated_at:'2026-12-04T12:00:00Z'});
      return answer(200, {workflow_run_id:id});
    }
    const attempt = path.match(/^\/repos\/isp-insoft-gmbh\/isp-golem-xiv-ops\/actions\/runs\/(\d+)\/attempts\/1$/);
    if (attempt) {
      assert.equal(method,'GET');
      const id = Number(attempt[1]);
      credential.attemptReads.push(id);
      if (credential.firstAttempt.has(id)) return answer(...credential.firstAttempt.get(id));
      const run = credential.runs.get(id);
      if (run?.run_attempt !== 1) return answer(404, {});
      const {wire, ...first} = run;
      return answer(200, first);
    }
    if (path.startsWith(`/repos/${ops}/actions/runs/`) && credential.runs.has(Number(path.split('/').at(-1)))) {
      if (credential.latestStatus) return answer(credential.latestStatus, {});
      const {wire, ...run} = credential.runs.get(Number(path.split('/').at(-1)));
      return answer(200, run);
    }
    if (/\/check-runs\/\d+$/.test(path)) {
      const id = Number(path.split('/').at(-1));
      const saved = state.checks[id-1];
      if (!saved) return answer(404, {});
      if (method === 'PATCH') {
        Object.assign(saved, await request.json());
        credential.afterCheckPatch?.(id);
      }
      return answer(200, {...saved,id,app:{id:4605060}});
    }
  }
  if (path === `/repos/${ops}/actions/variables/GOLEM_PROTOCOL_VERSION`) return answer(protocol2 ? 200 : 404, {value:'2'});
  if (path === '/installation/repositories') {
    if (adminInstallationFailure) return answer(503,{});
    if (url.searchParams.get('per_page') === '20') {
      const start = (Number(url.searchParams.get('page')) - 1) * 20;
      return answer(200, {total_count:installation.length, repositories:installation.slice(start,start+20)});
    }
    assert.equal(url.searchParams.get('per_page'), '1');
    const page = Number(url.searchParams.get('page'));
    return answer(200, {total_count:installation.length, repositories:state.installationPage ?? installation.slice(page-1,page)});
  }
  if (path === `/repos/${ops}/contents/scheduler-v2.json` || path === `/repos/${ops}/contents/events-v2.json` || path.startsWith(`/repos/${ops}/contents/events-v2/`)) {
    const previous = state.documents.get(path);
    if (method === 'GET' && path.endsWith('/events-v2.json')) state.eventIndexReads = (state.eventIndexReads ?? 0) + 1;
    if (method === 'GET') return previous ? answer(200, {...previous, encoding:'base64'}) : answer(404, {});
    assert.equal(body.branch, 'golem-state');
    if (method === 'PUT' && !previous && state.failInitialDocument === path) {state.failInitialDocument = null; state.failedInitialDocument = path; return answer(503,{});}
    // Another writer on golem-state: GitHub refuses with 409 although this file is unchanged.
    if (method === 'PUT' && state.branchConflicts > 0) {state.branchConflicts--; return answer(409, {});}
    if (body.sha !== previous?.sha) return answer(409, {});
    if (method === 'DELETE') {state.documents.delete(path); return answer(200, {});}
    const sha = String(state.tagId++).padStart(40, '0');
    state.documents.set(path, {sha,content:body.content});
    return answer(previous ? 200 : 201, {content:{sha}});
  }
  if (path === `/repos/${ops}/contents/events-v2`) return answer(200, [...state.documents.keys()].filter(key => key.includes('/events-v2/')).sort().map(key => ({name:key.split('/').at(-1)})));
  if (path === `/repos/${onboardRepo}` || path.startsWith(`/repos/${onboardRepo}/`)) {
    const o = state.onboard;
    const sub = path.slice(`/repos/${onboardRepo}`.length);
    if (sub === '') return answer(200, {id:150, full_name:onboardRepo, default_branch:'trunk', private:true, topics:[], archived:o.archived ?? false});
    if (sub === '/collaborators/member/permission') return answer(200, {permission:o.permission ?? 'write',role_name:'custom-role-name',user:{login:o.permissionLogin ?? 'member',id:o.permissionId ?? 42}});
    if (sub === '/collaborators/other/permission') return answer(200, {permission:'admin',user:{login:'other',id:44}});
    const pullMetadata = (pull, index) => ({...pull,number:index+1,state:o.pullState ?? 'open',user:{login:o.pullAuthor ?? 'isp-golem-xiv[bot]'},head:{ref:pull.head,repo:{full_name:onboardRepo}},base:{ref:pull.base,repo:{full_name:onboardRepo}},html_url:`https://github.com/${onboardRepo}/pull/${index+1}`});
    if (sub === '/pulls' && method === 'GET') {assert.equal(url.searchParams.get('state'),'all'); assert.equal(url.searchParams.get('head'),'isp-insoft-gmbh:golems/enable'); assert.equal(url.searchParams.get('per_page'),'1'); return answer(200,o.pulls.slice(0,1).map(pullMetadata));}
    if (sub === '/git/ref/heads/trunk') return answer(200, {object:{type:'commit',sha:o.credentialHead ?? head}});
    if (sub === '/commits/trunk') {state.fullCommitReads++; return answer(200, {sha:head,files:[{patch:'x'.repeat(524288)}]});}
    if (sub === '/contents/.golems') return o.golems ? answer(200, [...o.golems].map(([name,content]) => ({name,type:'file',size:Buffer.byteLength(content)}))) : answer(404, {});
    if (sub.startsWith('/contents/.golems/') && method === 'GET') {
      const content = o.golems?.get(sub.split('/').at(-1));
      return content === undefined ? answer(404, {}) : answer(200, {type:'file',encoding:'base64',content:Buffer.from(content).toString('base64')});
    }
    if (sub === '/contents' && method === 'GET') return answer(200, [{name:'README.md'},{name:'mise.toml'}]);
    if (sub.startsWith('/contents/') && method === 'PUT') {o.writes.push({path:sub.slice('/contents/'.length), branch:body.branch, content:Buffer.from(body.content,'base64').toString()}); return answer(201, {content:{sha:'d'.repeat(40)}});}
    if (sub === '/git/refs' && method === 'POST') {if(o.branchStatus) return answer(o.branchStatus,{}); o.branches.push(body); return answer(201, {ref:body.ref});}
    if (sub === '/pulls' && method === 'POST') {o.pulls.push(body); return answer(201, pullMetadata(body,o.pulls.length-1));}
    if (sub === '/issues' && method === 'GET') return answer(200, o.issues.filter(issue => issue.state === 'open'));
    if (sub === '/issues' && method === 'POST') {const issue = {number:100+o.issues.length, node_id:`I_node${o.issues.length}`, state:'open', user:{login:'isp-golem-xiv[bot]'}, title:body.title, body:body.body}; o.issues.push(issue); return answer(201, issue);}
    const patch = sub.match(/^\/issues\/(\d+)$/);
    const issue = patch && o.issues.find(i => i.number === Number(patch[1]));
    if (patch && !issue) return answer(404, {});
    if (patch && method === 'GET') return answer(200, issue);
    if (patch && method === 'PATCH') {const update = await request.json(); issue.body = update.body; o.patches++; return answer(200, issue);}
    const comments = sub.match(/^\/issues\/(\d+)\/comments$/);
    if (comments && method === 'POST') {o.comments.push({issue:Number(comments[1]), body:body.body}); return answer(201, {id:o.comments.length});}
  }
  if (path === '/graphql' && method === 'POST' && body.query.includes('refs(refPrefix: "refs/tags/golem-admin/"')) {
    assert.ok(!body.query.includes('instructions') && !body.query.includes('target { __typename oid message'), 'never select original request message');
    if (state.adminAuditErrors) return answer(200,{errors:[{message:'DO NOT EXPOSE GRAPHQL ERROR'}]});
    return answer(200,{data:{repository:{refs:state.adminAuditPages?.[body.variables.after ?? 'first'] ?? {nodes:[],pageInfo:{hasNextPage:false,endCursor:null}}}}});
  }
  if (path === '/graphql' && method === 'POST') {state.onboard.pins.push(body.variables.id); return answer(200, {data:{pinIssue:{issue:{id:body.variables.id}}}});}
  if (path === `/repos/${ops}/actions/secrets`) return answer(200, {total_count:3, secrets:[{name:'APP_PRIVATE_KEY'},{name:'SEAT_MEMBER__ANTHROPIC'},{name:'SEAT_GONE_PERSON__OPENAI_CODEX'}]});
  if (path === '/orgs/isp-insoft-gmbh/members') return answer(200, [{login:'member'},{login:'other'}]);
  const target = [repository,repository2,repository3].find(name => path.startsWith(`/repos/${name}/`) || path === `/repos/${name}`);
  if (target) {
    if (path === `/repos/${target}`) return target === repository && !installed ? answer(404, {}) : answer(200, metadata(target));
    if ([`/repos/${target}/git/ref/heads/trunk`,`/repos/${target}/git/ref/heads/release/next`,`/repos/${target}/git/ref/heads/release/v1%25%23`].includes(path)) {
      state.headReads.push(path);
      return adminRepositoryFailures.has(target) ? answer(404,{}) : answer(headStatus,headReference ?? {object:{type:'commit',sha:head}});
    }
    if (path === `/repos/${target}/commits/trunk`) {state.fullCommitReads++; return answer(200, {sha:head,files:[{patch:'x'.repeat(524288)}]});}
    const targetFiles = repositoryFiles.get(target) ?? new Map();
    if (path === `/repos/${target}/contents/.golems`) {state.contentRefs.push(url.searchParams.get('ref')); return answer(200, [...targetFiles].map(([name,content]) => ({name,type:'file',size:Buffer.byteLength(content)})));}
    if (path.startsWith(`/repos/${target}/contents/.golems/`)) {
      const name = path.split('/').at(-1);
      state.definitionReads.push(name);
      const content = targetFiles.get(name);
      return content === undefined ? answer(404,{}) : answer(200,{type:'file',encoding:'base64',content:Buffer.from(content).toString('base64')});
    }
  }
  if (path === `/repos/${ops}/actions/workflows/runner.yml/runs`) {
    assert.equal(url.searchParams.get('per_page'), '10');
    assert.match(url.searchParams.get('created'), /^\d{4}-\d\d-\d\dT\d\d:\d\d:00Z\.\.\d{4}-\d\d-\d\dT\d\d:\d\d:00Z$/);
    const page = Number(url.searchParams.get('page'));
    return answer(200, state.adminRunList ?? {total_count:state.adminRuns?.length ?? 0, workflow_runs:(state.adminRuns ?? []).slice((page-1)*10,page*10)});
  }
  if (path === '/user') {
    const oauthLogin = {'Bearer oauth-member-token':'member', 'Bearer oauth-other-token':'other', 'Bearer oauth-outsider-token':'outsider'}[request.headers.get('Authorization')];
    if (oauthLogin) return answer(200, {login:oauthLogin, id:oauthLogin === 'member' ? 42 : oauthLogin === 'other' ? 44 : 43});
    if (request.headers.get('Authorization') === 'Bearer redirect-fixture-token') return new ResponseType('{}', {status:302, headers:{Location:'https://must-not-receive-token.invalid/'}});
    return answer(request.headers.get('Authorization') === 'Bearer valid-fixture-token' ? 200 : 401, {login:'member'});
  }
  if (path === '/app/installations/153964219/access_tokens') return answer(201, {token:'fixture-installation-token'});
  if (path === `/repos/${ops}/git/ref/heads/trunk`) return answer(200, {object:{sha:head, type:'commit'}});
  if (path === `/repos/${ops}/git/ref/heads/golem-state`) return state.refs.has('refs/heads/golem-state') ? answer(200, {ref:'refs/heads/golem-state',object:{sha:head,type:'commit'}}) : answer(404, {});
  if (path === `/repos/${ops}/git/matching-refs/tags/golem-event/`) return answer(200, [...state.refs].filter(([ref]) => ref.startsWith('refs/tags/golem-event/')).map(([ref,sha]) => ({ref,object:{sha,type:'tag'}})));
  if (path.startsWith(`/repos/${ops}/git/refs/tags/`) && method === 'DELETE') {
    const ref = 'refs/' + path.slice(`/repos/${ops}/git/refs/`.length);
    return answer(state.refs.delete(ref) ? 204 : 404, null);
  }
  if (path === `/repos/${ops}/git/blobs` && method === 'POST') {
    assert.equal(body.encoding, 'utf-8');
    state.blobs ??= new Map();
    const sha = 'b' + String(state.blobs.size + 1).padStart(39, '0');
    state.blobs.set(sha, body.content);
    return answer(201, {sha});
  }
  if (path === `/repos/${ops}/git/tags` && method === 'POST') {
    // Records are rooted in blobs: a tag of a commit would strand later receipts after a pin.
    if (body.tag?.startsWith('golem-event/')) assert.ok(body.type === 'blob' && state.blobs?.get(body.object) === body.message, 'event source wraps a blob of its message');
    const sha = String(state.tagId++).padStart(40, '0');
    state.tags.set(sha, {...body, sha});
    return answer(201, {sha});
  }
  if (path === `/repos/${ops}/git/refs` && method === 'POST') {
    if (body.ref === 'refs/tags/golem-onboarding/150' && state.onboard.rejectClaim) return answer(422,{});
    if (state.refs.has(body.ref)) return answer(422, {message:'Reference already exists'});
    state.refs.set(body.ref, body.sha);
    return answer(201, {ref:body.ref, object:{sha:body.sha, type:'tag'}});
  }
  if (path.startsWith(`/repos/${ops}/git/ref/tags/`)) {
    const ref = 'refs/' + path.slice(`/repos/${ops}/git/ref/`.length);
    const sha = state.refs.get(ref);
    return sha ? answer(200, {ref, object:{sha, type:ref.startsWith('refs/tags/golem-onboarding/') ? 'commit' : 'tag'}}) : answer(404, {});
  }
  if (path.startsWith(`/repos/${ops}/git/tags/`)) return answer(200, state.tags.get(path.split('/').at(-1)));
  if (path.startsWith('/orgs/isp-insoft-gmbh/memberships/')) {
    const login = path.split('/').at(-1);
    if (login === 'outsider' || state.removedMembers.has(login)) return answer(404, {});
    if (login === 'member' && state.membershipStatus) return answer(state.membershipStatus, {});
    return answer(200, {state:'active', role:login === 'member' ? state.memberRole ?? 'member' : 'member', user:{login:state.membershipLogin ?? login,id:state.membershipId ?? (login === 'other' ? 44 : 42)}});
  }
  if (path === `/repos/${ops}/actions/secrets/public-key`) return answer(200, {key_id:'568250167242549743', key:sealedFixture.recipientPublic});
  if (path.startsWith(`/repos/${ops}/actions/secrets/`)) {
    const name = path.split('/').at(-1);
    if (method === 'PUT') {
      state.seatWrites.push({name, body});
      const replaced = state.seatSecrets.has(name);
      state.seatSecrets.add(name);
      return replaced ? answer(204, null) : answer(201, {});
    }
    state.secretReads.push(name);
    return answer(['SEAT_MEMBER__ANTHROPIC', 'SEAT_CODEXONLY__OPENAI_CODEX'].includes(name) || state.seatSecrets.has(name) ? 200 : 404, {});
  }
  if (path === `/repos/${ops}/actions/variables` && method === 'POST') {
    state.variableWrites.push({method, body});
    if (state.variables.has(body.name)) return answer(409, {});
    state.variables.set(body.name, body.value);
    return answer(201, {});
  }
  if (path.startsWith(`/repos/${ops}/actions/variables/`)) {
    const name = path.split('/').at(-1);
    if (method === 'PATCH') {
      const update = await request.json();
      state.variableWrites.push({method, name, body:update});
      if (!state.variables.has(name)) return answer(404, {});
      state.variables.set(name, update.value);
      return answer(204, null);
    }
    return state.variables.has(name) ? answer(200, {name, value:state.variables.get(name)}) : answer(404, {});
  }
  if (path.endsWith('/reactions')) {state.reactions.push({path, ...body}); return answer(201, {id:1});}
  if (path.endsWith('/check-runs')) {state.checks.push(body); return answer(201, {id:state.checks.length});}
  if (path === `/repos/${ops}/actions/workflows/runner.yml/dispatches`) {state.dispatches.push(body); return answer(dispatchStatus, dispatchStatus === 204 ? null : {});}
  if (path === `/repos/${repository}/issues/1/comments`) {state.comments.push(body.body); return answer(201, {id:state.comments.length});}
  if (path === `/repos/${repository}/pulls/7`) return answer(200, {number:7, head:{sha:'c'.repeat(40)}});
  if (path === `/repos/${repository}/pulls/7/files`) return answer(200, state.pullFiles ?? []);
  if (path.startsWith('/repos/')) return answer(404, {});
  throw new Error(`Unexpected fixture API: ${method} ${path}`);
}
// Exercise Rust -> named org DO binding without conflating policy tests with queue tests.
modules['policy-entry.js'] = {type:'esm', contents:`export {default, Coordinator, CredentialProfiles} from './index.js'; export class PolicyCoordinator { async fetch(request) { return fetch('https://fixture-coordinator.invalid', {method:'POST',body:await request.text()}); } }`};
const createWorker = (profiles = false, credentialPin = null) => new Miniflare({workers:[{
  config:{name:'router-fixture', compatibilityDate:'2026-10-06', manifest:{mainModule:'policy-entry.js', modules}, exports:{PolicyCoordinator:{type:'durable-object',storage:'sqlite'},Coordinator:{type:'durable-object',storage:'sqlite'},CredentialProfiles:{type:'durable-object',storage:'sqlite'}}, env:{
    COORDINATOR:{type:'durable-object',worker:'router-fixture',exportName:credentialPin ? 'Coordinator' : 'PolicyCoordinator'},
    ...(credentialPin ? {CREDENTIAL_WORKFLOW_SHA:{type:'text',value:credentialPin},CREDENTIAL_SEAT_LOGIN:{type:'text',value:'member'}} : {}),
    CREDENTIAL_PROFILES:{type:'durable-object',worker:'router-fixture',exportName:'CredentialProfiles'},
    ...(profiles ? {CREDENTIAL_PROFILE_PUBLIC_KEY:{type:'text',value:sealedFixture.recipientPublic}} : {}),
    VERSION:{type:'text', value:'fixture-version'},
    APP_PRIVATE_KEY:{type:'text', value:privateKey},
    WEBHOOK_SECRET:{type:'text', value:secret},
    APP_CLIENT_SECRET:{type:'text', value:'fixture-client-secret'},
  }},
  dev:{outboundService:{type:'fetcher', handler:github}},
}]});
let worker = createWorker();
const base = 'https://router.invalid';
async function tick(timestamp) {
  const before = state.calls;
  const entry = await worker.getWorker();
  await entry.scheduled({scheduledTime:timestamp,cron:'* * * * *'});
  assert.ok(state.calls-before <= 50, `scheduled batch used ${state.calls-before} calls`);
}
const cursorPath = `/repos/${ops}/contents/scheduler-v2.json`;
const authoringFiles = ['AGENTS.md', 'CLAUDE.md', 'GEMINI.md', 'README.md', 'CONTRIBUTING.md', 'CHANGELOG.md', 'CODE_OF_CONDUCT.md', 'SECURITY.md', 'LICENSE.md', 'SUPPORT.md', 'copilot-instructions.md'];
const cursor = () => JSON.parse(Buffer.from(state.documents.get(cursorPath).content, 'base64'));
async function eventually(condition, description) {
  for (let attempt = 0; attempt < 200; attempt++) {if (condition()) return; await sleep(25);}
  assert.fail(`Timed out: ${description}`);
}
function payload(login = 'member', command = '@isp-golem-xiv hello say fixture\n\n  Keep this indentation.\r\n@isp-golem-xiv other\n') {
  return {action:'created', sender:{id:42, login, type:'User'}, repository:{id:99, full_name:repository}, installation:{id:153964219}, issue:{number:1}, comment:{id:100, body:command, user:{id:42, login, type:'User'}}};
}
async function branchCloseCases() {
  const pull = {state:'closed',closed_at:'2026-12-14T01:00:00Z',number:43,body:'<!-- isp-golem-xiv repository=99 golem=hello -->',user:{login:'isp-golem-xiv[bot]'},head:{ref:'golems/retained',repo:{id:99},sha:head},base:{ref:'trunk',repo:{id:99}}};
  const event = {...payload(),action:'closed',number:43,pull_request:pull,comment:null,issue:null};
  const branch = {name:pull.head.ref,protected:false,commit:{sha:head,author:{login:'isp-golem-xiv[bot]'},commit:{verification:{verified:true}}}};
  const f = state.branchClose = {pull,latest:pull,branch,open:[],reports:[],posts:0,tokens:0,lookups:0};
  try {
    assert.equal((await deliver('bad-signature-close',event,false,false,'pull_request')).status,401);
    for (const [label,modify] of [['human author',p=>p.user.login='member'],['fork',p=>p.head.repo.id=123],['missing marker',p=>p.body=''],['open',p=>p.state='open']]) {
      const e = structuredClone(event); modify(e.pull_request); await deliver(`close-${label}`,e,true,false,'pull_request');
    }
    await deliver('owned-close',event,true,false,'pull_request');
    await eventually(()=>f.posts===1,'owned close sends one leased deletion');
    await deliver('owned-close',event,true,false,'pull_request');
    for (const [name,change] of [['reopened',{state:'open'}],['new cycle',{number:44}],['reclosed',{closed_at:'2026-12-15T01:00:00Z'}]]) {
      f.latest={...pull,...change}; const before=f.lookups;
      await deliver(`stale-close-${name}`,event,true,false,'pull_request'); await eventually(()=>f.lookups>before,`revalidate ${name}`);
    }
    f.latest=pull;
    for (const [name,mutate] of [['moved',()=>f.branch.commit.sha='b'.repeat(40)],['protected',()=>f.branch.protected=true],['human tip',()=>f.branch.commit.author.login='member'],['other open PR',()=>f.open=[{number:42}]],['shared assignment',()=>files.set('other.md','---\nbranch: golems/retained\n---\nOther task.')]]) {
      f.branch = structuredClone(branch); f.open=[]; mutate(); const before=f.reports.length;
      await deliver(`preserve-${name}`,event,true,false,'pull_request'); await eventually(()=>f.reports.length>before,`report ${name}`);
    }
    assert.equal(f.tokens,1); assert.equal(f.posts,1);
  } finally { files.delete('other.md'); delete state.branchClose; }
}
function deliveryId(name) {
  const hex = createHash('sha256').update(name).digest('hex');
  return `${hex.slice(0,8)}-${hex.slice(8,12)}-${hex.slice(12,16)}-${hex.slice(16,20)}-${hex.slice(20,32)}`;
}
async function deliver(id, value, signatureValid = true, malformedId = false, event = 'issue_comment') {
  const body = JSON.stringify(value);
  const signature = createHmac('sha256', signatureValid ? secret : 'wrong-fixture-secret').update(body).digest('hex');
  return worker.dispatchFetch(`${base}/webhook`, {method:'POST', body, headers:{'Content-Type':'application/json', 'X-GitHub-Event':event, 'X-GitHub-Delivery':malformedId ? id : deliveryId(id), 'X-Hub-Signature-256':`sha256=${signature}`}});
}
try {
  if (process.argv.includes('--admin-only')) {
    // Match full-suite scheduler discovery: the first installed repo need not be `repository`.
    repositoryFiles.set(repository2,new Map([['beta.md','---\nschedule: daily\nowner: member\n---\nSecond repo task.']]));
    installation = [metadata(repository2),metadata(repository)];
    await seatRegistration();
  }
  else {
  const health = await worker.dispatchFetch(`${base}/health`);
  assert.equal(health.status, 200);
  assert.deepEqual(await health.json(), {app:'isp-golem-xiv', version:'fixture-version'});
  const states = new Set();
  for (const page of ['/seats', '/admin']) {
    const signIn = await worker.dispatchFetch(`${base}${page}`, {redirect: 'manual'});
    assert.equal(signIn.status, 302, `${page} without session redirects`);
    const location = new URL(signIn.headers.get('Location'));
    assert.equal(`${location.origin}${location.pathname}`, 'https://github.com/login/oauth/authorize');
    assert.equal(location.searchParams.get('client_id'), 'Iv23liEnfLEVCSS2aUdR');
    assert.equal(location.searchParams.get('redirect_uri'), 'https://isp-golem-xiv.isp-insoft-gmbh.workers.dev/auth/github/callback');
    const state = location.searchParams.get('state');
    assert.match(state, /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/);
    assert.equal(signIn.headers.get('Set-Cookie'), `golem_oauth_state=${state}${page === '/admin' ? '.admin' : ''}; Path=/auth/github; Max-Age=600; HttpOnly; Secure; SameSite=Lax`);
    assert.match(signIn.headers.get('Cache-Control'), /no-store/);
    states.add(state);
  }
  assert.equal(states.size, 2, 'every sign-in gets a fresh state');
  const index = `${base}/v1/repos/${repository}/golems`;
  assert.equal((await worker.dispatchFetch(index)).status, 401);
  assert.equal((await worker.dispatchFetch(index, {headers:{Authorization:'Bearer invalid-fixture-token'}})).status, 401);
  assert.equal((await worker.dispatchFetch(index, {headers:{Authorization:'Bearer redirect-fixture-token'}})).status, 403);
  const auth = {headers:{Authorization:'Bearer valid-fixture-token'}};
  let response = await worker.dispatchFetch(index, auth);
  assert.equal(response.status, 200);
  assert.match(response.headers.get('Cache-Control'), /no-store/);
  let golems = (await response.json()).golems;
  assert.deepEqual(golems.find(g => g.name === 'hello').errors, []);
  assert.ok(golems.find(g => g.name === 'broken').errors.length > 0);
  assert.ok(golems.find(g => g.name === 'stop').errors.length > 0);
  assert.equal(state.fullCommitReads,0,'head discovery must not download commit diffs');
  assert.ok(state.contentRefs.length > 0 && state.contentRefs.every(ref => ref === head),'contents are pinned to the reference SHA');
  for (const [branch,path] of [['release/next','release/next'],['release/v1%#','release/v1%25%23']]) {
    defaultBranch = branch;
    assert.equal((await worker.dispatchFetch(index,auth)).status,200,'nested default branch remains readable');
    assert.equal(state.headReads.at(-1),`/repos/${repository}/git/ref/heads/${path}`);
  }
  defaultBranch = 'trunk';
  for (const [reason,status,reference] of [
    ['missing reference',404,{}],
    ['missing SHA',200,{object:{type:'commit'}}],
    ['malformed SHA',200,{object:{type:'commit',sha:'not-a-sha'}}],
    ['non-commit object',200,{object:{type:'tag',sha:head}}],
    ['array response',200,[{object:{type:'commit',sha:head}}]],
    ['oversized reference',200,{object:{type:'commit',sha:head},padding:'x'.repeat(524288)}],
  ]) {
    headStatus = status; headReference = reference;
    assert.equal((await worker.dispatchFetch(index,auth)).status,502,reason);
  }
  headStatus = 200; headReference = undefined;
  files.set('late.md', '---\n---\nAdded after first query.');
  golems = (await (await worker.dispatchFetch(index, auth)).json()).golems;
  assert.ok(golems.some(g => g.name === 'late'));
  for (let index = 0; index < 21; index++) files.set(`limit-${index}.md`, '---\n---\nTask');
  assert.equal((await worker.dispatchFetch(index, auth)).status, 502);
  for (let index = 0; index < 21; index++) files.delete(`limit-${index}.md`);
  assert.equal((await worker.dispatchFetch(`${base}/v1/repos/isp-insoft-gmbh/absent/golems`, auth)).status, 404);
  const calls = state.calls;
  assert.equal((await deliver('malformed-id', payload(), true, true)).status, 400);
  assert.equal(state.calls, calls);
  assert.equal((await deliver('invalid-payload', {})).status, 400);
  assert.equal((await deliver('oversized-body', payload('member', 'x'.repeat(262144)))).status, 413);
  assert.equal((await deliver('invalid-signature', payload(), false)).status, 401);
  assert.equal(state.calls, calls);
  const bot = payload('isp-golem-xiv[bot]'); bot.sender.type = bot.comment.user.type = 'Bot';
  assert.equal((await deliver('app-origin', bot)).status, 200);
  assert.equal(state.calls, calls, 'App loop guard precedes all API calls');
  assert.equal((await deliver('later-mention', payload('member', 'Text\n@isp-golem-xiv hello'))).status, 200);
  await sleep(100);
  assert.equal(state.refs.size, 0, 'legacy noncommands never claim deliveries');
  assert.equal(state.dispatches.length, 0);
  installed = false;
  assert.equal((await deliver('not-installed', payload())).status, 202);
  await sleep(100);
  assert.equal(state.refs.size, 0, 'repository unavailable to the App never claims a delivery');
  installed = true;
  assert.equal((await deliver('non-member', payload('outsider'))).status, 202);
  await eventually(() => state.comments.some(body => body.startsWith('<!-- isp-golem-xiv kind=refused reason=not-member -->')), 'non-member refusal');
  assert.equal((await deliver('no-seat', payload('noseat'))).status, 202);
  await eventually(() => state.comments.some(body => body.startsWith('<!-- isp-golem-xiv kind=refused reason=no-seat -->') && body.includes('/seats')), 'no-seat refusal');
  assert.equal((await deliver('unknown', payload('member', '@isp-golem-xiv missing'))).status, 202);
  await eventually(() => state.comments.some(body => body.startsWith('<!-- isp-golem-xiv kind=refused reason=unknown-golem -->') && body.includes('hello')), 'unknown golem refusal');
  assert.equal(state.dispatches.length, 0);
  const refusalCount = state.comments.length;
  assert.equal((await deliver('bare-first-line', payload('member', '@isp-golem-xiv\nhello say this'))).status, 202);
  await eventually(() => state.comments.length > refusalCount, 'bare first line remains a bare mention');
  assert.ok(state.comments.at(-1).startsWith('<!-- isp-golem-xiv kind=refused reason=unknown-golem -->'), 'legacy v1 keeps its refusal');
  assert.equal(state.dispatches.length, 0);
  files.set('credential-task.md', credentialDefinition);
  await credentialMention('legacy-credential-mention');
  files.delete('credential-task.md');
  const deliveries = await Promise.all([deliver('duplicate', payload()), deliver('duplicate', payload())]);
  assert.ok(deliveries.every(response => response.status === 202));
  await eventually(() => state.reactions.some(reaction => reaction.content === 'rocket'), 'dispatch and rocket');
  await sleep(100);
  assert.equal(state.dispatches.length, 1);
  assert.equal(state.checks.length, 1);
  assert.equal(state.checks[0].head_sha, head);
  assert.equal(state.checks[0].name, 'golem/hello');
  const dispatched = state.dispatches[0];
  assert.equal(dispatched.ref, 'trunk');
  assert.equal(dispatched.inputs.repo, repository);
  assert.equal(dispatched.inputs.golem, 'hello');
  const request = JSON.parse(dispatched.inputs.request);
  assert.equal(request.delivery_id, deliveryId('duplicate'));
  assert.equal(request.instructions, 'say fixture\n\n  Keep this indentation.\r\n@isp-golem-xiv other\n');
  assert.equal(request.provider, 'anthropic');
  assert.equal(request.seat_login, 'member');
  assert.equal(request.check_run_id, 1);
  assert.equal(request.timeout_seconds, 1800);
  assert.equal(request.model, null);
  assert.equal(state.reactions.filter(reaction => reaction.content === 'rocket').length, 1);
  // A reused delivery ID with different signed bytes must never cause new side effects.
  assert.equal((await deliver('duplicate', payload('member', '@isp-golem-xiv hello changed'))).status, 202);
  await sleep(100);
  assert.equal(state.dispatches.length, 1);
  assert.equal(state.checks.length, 1);
  // Even an ambiguous dispatch response consumes the durable claim permanently.
  dispatchStatus = 503;
  assert.equal((await deliver('ambiguous', payload())).status, 202);
  await eventually(() => state.dispatches.length === 2, 'ambiguous dispatch attempt');
  assert.equal((await deliver('ambiguous', payload())).status, 202);
  await sleep(100);
  assert.equal(state.dispatches.length, 2);
  assert.equal(state.checks.length, 2);
  assert.equal(state.reactions.filter(reaction => reaction.content === 'rocket').length, 1);
  const legacyRefs = state.refs.size;
  await tick(Date.UTC(2026,10,5,10));
  assert.equal(state.refs.size, legacyRefs, 'absent rollout variable suppresses scheduling');
  protocol2 = true;
  dispatchStatus = 204;
  files.set('hello.md', '---\nbranch: golems/retained\nverify: cargo test\nowner: member\n---\nContinue retained branch.');
  const directDispatches = state.dispatches.length;
  await branchCloseCases();
  files.set('credential-task.md', credentialDefinition);
  await credentialMention('v2-credential-mention');
  files.delete('credential-task.md');
  assert.equal((await deliver('v2-mention',payload())).status,202);
  await eventually(() => state.queue.length === 1, 'v2 mention admission');
  assert.equal(state.dispatches.length,directDispatches,'v2 router never dispatches directly');
  assert.equal(state.queue[0].version,2);
  assert.equal(state.queue[0].branch,'golems/retained');
  assert.equal(state.queue[0].verify,'cargo test');
  assert.equal(state.queue[0].owner,'member');
  assert.equal(state.queue[0].trigger,'mention');
  assert.equal(state.queue[0].head_sha,head);
  assert.equal(state.queue[0].instructions,request.instructions);
  assert.equal(state.reactions.filter(reaction => reaction.content === 'rocket').length,1,'coordinator owns v2 rockets');
  // A golem whose harness does not work with the payer's seat at its provider runs there with pi.
  files.set('foreign.md', '---\nharness: codex\nprovider: anthropic\n---\nReply with one short greeting.');
  const queuedBeforeForeign = state.queue.length;
  assert.equal((await deliver('v2-fallback-mention', payload('member', '@isp-golem-xiv foreign'))).status, 202);
  await eventually(() => state.queue.length === queuedBeforeForeign + 1, 'fallback mention admission');
  const foreign = state.queue.at(-1);
  assert.equal(foreign.golem, 'foreign');
  assert.equal(foreign.seat_login, 'member');
  assert.equal(foreign.provider, 'anthropic');
  assert.equal(foreign.harness, 'pi');
  assert.equal(foreign.model, null);
  assert.equal(foreign.fallback, 'asked for anthropic/codex, used anthropic/pi with its default model, because codex does not work with anthropic');
  const foreignCheck = state.checks.at(-1);
  assert.equal(foreignCheck.name, 'golem/foreign');
  assert.match(foreignCheck.output.summary, /^seat: member\/anthropic\nharness: pi\nmodel: default$/m);
  assert.match(foreignCheck.output.summary, /^fallback: asked for anthropic\/codex, used anthropic\/pi with its default model, because codex does not work with anthropic$/m, 'queued check names the fallback');
  const refusedBeforeForeign = state.comments.length;
  assert.equal((await deliver('v2-fallback-no-seat', payload('noseat', '@isp-golem-xiv foreign'))).status, 202);
  await eventually(() => state.comments.length > refusedBeforeForeign, 'seatless fallback refusal');
  assert.ok(state.comments.at(-1).startsWith('<!-- isp-golem-xiv kind=refused reason=no-seat -->'), 'a payer without any seat is still refused');
  assert.equal(state.queue.length, queuedBeforeForeign + 1, 'seatless mention never enqueues');
  files.delete('foreign.md');
  const queuedBeforeHelp = state.queue.length;
  const helpCount = state.comments.length;
  assert.equal((await deliver('v2-bare-help', payload('member', '@isp-golem-xiv\nanything'))).status, 202);
  await eventually(() => state.comments.length > helpCount, 'v2 bare mention answers help');
  const help = state.comments.at(-1);
  assert.ok(help.startsWith('<!-- isp-golem-xiv kind=help -->'), 'bare mention answers help');
  assert.match(help, /^- `hello`: seat `member\/anthropic`, harness `claude`, model `default`$/m);
  assert.ok(help.includes('Your seats: `anthropic`.') && help.includes('/seats'));
  const seatCount = state.comments.length;
  assert.equal((await deliver('v2-seat-command', payload('member', '@isp-golem-xiv seat'))).status, 202);
  await eventually(() => state.comments.length > seatCount, 'seat command answers');
  const seatReply = state.comments.at(-1);
  assert.ok(seatReply.startsWith('<!-- isp-golem-xiv kind=seat -->\n@member, your seats: `anthropic`.'), 'seat reply names only the asker');
  assert.ok(seatReply.includes('https://isp-golem-xiv.isp-insoft-gmbh.workers.dev/seats'));
  assert.equal(state.queue.length, queuedBeforeHelp, 'help and seat never enqueue');
  assert.equal(state.dispatches.length, directDispatches, 'help and seat never dispatch');
  const pullEvent = {action:'opened', sender:{id:42,login:'member',type:'User'}, repository:{id:99,full_name:repository}, installation:{id:153964219}, pull_request:{number:7}};
  const validations = () => state.checks.filter(check => check.name === 'golems/validate');
  state.pullFiles = [{filename:'README.md'}];
  assert.equal((await deliver('v2-pr-unrelated', pullEvent, true, false, 'pull_request')).status, 200);
  await sleep(300);
  assert.equal(validations().length, 0, 'pull requests not touching .golems/ get no validation check');
  state.pullFiles = [{filename:'docs/x.md'}, {filename:'.golems/broken.md'}];
  assert.equal((await deliver('v2-pr-golems', pullEvent, true, false, 'pull_request')).status, 200);
  await eventually(() => validations().length === 1, 'validation check on .golems/ change');
  const validation = validations()[0];
  assert.equal(validation.head_sha, 'c'.repeat(40), 'validated at the pull request head');
  assert.equal(validation.status, 'completed');
  assert.equal(validation.conclusion, 'failure');
  assert.match(validation.output.summary, /^- `broken`: .*schedule/m);
  assert.match(validation.output.summary, /^- `hello`: valid$/m);
  assert.match(validation.output.summary, /^- `stop`: /m);
  state.pullFiles = ['security.md', ...authoringFiles].map(name => ({filename:`.golems/${name}`}));
  const beforeAuthoringReads = state.definitionReads.length;
  const savedBroken = files.get('broken.md'), savedStop = files.get('stop.md');
  files.delete('broken.md'); files.delete('stop.md');
  for (const filename of authoringFiles) files.set(filename, 'Repository guidance, not a golem.');
  files.set('security.md', '---\ntimeout: 10m\n---\nReview dependency advisories and report affected versions without changing files.');
  files.set('security-notes.md', '---\n---\nSummarize dependency update notes.');
  assert.equal((await deliver('v2-pr-valid', {...pullEvent, action:'synchronize'}, true, false, 'pull_request')).status, 200);
  await eventually(() => validations().length === 2, 'validation check on synchronize');
  assert.equal(validations()[1].conclusion, 'success');
  assert.match(validations()[1].output.summary, /^- `security`: valid$/m);
  assert.doesNotMatch(validations()[1].output.summary, /copilot-instructions|AGENTS|SECURITY/);
  const compatibilityIndex = () => worker.dispatchFetch(`${base}/v1/repos/${repository}/golems`, auth);
  files.set('Security.md', '---\n---\nMixed-case file is not an alias.');
  assert.deepEqual((await (await compatibilityIndex()).json()).golems.map(g => [g.name, g.errors.length === 0]),
    [['Security', false], ['hello', true], ['late', true], ['security', true], ['security-notes', true]]);
  files.delete('Security.md');
  // Valid-looking reserved content must still be refused, not merely fail YAML validation.
  files.set('copilot-instructions.md', '---\n---\nThis reserved file must not run.');
  const beforeReserved = state.queue.length;
  const beforeReservedReply = state.comments.length;
  assert.equal((await deliver('v2-reserved-name', payload('member', '@isp-golem-xiv copilot-instructions'))).status, 202);
  await eventually(() => state.comments.length > beforeReservedReply, 'reserved name refused');
  assert.match(state.comments.at(-1), /kind=refused reason=unknown-golem/);
  assert.equal(state.queue.length, beforeReserved);
  assert.equal((await deliver('v2-security-name', payload('member', '@isp-golem-xiv security'))).status, 202);
  await eventually(() => state.queue.some(r => r.golem === 'security'), 'lowercase security golem admitted');
  assert.equal(state.queue.at(-1).timeout_seconds, 600);
  assert.deepEqual(state.definitionReads.slice(beforeAuthoringReads).filter(name => authoringFiles.includes(name)), []);
  const padding = Array.from({length:100-files.size}, (_, i) => `note-${i}.txt`);
  for (const name of padding) files.set(name, 'Not a definition.');
  assert.equal((await compatibilityIndex()).status, 200, '100 directory entries are allowed');
  files.set('overflow.txt', 'Not a definition.');
  assert.equal((await compatibilityIndex()).status, 502, '101 directory entries fail even when most are not definitions');
  for (const name of [...padding, 'overflow.txt', ...authoringFiles, 'security.md', 'security-notes.md']) files.delete(name);
  files.set('broken.md', savedBroken); files.set('stop.md', savedStop);
  // Onboarding is an explicit write action, never a push/install side effect.
  const o = state.onboard;
  const push = {sender:{id:42,login:'member',type:'User'}, repository:{id:150, full_name:onboardRepo}, installation:{id:153964219}};
  assert.equal((await deliver('v2-onboard-push', push, true, false, 'push')).status, 200);
  assert.equal((await deliver('v2-onboard-install', {...push,action:'created'}, true, false, 'installation')).status, 200);
  await sleep(300);
  assert.equal(o.pulls.length,0,'push/install never create starter PRs');
  assert.equal(o.branches.length,0);
  assert.equal(o.writes.length,0);
  assert.equal(state.refs.has('refs/tags/golem-onboarding/150'),false);
  const previewOnboarding = () => worker.dispatchFetch(`${base}/v1/admin/onboarding/preview?repository=${encodeURIComponent(onboardRepo)}`, {headers:{Authorization:'Bearer valid-fixture-token'}});
  state.readOnlyPreview = true;
  state.previewWrites = [];
  let starterPreview;
  try {
    o.permission = 'read';
    assert.equal((await previewOnboarding()).status, 403);
    o.permission = 'write';
    const response = await previewOnboarding();
    assert.equal(response.status, 200);
    starterPreview = await response.json();
    assert.equal(starterPreview.pull.base, 'trunk');
    assert.match(starterPreview.pull.body, /`mise\.toml`/);
    assert.match(starterPreview.pull.body, /`@isp-golem-xiv seat`/);
    assert.equal(starterPreview.files.length, 3);
    assert.deepEqual(state.previewWrites, []);
  } finally { state.readOnlyPreview = false; }
  const requestOnboarding = (headers = {Authorization:'Bearer valid-fixture-token'}, body = {repository:onboardRepo}) => worker.dispatchFetch(`${base}/v1/admin/onboarding`,{method:'POST',headers:{'Content-Type':'application/json',...headers},body:JSON.stringify(body)});
  assert.equal((await requestOnboarding({})).status,401);
  assert.equal((await requestOnboarding({Authorization:'Bearer invalid-token'})).status,403);
  assert.equal((await requestOnboarding(undefined,{repository:'other-org/repo'})).status,400);
  assert.equal((await requestOnboarding(undefined,{repository:onboardRepo,extra:true})).status,400);
  for(const type of ['text/plain','application/jsonx']) assert.equal((await requestOnboarding({Authorization:'Bearer valid-fixture-token','Content-Type':type})).status,415);
  assert.equal((await requestOnboarding(undefined,{repository:'x'.repeat(600)})).status,413);
  // A historical (possibly unsolicited) starter has two files and no durable claim.
  o.pulls.push({title:'Enable golems', head:'golems/enable', base:'trunk'});
  const historicUrl = `https://github.com/${onboardRepo}/pull/1`;
  for (const state of ['open', 'closed']) {
    o.pullState = state;
    assert.deepEqual(await (await previewOnboarding()).json(), {existing:historicUrl});
    assert.deepEqual(await (await requestOnboarding()).json(), {url:historicUrl,created:false});
    assert.equal(o.pullState, state);
  }
  assert.equal(o.pulls.length, 1);
  assert.deepEqual(o.writes, []);
  assert.deepEqual(o.branches, []);
  assert.equal(state.refs.has('refs/tags/golem-onboarding/150'), false);
  o.pulls.pop(); o.pullState = null;
  o.permission='read';
  assert.equal((await requestOnboarding()).status,403,'read/triage access cannot request repository writes');
  o.permission='admin'; o.archived=true;
  assert.equal((await requestOnboarding()).status,409);
  o.archived=false; o.golems=new Map();
  assert.equal((await requestOnboarding()).status,409,'existing even empty directory is not overwritten');
  o.golems=null; o.permission='write'; o.rejectClaim=true;
  assert.equal((await requestOnboarding()).status,502,'unrelated 422 is not accepted as an existing claim');
  o.rejectClaim=false;
  state.refs.set('refs/tags/golem-onboarding/150',head);
  assert.equal((await requestOnboarding()).status,409,'claimed but absent PR is incomplete, not success');
  state.refs.delete('refs/tags/golem-onboarding/150');
  o.branchStatus=422;
  assert.equal((await requestOnboarding()).status,502,'branch collision is never overwritten');
  o.branchStatus=null;
  assert.equal((await requestOnboarding()).status,409,'partial failure is not automatically resumed');
  assert.equal(o.branches.length,0); assert.equal(o.writes.length,0); assert.equal(o.pulls.length,0);
  state.refs.delete('refs/tags/golem-onboarding/150');
  const concurrent = await Promise.all([requestOnboarding({Authorization:'Bearer valid-fixture-token','Content-Type':'application/json; charset=utf-8'}),requestOnboarding()]);
  assert.equal(concurrent.filter(response=>response.status===201).length,1);
  assert.ok(concurrent.every(response=>[200,201,409].includes(response.status)));
  const created = await concurrent.find(response=>response.status===201).json();
  assert.deepEqual(created,{url:`https://github.com/${onboardRepo}/pull/1`,created:true});
  assert.equal(o.pulls.length,1);
  const repeated = await requestOnboarding({Authorization:'Bearer valid-fixture-token','Content-Type':'Application/JSON; charset=UTF-8'});
  assert.equal(repeated.status,200);
  assert.deepEqual(await repeated.json(),{url:created.url,created:false});
  o.pullState='closed';
  assert.equal((await requestOnboarding()).status,200);
  assert.equal(o.pullState,'closed','request never reopens a closed starter PR');
  assert.equal(o.pulls.length,1);
  o.pullState='open'; // Human reopen, followed by the merge fixture below.
  o.pullAuthor='unrelated-human';
  assert.equal((await requestOnboarding()).status,502,'fixed branch alone does not authenticate a PR');
  o.pullAuthor=null;
  assert.deepEqual(o.pulls[0], starterPreview.pull);
  assert.deepEqual(Object.fromEntries(o.writes.map(file => [file.path, file.content])), Object.fromEntries(starterPreview.files));
  assert.deepEqual(o.pulls[0].title, 'Enable golems');
  assert.equal(o.pulls[0].head, 'golems/enable');
  assert.equal(o.pulls[0].base, 'trunk');
  assert.match(o.pulls[0].body, /`mise\.toml`/);
  assert.match(o.pulls[0].body, /`@isp-golem-xiv seat`/);
  assert.deepEqual(o.branches, [{ref:'refs/heads/golems/enable', sha:head}]);
  assert.deepEqual(o.writes.map(w => w.path).sort(), ['.golems/AGENTS.md', '.golems/_golems.md', '.golems/hello.md']);
  assert.match(o.writes.find(w => w.path === '.golems/AGENTS.md').content, /https:\/\/isp-insoft-gmbh\.github\.io\/isp-golem-xiv\/llms\.txt/);
  assert.ok(o.writes.every(w => w.branch === 'golems/enable'), 'files only on the onboarding branch');
  assert.equal(o.writes.find(w => w.path === '.golems/_golems.md').content.trim(), 'You are a golem working unattended in this repository.');
  assert.ok(state.refs.has('refs/tags/golem-onboarding/150'), 'durable once-per-repository claim');
  assert.equal((await deliver('v2-onboard-again', push, true, false, 'push')).status, 200);
  await sleep(300);
  assert.equal(o.pulls.length, 1, 'onboarding opens at most once');
  o.golems = new Map(o.writes.map(w => [w.path.split('/').at(-1), w.content]));
  assert.equal((await deliver('v2-onboard-merged', push, true, false, 'push')).status, 200);
  await eventually(() => o.issues.length === 1 && o.pins.length === 1, 'dashboard created and pinned');
  const board = o.issues[0];
  assert.equal(board.title, 'Golems');
  assert.equal(o.pins[0], board.node_id);
  for (const heading of ['Golems', 'Disabled', 'Talk to golems', 'Seats']) assert.match(board.body, new RegExp(`^## ${heading}$`, 'm'));
  assert.match(board.body, /^- \[ \] Run `hello`.*\n  · Look around this repository/m);
  assert.deepEqual([...board.body.matchAll(/^- \[ \] Run `([^`]+)`/gm)].map(match => match[1]), ['hello']);
  assert.doesNotMatch(board.body, /AGENTS|_golems\.md/);
  assert.match(board.body, /^- @member: `anthropic`$/m);
  assert.match(board.body, /^- GONE_PERSON: `openai-codex`$/m, 'seats of people who left are reported');
  assert.ok(!board.body.includes('APP_PRIVATE_KEY'), 'non-seat secret names never shown');
  o.golems.set('broken.md', '---\nschedule: someday\n---\nInvalid on purpose.');
  assert.equal((await deliver('v2-onboard-invalid', push, true, false, 'push')).status, 200);
  await eventually(() => o.patches === 1, 'dashboard updated after .golems/ change');
  assert.match(o.issues[0].body, /## Disabled\n\n- `broken`: .*schedule/);
  assert.equal(o.issues.length, 1, 'dashboard updated, never duplicated');
  assert.equal(o.pins.length, 1);
  assert.equal((await deliver('v2-onboard-unchanged', push, true, false, 'push')).status, 200);
  await sleep(300);
  assert.equal(o.patches, 1, 'unchanged dashboard is not rewritten');
  const queuedBeforeStop = state.queue.length;
  assert.equal((await deliver('v2-stop',payload('member','@isp-golem-xiv stop'))).status,202);
  await eventually(() => state.internal.some(body => body.action === 'stop'), 'thread stop handoff');
  assert.deepEqual(state.internal.find(body => body.action === 'stop'),{action:'stop',repository,issue_number:1});
  assert.equal(state.queue.length,queuedBeforeStop,'stop never enqueues or prematurely releases');
  const queueEndpoint = `${base}/internal/queue`;
  async function callback(value, key = privateKey, suffix = '') {
    const body = JSON.stringify(value) + suffix;
    const signature = createHmac('sha256',key.replaceAll('\r\n','\n').trim()).update(body).digest('hex');
    return worker.dispatchFetch(queueEndpoint,{method:'POST',body,headers:{'X-Golem-Signature-256':`sha256=${signature}`}});
  }
  const binding = {action:'bind',request_id:deliveryId('v2-mention'),generation:deliveryId('generation'),run_id:123,attempt:1,timestamp_ms:Date.now()};
  const beforeInternal = state.internal.length;
  assert.equal((await callback(binding,'wrong-fixture-key')).status,401);
  assert.equal((await callback({...binding,timestamp_ms:Date.now()-60_001})).status,401);
  assert.equal((await callback({...binding,action:'stop'})).status,401);
  assert.equal(state.internal.length,beforeInternal,'bad native auth never reaches DO');
  assert.equal((await callback(binding,privateKey.replaceAll('\n','\r\n'),'\n')).status,200);
  assert.deepEqual(state.internal.at(-1),binding,'valid native payload forwarded intact');
  assert.equal((await callback({...binding,action:'complete'})).status,401);
  assert.equal((await callback({...binding,action:'complete',containers_destroyed:true,publication_complete:true})).status,200);
  // A retry request still needs both attestations; the coordinator validates its shape and grants it once.
  const retried = {...binding,action:'complete',containers_destroyed:true,publication_complete:true,retry:{class:'quota',resume_at:1794906000},timestamp_ms:Date.now()};
  assert.equal((await callback({...retried,containers_destroyed:false})).status,401);
  for (let replay = 0; replay < 2; replay++) {
    assert.equal((await callback(retried)).status,200);
    assert.deepEqual(state.internal.at(-1),retried,'retry request and its exact replay forwarded intact');
  }
  const appCalls = state.calls;
  assert.equal((await deliver('v2-app-event', {...payload('isp-golem-xiv[bot]'),action:'opened'},true,false,'issues')).status,200);
  assert.equal(state.calls,appCalls,'v2 App event protection precedes rollout metadata');
  files.clear();
  files.set('event.md','---\ntriggers: [issues.opened]\nowner: member\n---\nRespond to issue event.');
  const event = {action:'opened',sender:{id:49699333,login:'dependabot[bot]',type:'Bot'},repository:{id:99,full_name:repository},installation:{id:153964219},issue:{number:1}};
  state.rejectNextEnqueue = 1;
  const botBefore = state.queue.length;
  assert.equal((await deliver('v2-bot',event,true,false,'issues')).status,200);
  await eventually(() => state.rejectedAdmission,'coordinator capacity rejection');
  assert.equal(state.queue.length,botBefore,'rejected admission is not dispatched');
  const retainedCheck = state.rejectedAdmission.check_run_id;
  // Failure of the very first scheduler PUT must neither poison initialization
  // nor prevent independently retained event work from progressing this tick.
  state.failInitialDocument = cursorPath;
  await tick(Date.UTC(2026,10,5,10));
  assert.equal(state.failedInitialDocument,cursorPath);
  assert.ok(!state.documents.has(cursorPath));
  assert.equal(state.queue.length,botBefore+1,'event continuation progresses despite scheduler initialization failure');
  assert.equal(state.queue.at(-1).check_run_id,retainedCheck,'capacity retry reuses durable prepared check');
  await worker.dispose(); worker = createWorker();
  await tick(Date.UTC(2026,10,5,10,1));
  assert.ok(state.documents.has(cursorPath),'scheduler initialization recovers after restart');
  await eventually(() => state.queue.length === botBefore+1,'other bot owner admission');
  assert.equal(state.queue.at(-1).seat_login,'member');
  assert.equal(state.queue.at(-1).trigger,'event');
  assert.equal(state.queue.at(-1).comment_id,null);
  assert.equal(state.queue.at(-1).actor_login,'dependabot[bot]');
  const fallback = {...event,sender:{id:43,login:'noseat',type:'User'}};
  assert.equal((await deliver('v2-fallback',fallback,true,false,'issues')).status,200);
  const ownerFallbackId = deliveryId(`event-v2/${deliveryId('v2-fallback')}/event`);
  const ownerFallback = () => state.queue.find(req => req.delivery_id === ownerFallbackId);
  await eventually(ownerFallback,'member without seat falls back to owner');
  assert.equal(ownerFallback().seat_login,'member');
  // Twenty matching definitions exceed a single Worker batch. Persist, restart,
  // then prove every definition gets exactly one admission rather than disappearing.
  await sleep(100);
  files.clear();
  for(let i=0;i<20;i++) files.set(`event-${String(i).padStart(2,'0')}.md`,'---\ntriggers: [issues.opened]\nowner: member\n---\nEvent task.');
  const batchSource = deliveryId('v2-twenty-events');
  const batchPath = `/repos/${ops}/contents/events-v2/${batchSource}.json`;
  const batchIds = new Set([...files.keys()].map(name => deliveryId(`event-v2/${batchSource}/${name.slice(0,-3)}`)));
  const batchAdmissions = () => state.queue.filter(req => batchIds.has(req.delivery_id));
  await deliver('v2-twenty-events',event,true,false,'issues');
  await eventually(() => state.documents.has(batchPath),'durable bounded event batch');
  await sleep(100);
  await worker.dispose(); worker = createWorker();
  const start = Date.UTC(2026,10,5,12);
  // Earlier retained deliveries may advance during these ticks; count this source only.
  for(let i=0;i<30 && (batchAdmissions().length < 20 || state.documents.has(batchPath));i++) await tick(start+i*60_000);
  const admitted = batchAdmissions();
  assert.equal(admitted.length,20,'all twenty matching events resume');
  assert.ok(!state.documents.has(batchPath),'the completed batch retires before the next scenario');
  assert.equal(new Set(admitted.map(req => req.golem)).size,20);
  assert.equal(new Set(admitted.map(req => req.delivery_id)).size,20);
  await deliver('v2-twenty-events',event,true,false,'issues'); await sleep(100);
  assert.equal(batchAdmissions().length,20,'redelivery cannot duplicate continuation');
  // Continuation must re-read current default SHA and definitions: deleted or
  // no-longer-matching golems cannot consume a seat; remaining work still runs.
  const beforeChangedConfig = state.queue.length;
  await deliver('v2-changed-config',event,true,false,'issues');
  const changedPath = `/repos/${ops}/contents/events-v2/${deliveryId('v2-changed-config')}.json`;
  await eventually(() => state.documents.has(changedPath),'fresh-config continuation retained');
  await sleep(100);
  files.delete('event-00.md');
  files.set('event-01.md','---\ntriggers: [issues.closed]\nowner: member\n---\nNo longer matches.');
  head = 'b'.repeat(40);
  await worker.dispose(); worker = createWorker();
  for(let i=30;i<60 && state.documents.has(changedPath);i++) await tick(start+i*60_000);
  assert.ok(!state.documents.has(changedPath),'changed-config continuation finishes');
  const changed = state.queue.slice(beforeChangedConfig);
  assert.equal(changed.length,18,JSON.stringify(changed.map(req => ({golem:req.golem,trigger:req.trigger,head:req.head_sha,delivery:req.delivery_id}))));
  assert.ok(changed.every(req => req.golem !== 'event-00' && req.golem !== 'event-01' && req.head_sha === head));
  // Index admission followed by initial cursor PUT failure is recoverable from
  // immutable source; it must not strand subsequent deliveries behind its head.
  const failureId = deliveryId('v2-journal-failure');
  const nextId = deliveryId('v2-after-journal-failure');
  const failurePath = `/repos/${ops}/contents/events-v2/${failureId}.json`;
  const nextPath = `/repos/${ops}/contents/events-v2/${nextId}.json`;
  state.failInitialDocument = failurePath;
  const beforeRecovery = state.queue.length;
  await deliver('v2-journal-failure',event,true,false,'issues');
  await eventually(() => state.failedInitialDocument === failurePath,'injected initial journal failure after index insertion');
  assert.ok(!state.documents.has(failurePath));
  await deliver('v2-after-journal-failure',event,true,false,'issues');
  await eventually(() => state.documents.has(nextPath),'later delivery continuation admitted');
  await sleep(100);
  await worker.dispose(); worker = createWorker();
  await tick(start+60*60_000);
  assert.ok(state.documents.has(failurePath),`stranded head reconstructed from immutable private source; index=${JSON.stringify([...state.documents].filter(([path]) => path.endsWith('events-v2.json')).map(([,value]) => JSON.parse(Buffer.from(value.content,'base64'))))}`);
  for(let i=61;i<110 && (state.documents.has(failurePath) || state.documents.has(nextPath));i++) await tick(start+i*60_000);
  assert.ok(!state.documents.has(failurePath) && !state.documents.has(nextPath),'both continuations retire');
  assert.equal(state.queue.length,beforeRecovery+36);
  const laterIds = new Set([...files.keys()].filter(name => name !== 'event-01.md').map(name => deliveryId(`event-v2/${nextId}/${name.slice(0,-3)}`)));
  assert.equal(state.queue.slice(beforeRecovery).filter(req => laterIds.has(req.delivery_id)).length,18,'later delivery progresses after restart');
  // Daily cursor survives Worker restart and installation page reordering.
  files.clear();
  for(const name of ['alpha','zeta']) files.set(`${name}.md`,'---\nschedule: daily\nowner: member\n---\nScheduled task.');
  // Twenty definitions remain discoverable with a reserved file present.
  files.set('AGENTS.md', 'Authoring notes.');
  for (let i=0;i<17;i++) files.set(`zz-manual-${i}.md`, '---\n---\nManual task.');
  files.set('zz-with-profile.md', credentialDefinition);
  repositoryFiles.set(repository2,new Map([['beta.md','---\nschedule: daily\nowner: member\n---\nSecond repo task.']]));
  installation = [metadata(repository),metadata(repository2)];
  const day = Date.UTC(2026,10,6,12);
  const scheduledBefore = state.queue.filter(req => req.trigger === 'schedule').length;
  const beforeInvalidPage = cursor();
  for (const invalid of [[metadata(repository),metadata(repository2)], [{id:0,full_name:repository}], [{id:99}]]) {
    state.installationPage = invalid;
    await tick(day);
    assert.deepEqual(cursor(),beforeInvalidPage,'invalid installation page cannot advance durable work');
  }
  delete state.installationPage;
  await tick(day);
  assert.equal(cursor().selected.repository,repository);
  assert.equal(cursor().selected.golem,'alpha');
  assert.equal(cursor().selected.minute,day/60_000+1);
  installation.reverse();
  await worker.dispose(); worker = createWorker();
  state.rejectNextEnqueue = 1;
  const beforeScheduledAdmission = state.queue.length;
  const beforeScheduledChecks = state.checks.length;
  await tick(day+60_000);
  const rejectedSchedule = structuredClone(state.rejectedAdmission);
  assert.equal(rejectedSchedule.trigger,'schedule');
  assert.equal(state.queue.length,beforeScheduledAdmission,'scheduled capacity rejection cannot consume occurrence');
  assert.ok(state.refs.has(`refs/tags/golem-delivery/${rejectedSchedule.delivery_id}`),'daily claim succeeded before admission rejection');
  await worker.dispose(); worker = createWorker();
  await tick(day+2*60_000);
  assert.equal(state.queue.length,beforeScheduledAdmission+1,'claimed scheduled occurrence retries after restart and original minute');
  assert.deepEqual(state.queue.at(-1),rejectedSchedule,'scheduled retry preserves exact payload, occurrence ID and check ID');
  assert.equal(state.checks.length,beforeScheduledChecks+1,'scheduled retry never recreates check');
  await tick(day+2*60_000);
  assert.equal(state.queue.filter(req => req.delivery_id === rejectedSchedule.delivery_id).length,1,'scheduled admission occurs exactly once');
  assert.equal(state.queue.at(-1).repository,repository);
  assert.equal(state.queue.at(-1).golem,'alpha','selected occurrence cannot move with installation page');
  for(let i=3;i<40 && !cursor().done;i++) await tick(day+i*60_000);
  const scheduled = state.queue.filter(req => req.trigger === 'schedule').slice(scheduledBefore);
  assert.equal(scheduled.length,3,'reordered installation does not skip remaining eligible definitions');
  assert.deepEqual(new Set(scheduled.map(req => `${req.repository}/${req.golem}`)),new Set([`${repository}/alpha`,`${repository}/zeta`,`${repository2}/beta`]));
  assert.ok(scheduled.every(req => req.seat_login === 'member' && req.actor_login === null && req.comment_id === null && req.head_sha === head));
  assert.equal(new Set(scheduled.map(req => req.delivery_id)).size,3,'one persistent claim per repository/golem/day');
  assert.equal(state.dispatches.length,directDispatches,'all v2 dispatch ownership remains outside Rust');
  const oldScheduleIds = scheduled.map(req => req.delivery_id);
  const attemptsBeforeSweep = new Map(oldScheduleIds.map(id => [id,state.enqueueAttempts.filter(req => req.delivery_id === id).length]));
  assert.equal(cursor().done,true,'daily scan converges before repository is added');
  const checksBeforeLate = state.checks.length;
  repositoryFiles.set(repository3,new Map([['late.md','---\nschedule: daily\nowner: member\n---\nLate repository task.']]));
  installation.push(metadata(repository3));
  await worker.dispose(); worker = createWorker();
  for(let i=40;i<100 && !state.queue.some(req => req.repository === repository3 && req.trigger === 'schedule');i++) await tick(day+i*60_000);
  const late = state.queue.filter(req => req.repository === repository3 && req.trigger === 'schedule');
  assert.equal(late.length,1,'repository added after completed scan is admitted on same UTC day');
  assert.equal(late[0].golem,'late');
  assert.equal(late[0].seat_login,'member');
  assert.equal(state.checks.length,checksBeforeLate+1,'late occurrence is prepared once');
  const quietReads = state.eventIndexReads;
  for(let i=100;i<110;i++) await tick(day+i*60_000);
  assert.equal(state.eventIndexReads-quietReads,10,'quiet cron checks the event index once per tick');
  assert.equal(state.queue.filter(req => req.repository === repository3 && req.trigger === 'schedule').length,1,'late occurrence admitted once');
  assert.equal(state.enqueueAttempts.filter(req => req.delivery_id === late[0].delivery_id).length,1,'late occurrence has exactly one raw admission attempt');
  assert.ok(oldScheduleIds.every(id => state.enqueueAttempts.filter(req => req.delivery_id === id).length === attemptsBeforeSweep.get(id)),'rescan never retries completed daily occurrences, including previously retried admissions');
  assert.ok(oldScheduleIds.every(id => state.queue.filter(req => req.delivery_id === id).length === 1),'completed occurrences are not readmitted');
  assert.equal(state.checks.length,checksBeforeLate+1,'completed occurrences are not prepared again');
  // A schedule selected while ordinary cannot start after opting into credentials.
  const cursorBeforeOptIn = cursor();
  const changedMinute = day/60_000+110;
  cursorBeforeOptIn.selected = {
    repository, repository_id:99, golem:'alpha', definition_sha:'b'.repeat(40), minute:changedMinute,
  };
  state.documents.get(cursorPath).content = Buffer.from(JSON.stringify(cursorBeforeOptIn)).toString('base64');
  files.set('alpha.md', credentialDefinition);
  const beforeOptIn = [state.enqueueAttempts.length, state.checks.length, state.secretReads.length];
  await tick(changedMinute*60_000);
  assert.equal(cursor().selected, null);
  assert.equal(cursor().after, 'alpha');
  assert.deepEqual([state.enqueueAttempts.length, state.checks.length, state.secretReads.length], beforeOptIn);
  // A scheduler selection persisted before the rename rule must advance without a file fetch.
  const cursorBeforeRename = cursor();
  const renameMinute = day/60_000+111;
  cursorBeforeRename.selected = {
    repository, repository_id:99, golem:'copilot-instructions', definition_sha:head, minute:renameMinute,
  };
  state.documents.get(cursorPath).content = Buffer.from(JSON.stringify(cursorBeforeRename)).toString('base64');
  files.set('copilot-instructions.md', '---\nschedule: daily\nowner: member\n---\nPreviously eligible task.');
  const beforeRenamedReads = state.definitionReads.length;
  const beforeRenamedChecks = state.checks.length;
  await tick(renameMinute*60_000);
  assert.equal(cursor().selected, null);
  assert.equal(cursor().after, 'copilot-instructions');
  assert.ok(!state.definitionReads.slice(beforeRenamedReads).includes('copilot-instructions.md'));
  assert.equal(state.checks.length, beforeRenamedChecks);
  // v2 mention admission rejection must not strand valid mention; restart retries exact check/request.
  state.rejectNextEnqueue = 1;
  const mentionDeliveryId = deliveryId('v2-mention-reject');
  const mentionPath = `/repos/${ops}/contents/events-v2/${mentionDeliveryId}.json`;
  state.rejectedAdmission = undefined;
  files.clear();
  files.set('hello.md','---\n---\nRead the private fixture repository.');
  const mentionBefore = state.queue.length;
  const mentionRockets = state.reactions.filter(r => r.content === 'rocket').length;
  assert.equal((await deliver('v2-mention-reject',payload())).status,202);
  await eventually(() => state.rejectedAdmission?.delivery_id === mentionDeliveryId,'mention admission rejected after durable preparation');
  assert.ok(state.documents.has(mentionPath),'mention EventWork persisted before admission');
  assert.equal(state.reactions.filter(r => r.content === 'rocket').length,mentionRockets,'rejected mention receives no premature rocket');
  assert.equal(state.queue.length,mentionBefore,'rejected admission not dispatched');
  // After restart, the exact same check/request is retried exactly once via event_tick.
  await worker.dispose(); worker = createWorker();
  state.rejectNextEnqueue = 0;
  await tick(Date.UTC(2026,10,7,12));
  const admittedMention = state.queue.find(req => req.delivery_id === mentionDeliveryId);
  assert.ok(admittedMention,'restarted mention admits');
  assert.equal(admittedMention.trigger,'mention');
  assert.equal(admittedMention.seat_login,'member');
  assert.equal(state.queue.filter(req => req.delivery_id === mentionDeliveryId).length,1,'restarted mention admits exactly once');
  // A seat paused for provider quota refuses the mention at admission, answered like any refusal.
  const beforePaused = state.comments.length;
  state.pauseNextEnqueue = '2030-01-01T12:00Z';
  assert.equal((await deliver('v2-mention-paused',payload())).status,202);
  await eventually(() => state.comments.length > beforePaused,'paused seat refusal');
  assert.equal(state.comments.at(-1),'<!-- isp-golem-xiv kind=refused reason=seat-paused -->\nYour seat is paused until 2030-01-01 12:00 UTC because its provider quota is used up. Start the golem again after that.');
  await eventually(() => !state.documents.has(`/repos/${ops}/contents/events-v2/${deliveryId('v2-mention-paused')}.json`),'refused mention retires its event work');
  // Branch-level write races retry in the webhook itself; no cron recovery is needed.
  state.branchConflicts = 2;
  const racedId = deliveryId('v2-mention-branch-race');
  assert.equal((await deliver('v2-mention-branch-race',payload())).status,202);
  await eventually(() => state.queue.some(req => req.delivery_id === racedId),'branch race retried within the webhook');
  assert.equal(state.branchConflicts,0);
  assert.equal(state.queue.filter(req => req.delivery_id === racedId).length,1,'retried write admits exactly once');
  files.clear();
  files.set('echo.md','---\ntriggers: [issue_comment.created]\nowner: member\n---\nQuote the triggering comment.');
  await eventually(() => [mentionDeliveryId, racedId].every(id => !state.documents.has(`/repos/${ops}/contents/events-v2/${id}.json`) && !state.refs.has(`refs/tags/golem-event/${id}`)),'previous mentions fully retire before side-effect snapshot');
  const apiBeforeContextRejection = state.calls;
  const refsBeforeContextRejection = state.refs.size;
  const documentsBeforeContextRejection = state.documents.size;
  const checksBeforeContextRejection = state.checks.length;
  assert.equal((await deliver('v2-oversized-context',payload('member','x'.repeat(16384)))).status,413);
  assert.equal(state.calls,apiBeforeContextRejection,'complete context bound checked before external calls');
  assert.equal(state.refs.size,refsBeforeContextRejection,'invalid context never creates durable source');
  assert.equal(state.documents.size,documentsBeforeContextRejection,'invalid context never enters event index/journal');
  assert.equal(state.checks.length,checksBeforeContextRejection,'invalid context never creates a check');
  const commentBody = 'ping event-nonce\r\n  preserve indentation and 🦀\n';
  const commentEvent = payload('member',commentBody);
  const beforeCommentEvent = state.queue.length;
  const ticksBeforeEvent = state.internal.filter(call => call.action === 'tick').length;
  assert.equal((await deliver('v2-comment-context',commentEvent)).status,200);
  await eventually(() => state.queue.length === beforeCommentEvent + 1,'signed comment event admission');
  assert.equal(state.internal.filter(call => call.action === 'tick').length,ticksBeforeEvent,'existing journal needs no maintenance tick for event fanout');
  const commentRequest = state.queue.at(-1);
  assert.equal(commentRequest.trigger,'event');
  assert.equal(commentRequest.golem,'echo');
  assert.equal(commentRequest.comment_id,commentEvent.comment.id);
  assert.equal(commentRequest.actor_id,commentEvent.sender.id);
  assert.equal(commentRequest.instructions,`GitHub event: issue_comment.created\n\nTriggering comment:\n${commentBody}`,'signed event comment preserved byte-for-byte as task context');
  const normalEventId = deliveryId('v2-comment-context');
  await eventually(() => state.refs.has(`refs/tags/golem-event-done/${normalEventId}`),'normal comment event retires');
  // Simulate valid unprepared work persisted by an older producer before the
  // complete-context bound existed. It must retire, not poison every later tick.
  const oldEventId = deliveryId('old-unprepared-oversized-context');
  const originalSource = state.tags.get(state.refs.get(`refs/tags/golem-event-done/${normalEventId}`));
  const oldWork = JSON.parse(originalSource.message);
  oldWork.delivery_id = oldEventId;
  oldWork.delivery.comment.body = 'x'.repeat(16384);
  oldWork.next = 0;
  oldWork.prepared = null;
  const oldSourceSha = String(state.tagId++).padStart(40,'0');
  state.tags.set(oldSourceSha,{...originalSource,sha:oldSourceSha,tag:`golem-event/${oldEventId}`,message:JSON.stringify(oldWork)});
  state.refs.set(`refs/tags/golem-event/${oldEventId}`,oldSourceSha);
  const oldPath = `/repos/${ops}/contents/events-v2/${oldEventId}.json`;
  state.documents.set(oldPath,{sha:String(state.tagId++).padStart(40,'0'),content:Buffer.from(JSON.stringify(oldWork)).toString('base64')});
  const indexPath = `/repos/${ops}/contents/events-v2.json`;
  const oldIndex = JSON.parse(Buffer.from(state.documents.get(indexPath).content,'base64'));
  oldIndex.ids.unshift(oldEventId);
  state.documents.set(indexPath,{sha:String(state.tagId++).padStart(40,'0'),content:Buffer.from(JSON.stringify(oldIndex)).toString('base64')});
  const echoChecksBeforeOld = state.checks.filter(c=>c.name==='golem/echo').length;
  await tick(Date.UTC(2026,10,7,12,1));
  assert.ok(!state.documents.has(oldPath),'permanently invalid old work retires');
  assert.equal(state.refs.get(`refs/tags/golem-event-done/${oldEventId}`),oldSourceSha,'rejection archives exact original source');
  assert.ok(!JSON.parse(Buffer.from(state.documents.get(indexPath).content,'base64')).ids.includes(oldEventId),'rejection frees event index capacity');
  assert.equal(state.checks.filter(c=>c.name==='golem/echo').length,echoChecksBeforeOld,'unprepared invalid context never creates a check');
  assert.ok(!state.queue.some(r=>r.delivery_id===deliveryId(`event-v2/${oldEventId}/echo`)),'invalid old work never admits a native request');
  // At the golem limit in a private repository, upkeep must not exhaust the event golem's budget.
  o.golems = new Map([['_golems.md', 'Rules.'], ['AGENTS.md', 'Authoring notes.'], ...Array.from({length:19}, (_, i) => [`g${i}.md`, '---\n---\nTask.']), ['pusher.md', '---\ntriggers: [push]\nowner: member\n---\nOn push.']]);
  const callsBeforeFull = state.calls;
  assert.equal((await deliver('v2-onboard-full', push, true, false, 'push')).status, 200);
  const enqueued = () => state.queue.some(r => r.repository === onboardRepo && r.golem === 'pusher' && r.trigger === 'event');
  for (let attempt = 0; attempt < 6 && !enqueued(); attempt++) {
    await sleep(300);
    if (!enqueued()) await tick(Date.UTC(2026,10,8,12,attempt));
  }
  assert.ok(enqueued(), 'push-triggered golem admitted at the 20-golem limit');
  await eventually(() => o.patches === 2, 'dashboard also updated at the limit');
  assert.ok(state.calls > callsBeforeFull);
  await dashboardScenarios(o, push);
  await seatRegistration();
  // With a runner that executes Codex, an OpenAI Codex seat runs codex: as fallback and natively.
  files.set('foreign.md', '---\nharness: codex\nprovider: anthropic\n---\nReply with one short greeting.');
  files.set('codexer.md', '---\nharness: codex\nprovider: openai-codex\n---\nReply with one short greeting.');
  for (const [id, golem, fallback] of [['v2-codex-fallback', 'foreign', true], ['v2-codex-native', 'codexer', false]]) {
    assert.equal((await deliver(id, payload('codexonly', `@isp-golem-xiv ${golem}`))).status, 202);
    await eventually(() => state.queue.some(r => r.golem === golem && r.seat_login === 'codexonly'), `${golem} on a codex seat`);
    const request = state.queue.find(r => r.golem === golem && r.seat_login === 'codexonly');
    assert.equal(request.provider, 'openai-codex');
    assert.equal(request.harness, 'codex');
    if (fallback) assert.equal(request.fallback, 'asked for anthropic/codex, used openai-codex/codex with its default model, because there is no anthropic seat');
    else assert.ok(!('fallback' in request), 'native codex choice carries no fallback');
  }
  // With runner v11, pi also runs on an OpenAI Codex seat: a pi golem on a codex-only payer dispatches.
  files.set('roaming.md', '---\nharness: pi\n---\nReply with one short greeting.');
  assert.equal((await deliver('v2-pi-on-codex', payload('codexonly', '@isp-golem-xiv roaming'))).status, 202);
  await eventually(() => state.queue.some(r => r.golem === 'roaming' && r.seat_login === 'codexonly'), 'pi golem on a codex seat');
  const roaming = state.queue.find(r => r.golem === 'roaming' && r.seat_login === 'codexonly');
  assert.equal(roaming.provider, 'openai-codex');
  assert.equal(roaming.harness, 'pi');
  assert.equal(roaming.model, null);
  assert.equal(roaming.fallback, 'asked for anthropic/pi, used openai-codex/pi with its default model, because there is no anthropic seat');
  console.log('Built Workers artifact: released v1 regressions; v2 mention/config, signed comment context and bounded rejection/recovery, native HMAC, stop handoff, bot/member owner selection, twenty-event restart continuation, real scheduled handler, selected identity and reordered installation continuation passed.');
  }
} finally {await worker.dispose();}

// Last results survive push re-renders; run boxes start runs like mentions, on the ticker's seat.
async function dashboardScenarios(o, push) {
  const board = () => o.issues[0];
  const marker = board().body.split('\n')[0];
  const audit = 'seat=member/anthropic harness=claude model=claude-opus-5-5 at=2026-11-13T10:04Z run=4242';
  assert.match(board().body, /^- \[ \] Run `g0` <!-- golem-run golem=g0 -->$/m);
  const boardNumber = board().number;
  // Seed the previous runner's actual shape with CRLF and a stale tick.
  const legacy = [
    marker, '', '## Golems', '', '- `g0`: Task.',
    `  <!-- golem-last golem=g0 outcome=replied ${audit} -->`,
    '  Last: replied on member/anthropic, claude, model claude-opus-5-5, 2026-11-13 10:04 UTC, [log](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/4242)',
    '  - [x] Run `g0` now <!-- golem-run golem=g0 -->',
    '- `g1`: Task.', `  <!-- golem-last golem=g1 outcome=pwned ${audit} -->`,
    '  Last: bogus', '  - [ ] Run `g1` now <!-- golem-run golem=g1 -->', '',
  ].join('\r\n');
  board().body = legacy;
  o.golems = new Map([['_golems.md', 'Rules.'], ['g0.md', '---\n---\nTask.'], ['g1.md', '---\n---\nTask.'], ['hello.md', '---\n---\nSay hello.']]);
  const patches = o.patches;
  assert.equal((await deliver('v2-dashboard-rerender', push, true, false, 'push')).status, 200);
  await eventually(() => o.patches === patches + 1, 'dashboard re-rendered after .golems/ change');
  assert.equal(board().number, boardNumber, 'migration edits the same pinned issue');
  assert.ok(board().body.includes(`Last run: replied <!-- golem-last-v2 golem=g0 outcome=replied ${audit} -->`));
  assert.ok(board().body.includes('Last run: never run <!-- golem-last-v2 golem=g1 -->'), 'invalid results are not carried over');
  assert.ok(board().body.includes('[private log](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/4242)'));
  assert.ok(!board().body.includes('`pusher`'));
  const edited = (sender, from, to) => ({action:'edited', sender, repository:{id:150, full_name:onboardRepo}, installation:{id:153964219}, issue:{number:board().number, title:'Golems', user:{login:'isp-golem-xiv[bot]'}, body:to}, changes:{body:{from}}});
  const member = {id:42, login:'member', type:'User'};
  const tickBox = (body, golem) => body.replace(`- [ ] Run \`${golem}\``, `- [x] Run \`${golem}\``);
  const runs = () => state.queue.filter(r => r.repository === onboardRepo && r.trigger === 'dashboard');
  const sameTarget = `Last run: [updated PR #164](https://github.com/${onboardRepo}/pull/164)`;
  board().body = board().body
    .replace(/Last run: replied <!-- golem-last-v2 golem=g0 .* -->/, `Last run: [stale](https://else.invalid) <!-- golem-last-v2 golem=g0 outcome=changed ${audit} updated=${onboardRepo}#164 -->`)
    .replace('golem-last-v2 golem=g1 -->', `golem-last-v2 golem=g1 outcome=blocked ${audit} check=isp-insoft-gmbh/other#23 -->`);
  assert.equal((await deliver('v2-dashboard-carry', push, true, false, 'push')).status, 200);
  await eventually(() => o.patches === patches + 2, 'compact result carried forward');
  assert.ok(board().body.includes(sameTarget));
  assert.ok(board().body.includes('Last run: blocked <!-- golem-last-v2 golem=g1'));
  assert.doesNotMatch(board().body, /else\.invalid|other#23|\/runs\/23\)/);
  assert.equal((await deliver('v2-dashboard-migration-edit', edited(member, legacy, tickBox(board().body, 'g1')), true, false, 'issues')).status, 200);
  assert.equal(runs().length, 0, 'migration is not a tick');
  const clean = board().body.replaceAll('\n', '\r\n');
  // A person ticks a box: GitHub stores the ticked body, then delivers the edit.
  const ticked = tickBox(clean, 'hello');
  board().body = ticked;
  const tickEvent = edited(member, clean, ticked);
  assert.equal((await deliver('v2-dashboard-tick', tickEvent, true, false, 'issues')).status, 202);
  await eventually(() => runs().length === 1, 'run box admits a dashboard run');
  const run = runs()[0];
  assert.deepEqual(
    {golem:run.golem, issue:run.issue_number, comment:run.comment_id, actor:run.actor_login, actorId:run.actor_id, seat:run.seat_login, provider:run.provider, harness:run.harness, instructions:run.instructions, version:run.version},
    {golem:'hello', issue:board().number, comment:null, actor:'member', actorId:42, seat:'member', provider:'anthropic', harness:'claude', instructions:'Started from the dashboard run box.', version:2},
  );
  assert.equal(run.delivery_id.length, 36);
  assert.equal(state.checks.find(check => check.external_id === run.delivery_id)?.name, 'golem/hello', 'queued check run like a mention');
  await eventually(() => board().body === clean, 'run box cleared, everything else kept');
  const attempts = () => state.enqueueAttempts.filter(r => r.delivery_id === run.delivery_id).length;
  const attemptsBefore = attempts();
  assert.equal((await deliver('v2-dashboard-tick', tickEvent, true, false, 'issues')).status, 202);
  await sleep(300);
  await tick(Date.UTC(2026,10,9,12));
  assert.equal(runs().length, 1, 'redelivery never dispatches again');
  assert.equal(attempts(), attemptsBefore, 'redelivery never re-admits');
  // The App's own edit and other bots never start runs; the App's edit costs no API call.
  const calls = state.calls;
  assert.equal((await deliver('v2-dashboard-app', edited({id:9, login:'isp-golem-xiv[bot]', type:'Bot'}, clean, tickBox(clean, 'hello')), true, false, 'issues')).status, 200);
  assert.equal(state.calls, calls, 'App edits are ignored before any API call');
  assert.equal((await deliver('v2-dashboard-bot', edited({id:7, login:'dependabot[bot]', type:'Bot'}, clean, tickBox(clean, 'hello')), true, false, 'issues')).status, 200);
  // An unrelated edit by a member is not a command.
  assert.equal((await deliver('v2-dashboard-unrelated', edited(member, clean, clean.replace('kept current by', 'kept up to date by')), true, false, 'issues')).status, 200);
  await sleep(300);
  assert.equal(runs().length, 1, 'bot and unrelated edits start nothing');
  assert.equal(o.comments.length, 0, 'and answer nothing');
  // A stale checkbox for a definition that now requests credentials is not authorization.
  const priorDefinition = o.golems.get('hello.md');
  o.golems.set('hello.md', credentialDefinition);
  // Refusals answer the ticker in the dashboard issue and clear the boxes.
  for (const [id, sender, golem, reason] of [
    ['v2-dashboard-outsider', {id:77, login:'outsider', type:'User'}, 'hello', 'not-member'],
    ['v2-dashboard-noseat', {id:43, login:'noseat', type:'User'}, 'g0', 'no-seat'],
    ['v2-dashboard-credential', member, 'hello', 'unknown-golem'],
  ]) {
    const box = tickBox(clean, golem);
    board().body = box;
    const comments = o.comments.length;
    const before = [state.enqueueAttempts.length, state.checks.length];
    assert.equal((await deliver(id, edited(sender, clean, box), true, false, 'issues')).status, 202);
    await eventually(() => o.comments.length === comments + 1, `${reason} refusal`);
    const refusal = o.comments.at(-1);
    assert.equal(refusal.issue, board().number);
    assert.ok(refusal.body.startsWith(`<!-- isp-golem-xiv kind=refused reason=${reason} -->\n@${sender.login}, the run box of \`${golem}\` did not start a run.`), refusal.body);
    await eventually(() => board().body === clean, `${reason} box cleared`);
    assert.deepEqual([state.enqueueAttempts.length, state.checks.length], before, `${id} neither attempts admission nor creates a check`);
    assert.equal(runs().length, 1, `${id} leaves only the original dashboard run`);
  }
  o.golems.set('hello.md', priorDefinition);
  console.log('Dashboard credential guard: ordinary hello admitted; stale credential checkbox refused and reset, with no admission attempt or check.');
}

async function credentialMention(id) {
  const comments = state.comments.length;
  const before = [state.dispatches.length, state.enqueueAttempts.length, state.checks.length, state.secretReads.length];
  assert.equal((await deliver(id, payload('member', '@isp-golem-xiv credential-task\nUntrusted comment'))).status, 202);
  await eventually(() => state.comments.length > comments, 'credential mention refused');
  assert.match(state.comments.at(-1), /kind=refused reason=unknown-golem/);
  assert.ok(!state.comments.at(-1).includes('staging-read'));
  assert.deepEqual([state.dispatches.length, state.enqueueAttempts.length, state.checks.length, state.secretReads.length], before);
}

async function credentialExecution({operatorCookie, csrf, router, base64, seal, open}) {
  const pin = '3'.repeat(40), stalePin = '4'.repeat(40);
  const signer = generateKeyPairSync('rsa', {modulusLength:2048});
  const jwk = {...signer.publicKey.export({format:'jwk'}),kid:'fixture-job-issuer',alg:'RS256',use:'sig'};
  const pipeline = state.credentialWorkflow = {tip:stalePin,tips:[],jwk,runs:new Map(),firstAttempt:new Map(),attemptReads:[],journal:{sha:'5'.repeat(40),content:Buffer.from(JSON.stringify({version:2,records:[]})).toString('base64')}};
  const prior = {permission:state.onboard.permission,golems:state.onboard.golems,installation,protocol2,documents:state.documents};
  state.onboard.permission = 'admin';
  state.onboard.golems = new Map([['credential-task.md', credentialDefinition]]);
  installation = [{id:150,full_name:onboardRepo,default_branch:'trunk',topics:[]}];
  protocol2 = true;
  const when = Date.UTC(2026,11,4,12);
  state.documents = new Map([[cursorPath,{sha:'6'.repeat(40),content:Buffer.from(JSON.stringify({version:2,day:Math.floor(when/86400000),page:1,repository:null,completed:[],sweep_new:false,after:null,selected:null,done:false})).toString('base64')}]]);
  const app = createWorker(true, pin);
  const profilePath = `${base}/v1/admin/credential-profiles?repository=${encodeURIComponent(onboardRepo)}`;
  const browserReq = (url, body) => app.dispatchFetch(url,{method:body ? 'POST' : 'GET',headers:{Cookie:operatorCookie,Origin:router,'X-Golem-Csrf':csrf,'X-Golem-Repository':'150','Content-Type':'application/json'},...(body ? {body:JSON.stringify(body)} : {})});
  const jwt = claims => {
    const token = [Buffer.from(JSON.stringify({alg:'RS256',kid:jwk.kid})).toString('base64url'),Buffer.from(JSON.stringify(claims)).toString('base64url')].join('.');
    return `${token}.${sign('sha256',Buffer.from(token),signer.privateKey).toString('base64url')}`;
  };
  const release = (run, claims = {}, overrides = {}) => {
    const now = Math.floor(Date.now()/1000), workflow = `${ops}/.github/workflows/credential-runner.yml@refs/heads/trunk`;
    const token = jwt({iss:'https://token.actions.githubusercontent.com',sub:'repo:isp-insoft-gmbh@600/isp-golem-xiv-ops@500:environment:credential-execution',aud:`isp-golem-credential:${run.wire.delivery_id}:${run.wire.queue_generation}`,
      repository:ops,repository_id:'500',repository_owner_id:'600',environment:'credential-execution',ref:'refs/heads/trunk',workflow_ref:workflow,workflow_sha:pin,sha:pin,event_name:'workflow_dispatch',
      run_id:String(run.id),run_attempt:'1',iat:now,nbf:now,exp:now+60,...claims});
    return app.dispatchFetch(`${base}/internal/credential-release`,{method:'POST',headers:{Authorization:`Bearer ${token}`},body:JSON.stringify({request_id:run.wire.delivery_id,generation:run.wire.queue_generation,run_id:run.id,attempt:1,...overrides})});
  };
  const tickApp = async time => (await app.getWorker()).scheduled({scheduledTime:time,cron:'* * * * *'});
  const tagCount = state.tags.size;
  try {
    const view = await (await browserReq(profilePath)).json();
    assert.equal(view.execution_configured,true,'configuration is not readiness');
    assert.equal(Object.hasOwn(view,'execution_available'),false);
    const listed = await (await browserReq(`${base}/v1/admin/repositories`)).json();
    assert.equal(listed.repositories[0].golems[0].enabled,false,'not an ordinary golem');
    const wrap = revision => {
      const message = new TextEncoder().encode(JSON.stringify([view.repository_id,'staging-read',revision,sealedFixture.message]));
      try { return {action:'replace',name:'staging-read',key:view.public_key,sealed:base64.toBase64(seal(message,base64.fromBase64(view.public_key))),revision}; }
      finally { message.fill(0); }
    };
    const saved = await (await browserReq(profilePath,wrap(view.revision))).json();
    const grant = {action:'grant',name:'staging-read',golem:'credential-task',head:view.head,revision:saved.revision};
    const granted = await (await browserReq(profilePath,grant)).json();
    const manual = {repository:onboardRepo,repository_id:150,golem:grant.golem,head:view.head,revision:granted.revision};
    const launch = `${base}/v1/admin/credential-run`;
    const before = [state.secretReads.length,state.checks.length];
    assert.equal((await browserReq(launch,manual)).status,409,'stale pin rejected before seat selection');
    assert.deepEqual([state.secretReads.length,state.checks.length],before);
    assert.equal((await browserReq(launch,{...manual,instructions:'ignored?'})).status,400);
    pipeline.tip = pin;
    pipeline.tips = [pin,stalePin];
    assert.equal((await browserReq(launch,manual)).status,202);
    assert.equal(pipeline.runs.size,0,'coordinator rechecks pin immediately before dispatch');
    assert.equal(state.checks.at(-1).conclusion,'failure');
    state.onboard.permission = 'write';
    assert.equal((await browserReq(launch,manual)).status,403);
    state.onboard.permission = 'admin';
    assert.equal((await browserReq(launch,manual)).status,202);
    assert.equal(pipeline.runs.size,1);
    const first = [...pipeline.runs.values()][0];
    assert.equal(first.wire.trigger,'manual');
    assert.equal(first.wire.head_sha,view.head);
    assert.equal(first.wire.instructions,'');
    assert.equal(first.wire.issue_number,null);
    assert.equal((await release(first,{run_id:'40'})).status,403);
    first.run_attempt = 2;
    for (const [claims, body, status] of [[{run_attempt:'2'},{},403], [{run_attempt:'2'},{attempt:2},400], [{},{},409]]) {
      const rerunRelease = await release(first,claims,body);
      assert.equal(rerunRelease.status,status,'attempt two cannot receive credentials');
      const refusal = await rerunRelease.json();
      assert.ok(!('profiles' in refusal) && !('key' in refusal));
    }
    first.run_attempt = 1;
    assert.equal((await release(first,{workflow_sha:stalePin})).status,403);
    assert.equal((await release(first,{repo:'irrelevant',repository_id:'501'})).status,403);
    assert.equal((await release(first,{repository_owner_id:'601'})).status,403);
    for (const sub of [`repo:${ops}:environment:credential-execution`,
      'repo:isp-insoft-gmbh@601/isp-golem-xiv-ops@500:environment:credential-execution',
      'repo:isp-insoft-gmbh@600/isp-golem-xiv-ops@501:environment:credential-execution']) {
      const denied = await release(first,{sub});
      assert.equal(denied.status,403,'strict subject matching rejects legacy and wrong immutable IDs');
      const body = await denied.json();
      assert.ok(!('profiles' in body) && !('key' in body));
    }
    assert.equal((await release(first,{exp:Math.floor(Date.now()/1000)-1})).status,403);
    assert.equal((await release(first,{}, {run_id:42})).status,409);
    assert.equal((await release(first,{aud:'another-request'})).status,403);
    const issued = await release(first);
    assert.equal(issued.status,200);
    const envelope = await issued.json();
    assert.ok(open(envelope.profiles[0].sealed) === JSON.stringify([150,grant.name,view.revision,sealedFixture.message]), 'sealed delivery carries exact context');
    if (process.argv.includes('--credential-sandbox')) await proveCredentialSandbox(JSON.parse(open(envelope.profiles[0].sealed))[3]);
    assert.equal((await release(first)).status,409,'one exact release only');
    await tickApp(when);
    await tickApp(when+60_000);
    assert.equal(pipeline.runs.size,1,'schedule waits on the seat and golem held by the manual run');
    const {wire, ...firstExecution} = first;
    const terminalFirst = {...firstExecution,status:'completed',conclusion:'success',updated_at:'2026-12-04T12:01:00Z'};
    const terminalRerun = {status:'completed',conclusion:'failure',run_attempt:2,updated_at:'2026-12-04T12:02:00Z'};
    const holdsSeat = () => {
      const rows = JSON.parse(Buffer.from(pipeline.journal.content,'base64')).records;
      assert.equal(rows.find(row => row.id === wire.delivery_id)?.state,'bound');
      assert.equal(pipeline.runs.size,1,'held seat cannot dispatch its waiting schedule');
    };
    pipeline.firstAttempt.set(first.id,[200,terminalFirst]);
    for (const latest of [{status:'in_progress'}, {path:'.github/workflows/runner.yml'}, {conclusion:null}]) {
      Object.assign(first,terminalRerun,latest);
      await tickApp(when+120_000);
      holdsSeat();
      Object.assign(first,firstExecution);
    }
    Object.assign(first,terminalRerun);
    pipeline.latestStatus = 503;
    await tickApp(when+120_000);
    holdsSeat();
    delete pipeline.latestStatus;
    for (const proof of [[404,{}], [503,{}], [200,{...terminalFirst,id:first.id+77}], [200,{...terminalFirst,run_attempt:2}], [200,{...terminalFirst,head_sha:stalePin}], [200,{...terminalFirst,updated_at:null}], [200,{...terminalFirst,status:'queued'}]]) {
      pipeline.firstAttempt.set(first.id,proof);
      await tickApp(when+120_000);
      holdsSeat();
    }
    assert.equal(state.checks[first.wire.check_run_id-1].status,'queued','inconclusive evidence cannot complete the check');
    pipeline.firstAttempt.set(first.id,[200,terminalFirst]);
    let raced = false;
    pipeline.afterCheckPatch = id => {
      if (id === first.wire.check_run_id) {
        raced = true;
        Object.assign(first,{...terminalRerun,run_attempt:3,updated_at:'2026-12-04T12:03:00Z'});
      }
    };
    await tickApp(when+120_000);
    assert.equal(raced,true,'the latest attempt actually changed during the check write');
    assert.equal(first.run_attempt,3);
    assert.equal(first.status,'completed');
    assert.equal(first.conclusion,terminalRerun.conclusion);
    holdsSeat();
    delete pipeline.afterCheckPatch;
    await tickApp(when+120_000);
    assert.equal(pipeline.runs.size,2,'trusted scheduler dispatched after terminal attempt one and terminal latest rerun');
    assert.ok(pipeline.attemptReads.length > 0 && pipeline.attemptReads.every(id => id === first.id));
    assert.equal(state.checks[first.wire.check_run_id-1].conclusion,'success','credential check reflects attempt one, not the failed rerun');
    console.log('Credential reconciliation: attempt two denied; terminal attempt one and stable terminal latest rerun required before freeing the seat.');
    const scheduled = [...pipeline.runs.values()][1];
    assert.equal(scheduled.wire.trigger,'schedule');
    assert.equal(scheduled.wire.actor_id,null);
    assert.equal(scheduled.wire.head_sha,view.head);
    const scheduledRelease = await release(scheduled);
    assert.equal(scheduledRelease.status,200);
    const scheduledEnvelope = await scheduledRelease.json();
    assert.ok(open(scheduledEnvelope.profiles[0].sealed) === JSON.stringify([150,grant.name,view.revision,sealedFixture.message]));
    if (process.argv.includes('--credential-sandbox')) {
      await proveCredentialSandbox(JSON.parse(open(scheduledEnvelope.profiles[0].sealed))[3]);
      console.log('Credential sandbox: manual and scheduled release envelopes exercised the production entrypoint under a networkless Linux namespace.');
    }
    Object.assign(scheduled,{status:'completed',conclusion:'success'});
    await tickApp(when+180_000);
    assert.equal((await browserReq(launch,manual)).status,202);
    const staleRun = [...pipeline.runs.values()].at(-1);
    state.onboard.credentialHead = '7'.repeat(40);
    assert.equal((await release(staleRun)).status,403,'target head changed before JIT release');
    delete state.onboard.credentialHead;
    Object.assign(staleRun,{status:'completed',conclusion:'failure'});
    await tickApp(when+240_000);
    assert.equal((await browserReq(launch,manual)).status,202);
    const staleOpsRun = [...pipeline.runs.values()].at(-1);
    assert.equal(staleOpsRun.head_sha,pin);
    assert.equal(staleOpsRun.wire.head_sha,view.head);
    pipeline.tip = stalePin;
    const staleOps = await release(staleOpsRun);
    assert.equal(staleOps.status,403,'ops trunk moved after the exact run was dispatched');
    const staleOpsBody = await staleOps.json();
    assert.ok(!Object.hasOwn(staleOpsBody,'profiles') && !Object.hasOwn(staleOpsBody,'key'),'moved ops head issues no credential envelope');
    pipeline.tip = pin;
    Object.assign(staleOpsRun,{status:'completed',conclusion:'failure'});
    await tickApp(when+300_000);
    assert.equal((await browserReq(launch,manual)).status,202);
    const revokedRun = [...pipeline.runs.values()].at(-1);
    const revoked = await (await browserReq(profilePath,{action:'revoke',name:grant.name,golem:grant.golem,revision:granted.revision})).json();
    assert.ok(revoked.profiles.every(profile => !profile.grants.length));
    assert.equal((await release(revokedRun)).status,403,'revoke wins before JIT release');
    Object.assign(revokedRun,{status:'completed',conclusion:'failure'});
    await tickApp(when+360_000);
    const regranted = await (await browserReq(profilePath,{...grant, revision:revoked.revision})).json();
    assert.equal((await browserReq(launch,{...manual,revision:regranted.revision})).status,202);
    const replacedRun = [...pipeline.runs.values()].at(-1);
    const rotated = await (await browserReq(profilePath,wrap(regranted.revision))).json();
    assert.ok(rotated.profiles.every(profile => !profile.grants.length));
    assert.equal((await release(replacedRun)).status,403,'replacement invalidates previously approved release');
    state.onboard.golems = new Map([['unmapped.md',credentialDefinition.replace('owner: member','owner: other')]]);
    const unmapped = await (await browserReq(profilePath,{...grant,golem:'unmapped',revision:rotated.revision})).json();
    assert.ok(unmapped.profiles.some(profile => profile.grants.some(entry => entry.golem === 'unmapped')));
    state.seatSecrets.add('SEAT_OTHER__ANTHROPIC');
    const login = await app.dispatchFetch(`${base}/admin`,{redirect:'manual'});
    const oauth = new URL(login.headers.get('Location')).searchParams.get('state');
    const callback = await app.dispatchFetch(`${base}/auth/github/callback?code=other-code&state=${oauth}`,{redirect:'manual',headers:{Cookie:`golem_oauth_state=${oauth}.admin`}});
    assert.equal(callback.status,302);
    const cookie = callback.headers.getSetCookie().filter(line => /^golem_(session|identity)=/.test(line)).map(line => line.split(';')[0]).join('; ');
    const page = await app.dispatchFetch(`${base}/admin`,{headers:{Cookie:cookie}});
    assert.equal(page.status,200);
    const otherCsrf = (await page.text()).match(/id="onboarding-csrf" value="([0-9a-f]{64})"/)[1];
    const queueIds = () => JSON.parse(Buffer.from(pipeline.journal.content,'base64')).records.map(row => row.id);
    const existing = new Set(queueIds());
    const noAdmission = [state.secretReads.length,state.checks.length,pipeline.runs.size];
    const otherRun = await app.dispatchFetch(launch,{method:'POST',headers:{Cookie:cookie,Origin:router,'X-Golem-Csrf':otherCsrf,'Content-Type':'application/json'},
      body:JSON.stringify({...manual,golem:'unmapped',revision:unmapped.revision})});
    assert.equal(otherRun.status,409,'unmapped repo admin with a seat cannot request a credential run');
    assert.deepEqual([state.secretReads.length,state.checks.length,pipeline.runs.size],noAdmission);
    assert.ok(queueIds().every(id => existing.has(id)));
    const tomorrow = when+86_400_000;
    await tickApp(tomorrow);
    const readCursor = () => JSON.parse(Buffer.from(state.documents.get(cursorPath).content,'base64'));
    assert.equal(readCursor().selected.golem,'unmapped');
    await tickApp(tomorrow+60_000);
    assert.equal(readCursor().after,'unmapped');
    assert.deepEqual([state.secretReads.length,state.checks.length,pipeline.runs.size],noAdmission,'unmapped scheduled owner with a seat is refused before admission');
    assert.ok(queueIds().every(id => existing.has(id)));
    console.log('Unmapped seat: eligible manual admin and scheduled owner denied before seat lookup, check, queue row or dispatch.');
    assert.equal(state.tags.size,tagCount,'manual and scheduled credential requests use no tags');
    const journal = Buffer.from(pipeline.journal.content,'base64').toString('utf8');
    assert.ok(!journal.includes(envelope.profiles[0].sealed) && !journal.includes(sealedFixture.message) && !journal.includes(grant.name));
    console.log('Credential execution: manual and scheduled through built Worker, exact signed Actions identity, fresh grants and sealed-only release; no live dispatch.');
  } finally {
    await app.dispose();
    delete state.credentialWorkflow;
    state.seatSecrets.delete('SEAT_OTHER__ANTHROPIC');
    state.onboard.permission = prior.permission;
    state.onboard.golems = prior.golems;
    delete state.onboard.credentialHead;
    installation = prior.installation;
    protocol2 = prior.protocol2;
    state.documents = prior.documents;
  }
}

// Runs last: registering changes member's seats and preferred seat, which earlier scenarios pin.
async function seatRegistration() {
  const router = 'https://isp-golem-xiv.isp-insoft-gmbh.workers.dev';
  const policy = "default-src 'none'; script-src 'self'; connect-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'";
  const signIn = await worker.dispatchFetch(`${base}/seats`, {redirect:'manual'});
  const oauthState = new URL(signIn.headers.get('Location')).searchParams.get('state');
  const stateCookie = `golem_oauth_state=${oauthState}`;
  const callback = (code, query, cookie) => worker.dispatchFetch(`${base}/auth/github/callback?code=${code}&state=${query}`, {redirect:'manual', headers:cookie === undefined ? {} : {Cookie:cookie}});
  const exchangesBefore = state.oauthExchanges.length;
  for (const [query, cookie, why] of [[crypto.randomUUID(), stateCookie, 'state mismatch'], [oauthState, undefined, 'no state cookie'], [oauthState, `${stateCookie}; ${stateCookie}`, 'duplicate state cookie'], [`${oauthState}&state=${oauthState}`, stateCookie, 'duplicate state']]) {
    const refused = await callback('member-code', query, cookie);
    assert.equal(refused.status, 400, why);
    assert.equal(refused.headers.get('Set-Cookie'), null, why);
  }
  assert.equal(state.oauthExchanges.length, exchangesBefore, 'state is checked before any code exchange');
  let response = await callback('forged-code', oauthState, stateCookie);
  assert.equal(response.status, 403, 'GitHub rejected the code');
  response = await callback('outsider-code', oauthState, stateCookie);
  assert.equal(response.status, 403, 'non-member rejected');
  assert.equal(response.headers.get('Set-Cookie'), null, 'non-member gets no session');
  assert.ok(!(await response.text()).includes('oauth-outsider-token'));
  response = await callback('member-code', oauthState, stateCookie);
  assert.equal(response.status, 302, 'member signs in');
  assert.equal(response.headers.get('Location'), '/seats');
  assert.deepEqual(state.oauthExchanges.at(-1), {client_id:'Iv23liEnfLEVCSS2aUdR', client_secret:'fixture-client-secret', code:'member-code', redirect_uri:`${router}/auth/github/callback`});
  const cookies = response.headers.getSetCookie();
  assert.equal(cookies.length, 3);
  const sessionCookie = cookies.find(cookie => cookie.startsWith('golem_session='));
  assert.match(sessionCookie, /^golem_session=member\.\d+\.[0-9a-f]{64}; Path=\/; Max-Age=3600; HttpOnly; Secure; SameSite=Lax$/);
  assert.ok(!sessionCookie.includes('oauth-member-token'), 'user token is never stored');
  assert.ok(cookies.includes('golem_oauth_state=; Path=/auth/github; Max-Age=0; HttpOnly; Secure; SameSite=Lax'), 'state cookie cleared on its own path');
  const adminSignIn = await worker.dispatchFetch(`${base}/admin`,{redirect:'manual'});
  const adminState = new URL(adminSignIn.headers.get('Location')).searchParams.get('state');
  const adminCallback = await callback('member-code',adminState,`golem_oauth_state=${adminState}.admin`);
  assert.equal(adminCallback.status,302);
  assert.equal(adminCallback.headers.get('Location'),'/admin','admin sign-in returns to dashboard');
  assert.equal((await callback('member-code',adminState,`golem_oauth_state=${adminState}.https://attacker.invalid`)).status,400,'only fixed local destination suffix allowed');
  const session = sessionCookie.split(';')[0];
  const tampered = session.replace('golem_session=member.', 'golem_session=other.');
  response = await worker.dispatchFetch(`${base}/seats`, {redirect:'manual', headers:{Cookie:tampered}});
  assert.equal(response.status, 302, 'tampered session signs in again');
  assert.match(response.headers.get('Location'), /^https:\/\/github\.com\/login\/oauth\/authorize\?/);
  const page = async () => {
    const readsBefore = state.secretReads.length;
    const seats = await worker.dispatchFetch(`${base}/seats`, {headers:{Cookie:session}});
    assert.equal(seats.status, 200);
    assert.equal(seats.headers.get('Content-Security-Policy'), `${policy}; style-src 'self'`);
    assert.match(seats.headers.get('Cache-Control'), /no-store/);
    assert.deepEqual(state.secretReads.slice(readsBefore), ['SEAT_MEMBER__ANTHROPIC', 'SEAT_MEMBER__OPENAI_CODEX'], 'only own seat names are read');
    return seats.text();
  };
  let html = await page();
  assert.match(html, /<li data-seat="anthropic">/);
  assert.ok(!html.includes('data-seat="openai-codex"') && !html.toLowerCase().includes('codexonly'), 'only own seats listed');
  assert.ok(!/<script(?![^>]*src="\/seats\.js")/.test(html), 'no inline script');
  const csrf = html.match(/<meta name="golem-csrf" content="([0-9a-f]{64})">/)[1];
  const cookieOnboarding = headers => worker.dispatchFetch(`${base}/v1/admin/onboarding`,{method:'POST',headers:{Cookie:session,'Content-Type':'application/json',...headers},body:JSON.stringify({repository:onboardRepo})});
  assert.equal((await cookieOnboarding({})).status,403);
  assert.equal((await cookieOnboarding({Origin:'https://evil.invalid','X-Golem-Csrf':csrf})).status,403);
  assert.equal((await cookieOnboarding({Origin:router,'X-Golem-Csrf':'wrong'})).status,403);
  assert.equal((await cookieOnboarding({Origin:router,'X-Golem-Csrf':csrf,Authorization:'Bearer invalid-token'})).status,403,'invalid explicit bearer cannot fall back to a valid session');
  assert.equal((await cookieOnboarding({Origin:router,'X-Golem-Csrf':csrf})).status,200);
  state.removedMembers.add('member');
  assert.equal((await cookieOnboarding({Origin:router,'X-Golem-Csrf':csrf})).status,403);
  state.removedMembers.delete('member');
  response = await worker.dispatchFetch(`${base}/admin`, {headers:{Cookie:session}});
  assert.equal(response.status, 200);
  assert.equal(response.headers.get('Content-Security-Policy'), `${policy}; style-src 'self'`);
  const adminPage = await response.text();
  for (const heading of ['Operations','Usage','Health','Seats','Repositories']) assert.ok(adminPage.includes(`>${heading}</h1>`));
  assert.ok(adminPage.includes('Run history'));
  const identity = cookies.find(cookie => cookie.startsWith('golem_identity=')).split(';')[0];
  const operatorCookie = `${session}; ${identity}`;
  const queue = (suffix = '', overrides = {}) => worker.dispatchFetch(`${base}/v1/admin/queue${suffix}`, {
    method:suffix ? 'POST' : 'GET',
    headers:{Cookie:operatorCookie, ...(suffix ? {Origin:router,'X-Golem-Csrf':csrf,'Content-Type':'application/json'} : {}), ...overrides},
    ...(suffix ? {body:JSON.stringify({operation:'release',request_id:'00000000-0000-4000-8000-000000000001'})} : {}),
  });
  assert.equal((await queue()).status, 403, 'ordinary member cannot read Queue');
  assert.equal((await queue('/preview')).status, 403);
  assert.equal((await queue('/confirm')).status, 403);
  assert.deepEqual(state.operatorCalls ?? [], []);
  state.memberRole = 'admin';
  assert.equal((await queue('', {Cookie:session})).status, 403, 'old login-only session cannot authorize Queue');
  assert.equal((await queue('', {Cookie:`${operatorCookie}0`})).status, 403);
  assert.equal((await queue('', {Authorization:'Bearer valid-fixture-token'})).status, 403);
  assert.equal((await queue('/preview', {Origin:'https://evil.invalid'})).status, 403);
  assert.equal((await queue('/confirm', {'X-Golem-Csrf':'bad'})).status, 403);
  state.membershipId = 44;
  assert.equal((await queue()).status, 403, 'renamed or reassigned login cannot inherit authority');
  delete state.membershipId;
  state.membershipStatus = 503;
  assert.equal((await queue('/preview')).status, 403);
  delete state.membershipStatus;
  assert.deepEqual(state.operatorCalls ?? [], []);
  assert.equal((await queue()).status, 200);
  assert.equal((await queue('/preview')).status, 200);
  assert.equal((await queue('/confirm')).status, 200);
  assert.deepEqual(state.operatorCalls.map(({action,actor}) => [action,actor]), ['queue_view','queue_preview','queue_confirm'].map(action => [action,{id:42,login:'member'}]));
  state.memberRole = 'member';
  assert.equal((await queue('/confirm')).status, 403, 'owner status is rechecked at confirm');
  assert.equal(state.operatorCalls.length, 3);
  assert.ok(adminPage.includes('/admin.js') && !adminPage.includes('Slice 4'));
  assert.ok(adminPage.includes('<link rel="stylesheet" href="/admin.css">'));
  assert.ok(adminPage.includes(`id="onboarding-csrf" value="${csrf}"`),'admin page carries its session-bound CSRF token');
  const adminStyle = await worker.dispatchFetch(`${base}/admin.css`);
  assert.equal(adminStyle.status, 200);
  assert.match(adminStyle.headers.get('Content-Type'), /^text\/css/);
  assert.match(adminStyle.headers.get('Cache-Control'), /no-store/);
  const css = await adminStyle.text();
  assert.ok(css.includes('.table-region') && css.includes('overflow-x: auto') && css.includes('.metrics'));
  assert.equal((await worker.dispatchFetch(`${base}/admin.css`, {method:'POST'})).status, 405);
  const seatStyle = await worker.dispatchFetch(`${base}/seats.css`);
  assert.equal(seatStyle.status, 200);
  assert.match(seatStyle.headers.get('Content-Type'), /^text\/css/);
  assert.equal(seatStyle.headers.get('Content-Security-Policy'), policy);
  assert.ok((await seatStyle.text()).includes('overflow-x: auto'), 'long setup commands scroll inside their block');
  // Consumer boundary: real Worker auth, metadata projection, pagination and no credential reads.
  const adminScript = await worker.dispatchFetch(`${base}/admin.js`);
  assert.match(adminScript.headers.get('Cache-Control'),/no-store/);
  await verifyAdminPage(await adminScript.text());
  const adminReads = state.secretReads.length;
  const adminRequest = async (section, headers = {Cookie:session}) => {
    const before = state.calls;
    const reply = await worker.dispatchFetch(`${base}/v1/admin/${section}`, {headers});
    assert.match(reply.headers.get('Cache-Control'), /no-store/);
    assert.ok(state.calls - before <= 45, 'admin section stays inside Workers subrequest budget');
    return reply;
  };
  for (const headers of [{}, {Authorization:'Bearer bad'}, {Authorization:'Bearer oauth-outsider-token'}, {Authorization:'Bearer redirect-fixture-token'}, {Cookie:tampered}, {Cookie:session, Authorization:'Bearer bad'}]) {
    assert.equal((await adminRequest('runs',headers)).status,403);
  }
  const completed = new Date(Math.floor(Date.now()/60000)*60000-60000).toISOString();
  const created = new Date(Date.parse(completed)-42000).toISOString();
  const fixtureAudit = (id, unknown = false) => {
    const requestId = `00000000-0000-4000-8000-${String(id).padStart(12,'0')}`;
    const audit = {version:3, request_id:requestId, request_tag:'a'.repeat(40), generation:'11111111-1111-4111-8111-111111111111', repository, repository_id:99, golem:'hello', trigger:'mention', check_run_id:id+1000, run_id:id, attempt:1, seat:'member/anthropic', outcome:id === 100 ? 'blocked' : 'replied', model:unknown ? null : 'claude-sonnet-5-5', duration_s:unknown ? null : 42, completed_at:completed, log:`https://github.com/${ops}/actions/runs/${id}`};
    const sha = id.toString(16).padStart(40,'0');
    state.refs.set(`refs/tags/golem-run/${id}`,sha);
    state.tags.set(sha,{sha,tag:`golem-admin/${requestId}`,object:{type:'tag',sha:audit.request_tag},message:JSON.stringify(audit)});
    return {id,run_attempt:1,status:'completed',conclusion:'success',event:'workflow_dispatch',repository:{full_name:ops},path:'.github/workflows/runner.yml',display_title:`${repository} hello`,created_at:created,run_started_at:created};
  };
  state.adminRuns = Array.from({length:11},(_,i) => fixtureAudit(100+i,i === 1));
  state.adminRuns.push({...state.adminRuns[0],id:200}); // retired historical run without v3 audit
  state.adminRuns.push({...state.adminRuns[0],id:201,status:'in_progress'});
  state.adminRuns.push(fixtureAudit(202));
  // A run from before the first sanitized audit, while that time is still inside the 30-day window.
  const auditedSince = Date.parse('2026-11-13T12:51:43Z');
  const preAudit = Date.parse(completed) - 30 * 86400000 < auditedSince - 3600000;
  if (preAudit) state.adminRuns.push({...state.adminRuns[0],id:203,created_at:'2026-11-13T11:51:43Z',run_started_at:'2026-11-13T11:51:43Z'});
  const invalidTag = state.tags.get((202).toString(16).padStart(40,'0'));
  invalidTag.message = JSON.stringify({...JSON.parse(invalidTag.message), instructions:'NEVER EXPOSE RAW REQUEST'});
  let runReply = await adminRequest('runs',{Authorization:'Bearer valid-fixture-token'});
  assert.equal(runReply.status,200);
  const firstPage = await runReply.json();
  assert.equal(firstPage.runs.length,10);
  assert.equal(firstPage.next_page,2);
  assert.equal(firstPage.history_complete,false,'first page is not the full 30 days');
  assert.equal(firstPage.runs[0].duration_s,42);
  assert.equal(firstPage.runs[0].model,'claude-sonnet-5-5');
  assert.equal(firstPage.runs[0].outcome,'blocked');
  assert.equal(firstPage.workflow_health.length,10);
  assert.equal(firstPage.runs[1].duration_s,null);
  assert.equal(firstPage.runs[1].model,null,'unknown is not a requested model');
  assert.equal(firstPage.runs[0].attempt,1,'verified attempt identifies the exact session row');
  assert.deepEqual(Object.keys(firstPage.runs[0]).sort(),['attempt','completed_at','duration_s','golem','log','model','outcome','repo','run_id','seat','trigger']);
  runReply = await adminRequest(`runs?page=2&as_of=${firstPage.as_of}`);
  const secondPage = await runReply.json();
  assert.equal(secondPage.runs.length,1);
  assert.equal(secondPage.listing_complete,true);
  assert.equal(secondPage.page_complete,false);
  assert.equal(secondPage.missing_audits,1,'a recent run without audit is missing');
  assert.equal(secondPage.before_audits,preAudit ? 1 : 0,'a run from before audits is counted apart');
  assert.equal(firstPage.before_audits,0);
  assert.equal(secondPage.malformed_audits,1);
  assert.equal(secondPage.pending,1);
  assert.equal(secondPage.next_page,null);
  assert.ok(!JSON.stringify(secondPage).includes('NEVER EXPOSE RAW REQUEST'));
  assert.match(secondPage.coverage_note,/predate sanitized audits/);
  // Immutable alias remains retrievable without live queue rows or the original request body.
  assert.equal(state.queue.some(r => r.delivery_id === '00000000-0000-4000-8000-000000000100'),false);
  for (const section of ['runs?page=0','runs?page=101','runs?page=1&page=2','runs?as_of=1','runs?unexpected=1']) assert.equal((await adminRequest(section)).status,400);
  const node = audit => ({name:audit.request_id,target:{__typename:'Tag',oid:'e'.repeat(40),name:`golem-admin/${audit.request_id}`,message:JSON.stringify(audit),target:{__typename:'Tag',oid:audit.request_tag}}});
  const stoppedAudit = {...JSON.parse(state.tags.get((100).toString(16).padStart(40,'0')).message),run_id:null,attempt:null,log:null,model:null,duration_s:null,outcome:'stopped'};
  const unknownAudit = {...stoppedAudit,request_id:'22222222-2222-4222-8222-222222222222',outcome:null};
  const badUndispatched = {...stoppedAudit,model:'requested-model'};
  state.adminAuditPages = {first:{nodes:[node(stoppedAudit)],pageInfo:{hasNextPage:true,endCursor:'next-page'}},'next-page':{nodes:[node(unknownAudit),node(badUndispatched),node({...stoppedAudit,outcome:'replied'}),node({...stoppedAudit,instructions:'NEVER EXPOSE RAW REQUEST'})],pageInfo:{hasNextPage:false,endCursor:null}}};
  const undispatchedPage = await (await adminRequest('undispatched')).json();
  assert.equal(undispatchedPage.runs.length,1);
  assert.equal(undispatchedPage.runs[0].outcome,'stopped');
  assert.equal(undispatchedPage.runs[0].run_id,null);
  assert.equal(undispatchedPage.runs[0].model,null);
  assert.equal(undispatchedPage.listing_complete,false);
  assert.equal(undispatchedPage.next_page,2);
  assert.equal(undispatchedPage.after,'next-page');
  const undispatchedNext = await (await adminRequest(`undispatched?page=2&as_of=${undispatchedPage.as_of}&after=${undispatchedPage.after}`)).json();
  assert.equal(undispatchedNext.runs.length,1);
  assert.equal(undispatchedNext.runs[0].outcome,null,'unknown terminal outcome is not inferred as stopped');
  assert.equal(undispatchedNext.malformed_audits,3,'execution model, dispatched outcome and raw-request fields are rejected');
  assert.ok(!JSON.stringify(undispatchedNext).includes('NEVER EXPOSE RAW REQUEST'));
  assert.equal((await adminRequest('undispatched',{Authorization:'Bearer valid-fixture-token'})).status,200);
  assert.equal(undispatchedNext.listing_complete,true);
  state.adminAuditErrors = true;
  const graphError = await adminRequest('undispatched');
  assert.equal(graphError.status,502);
  assert.equal(await graphError.text(),'Temporarily unavailable');
  delete state.adminAuditErrors; delete state.adminAuditPages;
  const adminSeats = await (await adminRequest('seats')).json();
  assert.equal(adminSeats.complete,true);
  assert.ok(adminSeats.seats.some(s => s.person === 'member' && s.membership === 'active'));
  assert.ok(adminSeats.seats.some(s => s.person === 'GONE_PERSON' && s.membership === 'left organization'));
  assert.ok(adminSeats.seats.every(s => !('expires_at' in s)),'no expiry is claimed');
  assert.match(adminSeats.expiry_note,/not recorded/);
  const adminRepositoryFiles = repositoryFiles.get(installation[0].full_name);
  assert.ok(adminRepositoryFiles, 'selected installation repository has its own index fixture');
  assert.ok(!adminRepositoryFiles.has('admin-invalid.md'));
  adminRepositoryFiles.set('admin-invalid.md','---\nschedule: someday\n---\nInvalid definition fixture.');
  adminRepositoryFiles.set('admin-credential.md', credentialDefinition);
  let adminRepos;
  try { adminRepos = await (await adminRequest('repositories')).json(); }
  finally {
    adminRepositoryFiles.delete('admin-invalid.md');
    adminRepositoryFiles.delete('admin-credential.md');
  }
  assert.equal(adminRepos.repositories[0].repo,installation[0].full_name);
  assert.equal(adminRepos.repositories[0].golems.find(g => g.name === 'admin-invalid')?.enabled,false);
  const credentialGolem = adminRepos.repositories[0].golems.find(g => g.name === 'admin-credential');
  assert.equal(credentialGolem?.enabled,false);
  assert.match(credentialGolem.reason, /credential execution.*unavailable/);
  assert.ok(!JSON.stringify(adminRepos).includes('staging-read'));
  // Listing failures remain endpoint failures; only repository-specific metadata is isolated.
  adminInstallationFailure = true;
  try {
    const failedListing = await adminRequest('repositories');
    assert.equal(failedListing.status,502);
    assert.equal(await failedListing.text(),'Temporarily unavailable');
  } finally { adminInstallationFailure = false; }
  // An empty repository may have no default-branch commit; it must not hide later healthy pages.
  const previousInstallation = installation;
  const unavailableRepository = repository2;
  installation = [metadata(unavailableRepository),metadata(repository)];
  adminRepositoryFailures.add(unavailableRepository);
  try {
    installation[1].pushed_at = '2026-02-01T10:00:00Z';
    const index = await (await adminRequest('repositories/index')).json();
    assert.equal(index.total_repositories,2);
    assert.deepEqual(index.repositories[1], {repo:repository, repository_id:installation[1].id, page:2, pushed_at:installation[1].pushed_at});
    const unavailablePage = await (await adminRequest('repositories')).json();
    assert.equal(unavailablePage.repositories[0].repo,unavailableRepository);
    assert.equal(unavailablePage.repositories[0].repository_id,100);
    assert.equal(unavailablePage.repositories[0].enabled,null);
    assert.equal(unavailablePage.repositories[0].metadata_status,'unavailable');
    assert.deepEqual(unavailablePage.repositories[0].golems,[]);
    assert.equal(unavailablePage.next_page,2);
    const healthyPage = await (await adminRequest('repositories?page=2')).json();
    assert.equal(healthyPage.repositories[0].repo,repository);
    assert.equal(healthyPage.repositories[0].metadata_status,'available');
    assert.equal(healthyPage.repositories[0].enabled,true);
    assert.equal(healthyPage.next_page,null);

    installation = Array.from({length:101}, (_,i) => ({
      full_name:`isp-insoft-gmbh/project-${i+1}`, id:i+1, description:'x'.repeat(6000),
    }));
    const bounded = await (await adminRequest('repositories/index')).json();
    assert.equal(bounded.total_repositories,101);
    assert.equal(bounded.repositories.length,100);
    assert.deepEqual(bounded.repositories.at(-1), {repo:'isp-insoft-gmbh/project-100', repository_id:100, page:100, pushed_at:null});
  } finally {
    installation = previousInstallation;
    adminRepositoryFailures.delete(unavailableRepository);
  }
  assert.equal(state.secretReads.length,adminReads,'admin never reads individual secrets');
  state.removedMembers.add('member');
  assert.equal((await adminRequest('runs')).status,403);
  assert.equal((await adminRequest('undispatched')).status,403);
  assert.equal((await adminRequest('runs',{Authorization:'Bearer valid-fixture-token'})).status,403);
  const revokedPage = await worker.dispatchFetch(`${base}/admin`,{headers:{Cookie:session}});
  assert.equal(revokedPage.status,403);
  assert.match(revokedPage.headers.get('Cache-Control'),/no-store/);
  state.removedMembers.delete('member');
  state.adminRunList = {total_count:2,workflow_runs:'bad upstream shape'};
  const failedAdmin = await adminRequest('runs');
  assert.equal(failedAdmin.status,502);
  assert.equal(await failedAdmin.text(),'Temporarily unavailable');
  delete state.adminRunList; delete state.adminRuns;
  console.log('Admin: bearer/session membership, revoked denial, all sections, retired and undispatched audit retrieval, pagination, unknown and malformed metadata passed.');
  if (process.argv.includes('--admin-only')) return;
  assert.equal((await worker.dispatchFetch(`${base}/v1/seats/key`)).status, 401);
  response = await worker.dispatchFetch(`${base}/v1/seats/key`, {headers:{Cookie:session}});
  assert.equal(response.status, 200);
  const key = await response.json();
  assert.deepEqual(key, {key_id:'568250167242549743', key:sealedFixture.recipientPublic});
  // The served script seals byte-identically to libsodium; it is evaluated as delivered, with a page-like self.
  response = await worker.dispatchFetch(`${base}/seats.js`);
  assert.match(response.headers.get('Content-Type'), /^text\/javascript/);
  assert.equal(response.headers.get('Content-Security-Policy'), policy);
  const script = await response.text();
  assert.ok(script.includes('Permission is hereby granted') && script.includes('public domain'), 'vendored licenses ship with the code');
  const browser = {crypto: globalThis.crypto};
  new Function('self', script)(browser);
  const {nacl, golemSeal: seal, golemBase64: base64} = browser;
  const lowOrder = new Uint8Array(32);
  lowOrder[0] = 1;
  assert.throws(() => seal(new Uint8Array(1), lowOrder), /invalid public key/);
  const scalar = label => new Uint8Array(createHash('sha256').update(label).digest());
  const recipient = nacl.box.keyPair.fromSecretKey(scalar(sealedFixture.recipientSecret));
  assert.equal(Buffer.from(recipient.publicKey).toString('base64'), sealedFixture.recipientPublic);
  const message = new TextEncoder().encode(sealedFixture.message);
  const deterministic = seal(message, recipient.publicKey, nacl.box.keyPair.fromSecretKey(scalar(sealedFixture.ephemeralSecret)));
  assert.equal(base64.toBase64(deterministic), sealedFixture.sealed, 'byte-identical to libsodium crypto_box_seal');
  const open = text => {
    const sealed = base64.fromBase64(text);
    const ephemeral = sealed.subarray(0, 32);
    const context = browser.golemBlake2b.blake2bInit(24);
    browser.golemBlake2b.blake2bUpdate(context, Uint8Array.from([...ephemeral, ...recipient.publicKey]));
    const opened = nacl.box.open(sealed.subarray(32), browser.golemBlake2b.blake2bFinal(context), ephemeral, recipient.secretKey);
    return opened && new TextDecoder().decode(opened);
  };
  const first = base64.toBase64(seal(message, base64.fromBase64(key.key)));
  const second = base64.toBase64(seal(new TextEncoder().encode('replacement-sign-in'), base64.fromBase64(key.key)));
  const profilePath = `${base}/v1/admin/credential-profiles?repository=${encodeURIComponent(onboardRepo)}`;
  const o = state.onboard;
  const prior = {permission:o.permission, golems:o.golems};
  const profileWorker = createWorker(true);
  const profileCall = (input, overrides = {}, runtime = profileWorker) => runtime.dispatchFetch(profilePath, {
    method: input ? 'POST' : 'GET', headers: {Cookie:operatorCookie, ...(input ? {Origin:router, 'X-Golem-Csrf':csrf, 'X-Golem-Repository':'150', 'Content-Type':'application/json'} : {}), ...overrides},
    ...(input ? {body:JSON.stringify(input)} : {}),
  });
  const counts = [state.enqueueAttempts.length, state.dispatches.length, state.checks.length, state.tags.size, state.secretReads.length, state.seatWrites.length];
  try {
    o.golems = new Map([['credential-task.md', credentialDefinition]]);
    o.permission = 'write';
    assert.equal((await profileCall()).status, 403);
    o.permission = 'admin';
    assert.equal((await profileCall(null, {}, worker)).status, 503, 'storage bound without public key fails closed');
    assert.equal((await profileCall(null, {Cookie:session})).status, 403);
    assert.equal((await profileCall(null, {Authorization:'Bearer valid-fixture-token'})).status, 403);
    o.permissionId = 44;
    assert.equal((await profileCall()).status, 403, 'role but wrong stable identity denied');
    delete o.permissionId;
    o.permissionLogin = 'different-login';
    assert.equal((await profileCall()).status, 403, 'collaborator response has correct ID but a different login');
    delete o.permissionLogin;
    state.membershipLogin = 'different-login';
    assert.equal((await profileCall()).status, 403, 'membership response has correct ID but a different login');
    delete state.membershipLogin;
    const loaded = await profileCall();
    assert.equal(loaded.status, 200);
    assert.equal(loaded.headers.get('Cache-Control'), 'private, no-store');
    const view = await loaded.json();
    assert.equal(view.repository_id, 150);
    assert.deepEqual(view.profiles, []);
    assert.deepEqual(view.declarations, [{golem:'credential-task',profiles:['staging-read']}]);
    const wrap = revision => {
      const clear = new TextEncoder().encode(JSON.stringify([view.repository_id, 'staging-read', revision, sealedFixture.message]));
      try { return {action:'replace', name:'staging-read', revision, key:view.public_key, sealed:base64.toBase64(seal(clear, base64.fromBase64(view.public_key)))}; }
      finally { clear.fill(0); }
    };
    const initial = wrap(view.revision);
    assert.equal((await profileCall(initial, {Origin:'https://outside.invalid'})).status, 403);
    assert.equal((await profileCall(initial, {'X-Golem-Csrf':'bad'})).status, 403);
    assert.equal((await profileCall(initial, {'X-Golem-Repository':'151'})).status, 409);
    assert.equal((await profileCall({...initial, value:sealedFixture.message})).status, 400);
    assert.equal((await profileCall({...initial, name:'LD_PRELOAD'})).status, 409);
    const saved = await profileCall(initial);
    assert.equal(saved.status, 200);
    const returned = await saved.text();
    assert.ok(!returned.includes(initial.sealed) && !returned.includes(sealedFixture.message), 'response is metadata only');
    const created = JSON.parse(returned);
    assert.deepEqual(created.profiles, [{name:'staging-read', grants:[], current_key:true}]);
    const grant = {action:'grant',name:'staging-read',golem:'credential-task',head:view.head,revision:created.revision};
    assert.equal((await profileCall({...grant,head:'f'.repeat(40)})).status, 409);
    assert.equal((await profileCall({...grant,golem:'ordinary'})).status, 409);
    o.permission = 'write';
    assert.equal((await profileCall(grant)).status, 403, 'privilege loss checked on mutation');
    o.permission = 'admin';
    const grants = await Promise.all([profileCall(grant), profileCall(grant)]);
    assert.deepEqual(grants.map(response => response.status).sort(), [200,409], 'concurrent revisions cannot both commit');
    const granted = await grants.find(response => response.status === 200).json();
    assert.deepEqual(granted.profiles[0].grants, [{golem:'credential-task',head:view.head}]);
    assert.equal((await profileCall(grant)).status, 409, 'stale revision cannot replay');
    const replaced = await (await profileCall(wrap(granted.revision))).json();
    assert.deepEqual(replaced.profiles[0].grants, [], 'replacement does not restore grants');
    const regranted = await (await profileCall({...grant, revision:replaced.revision})).json();
    const revoked = await (await profileCall({action:'revoke',name:grant.name,golem:grant.golem,revision:regranted.revision})).json();
    assert.deepEqual(revoked.profiles[0].grants, []);
    const deleted = await (await profileCall({action:'delete',name:grant.name,revision:revoked.revision})).json();
    assert.deepEqual(deleted.profiles, []);
    assert.equal((await profileCall(initial)).status, 409, 'deletion never revives the first revision');
    const recreated = await (await profileCall(wrap(deleted.revision))).json();
    assert.deepEqual(recreated.profiles[0].grants, [], 're-created profile never inherits a grant');
    const final = await (await profileCall()).text();
    assert.ok(!final.includes(initial.sealed) && !final.includes(sealedFixture.message));
    assert.deepEqual([state.enqueueAttempts.length, state.dispatches.length, state.checks.length, state.tags.size, state.secretReads.length, state.seatWrites.length], counts);
    console.log('Credential profiles: authenticated admin, sealed upload, stale and cross-role refusal, grant, rotation, revoke, delete; no dispatch or seat access.');
  } finally {
    Object.assign(o, prior);
    delete o.permissionId;
    delete o.permissionLogin;
    delete state.membershipLogin;
    await profileWorker.dispose();
  }
  await credentialExecution({operatorCookie, csrf, router, base64, seal, open});
  assert.notEqual(first.slice(0, 44), second.slice(0, 44), 'fresh ephemeral key per seal');
  assert.equal(open(first), sealedFixture.message);
  // Writes: same origin, a session, its CSRF token, a valid request and the current key.
  const post = (path, body, change = {}) => {
    const headers = {'Content-Type':'application/json', Origin:router, Cookie:session, 'X-Golem-Csrf':csrf, ...change};
    for (const name of Object.keys(headers)) if (headers[name] === undefined) delete headers[name];
    return worker.dispatchFetch(`${base}${path}`, {method:'POST', body:typeof body === 'string' ? body : JSON.stringify(body), headers});
  };
  const registration = {provider:'openai-codex', key_id:key.key_id, encrypted_value:first};
  const writesBefore = state.seatWrites.length;
  for (const [path, body, change, status, why] of [
    ['/v1/seats', registration, {'X-Golem-Csrf':undefined}, 403, 'missing CSRF token'],
    ['/v1/seats', registration, {'X-Golem-Csrf':'0'.repeat(64)}, 403, 'wrong CSRF token'],
    ['/v1/seats', registration, {Origin:'https://evil.invalid'}, 403, 'foreign origin'],
    ['/v1/seats', registration, {Origin:undefined}, 403, 'missing origin'],
    ['/v1/seats', registration, {Cookie:undefined}, 401, 'no session'],
    ['/v1/seats', registration, {Cookie:tampered}, 401, 'tampered session'],
    ['/v1/seats', {...registration, provider:'openai'}, {}, 400, 'bad provider'],
    ['/v1/seats', {...registration, encrypted_value:'not base64!'}, {}, 400, 'not base64'],
    ['/v1/seats', {...registration, extra:true}, {}, 400, 'unknown field'],
    ['/v1/seats', {...registration, key_id:'1'}, {}, 409, 'stale key'],
    ['/v1/seats', 'x'.repeat(70_000), {}, 413, 'oversized body'],
  ]) {
    response = await post(path, body, change);
    assert.equal(response.status, status, why);
    assert.ok(!(await response.text()).includes(first), `${why}: never echoes the value`);
  }
  state.removedMembers.add('member');
  assert.equal((await post('/v1/seats', registration)).status, 403, 'a session outliving membership cannot write');
  state.removedMembers.delete('member');
  assert.equal(state.seatWrites.length, writesBefore, 'refused requests never write');
  const variablesBeforeSeat = state.variableWrites.length;
  assert.equal((await post('/v1/seats/preferred', {provider:'openai-codex'})).status, 409, 'no seat at that provider');
  assert.equal(state.variableWrites.length, variablesBeforeSeat, 'a refused preference never writes');
  response = await post('/v1/seats', registration);
  assert.equal(response.status, 200);
  const registered = await response.text();
  assert.deepEqual(JSON.parse(registered), {seat:'SEAT_MEMBER__OPENAI_CODEX', replaced:false});
  assert.ok(!registered.includes(first));
  assert.deepEqual(state.seatWrites.at(-1), {name:'SEAT_MEMBER__OPENAI_CODEX', body:{encrypted_value:first, key_id:key.key_id}}, 'exact ciphertext relayed');
  assert.equal(open(state.seatWrites.at(-1).body.encrypted_value), sealedFixture.message);
  response = await post('/v1/seats', {...registration, encrypted_value:second});
  assert.equal(response.status, 200);
  assert.deepEqual(await response.json(), {seat:'SEAT_MEMBER__OPENAI_CODEX', replaced:true}, 'registering again replaces');
  assert.deepEqual(state.seatWrites.slice(writesBefore).map(write => write.name), ['SEAT_MEMBER__OPENAI_CODEX', 'SEAT_MEMBER__OPENAI_CODEX']);
  assert.equal(open(state.seatWrites.at(-1).body.encrypted_value), 'replacement-sign-in');
  html = await page();
  assert.match(html, /<li data-seat="openai-codex">/);
  // Preferred seat: only a provider the person has a seat at; created once, then updated.
  const variableWrites = state.variableWrites.length;
  assert.equal((await post('/v1/seats/preferred', {provider:'other'})).status, 400);
  assert.equal((await post('/v1/seats/preferred', {provider:'anthropic'}, {'X-Golem-Csrf':'0'.repeat(64)})).status, 403);
  assert.equal(state.variableWrites.length, variableWrites, 'refused preferences never write');
  response = await post('/v1/seats/preferred', {provider:'anthropic'});
  assert.equal(response.status, 200);
  assert.deepEqual(state.variableWrites.slice(variableWrites).map(write => write.method), ['PATCH', 'POST'], 'created when missing');
  assert.deepEqual(state.variableWrites.at(-1).body, {name:'SEAT_PREFERRED_MEMBER', value:'anthropic'});
  response = await post('/v1/seats/preferred', {provider:'openai-codex'});
  assert.equal(response.status, 200);
  assert.equal(state.variableWrites.at(-1).method, 'PATCH', 'updated when present');
  assert.equal(state.variables.get('SEAT_PREFERRED_MEMBER'), 'openai-codex');
  assert.match(await page(), /<option value="openai-codex" selected>/);
  console.log('Seat registration: OAuth state/membership/session, own seats only, CSRF/origin, libsodium-identical sealing, exact relay, replacement and preferred seat passed.');
}
