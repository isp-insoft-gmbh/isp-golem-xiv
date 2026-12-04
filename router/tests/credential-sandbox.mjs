// Optional Linux proof: actual production entrypoint under bubblewrap with a fake harness and no network.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {createHash} from 'node:crypto';
import {mkdir, mkdtemp, realpath, rm, writeFile, readdir} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';

export async function proveCredentialSandbox(value) {
  const root = await mkdtemp(join(tmpdir(), 'golem-credential-entrypoint-'));
  try {
    const tools = join(root, 'tools'), workspace = join(root, 'workspace'), fixture = join(root, 'claude-entry');
    await mkdir(tools); await mkdir(workspace);
    await writeFile(join(tools, 'paths'), JSON.stringify({paths:''}));
    const digest = createHash('sha256').update(value).digest('hex');
    // No value in the fixture. The child checks the expected hash, then tries to export raw
    // and transformed representations to both output streams and the read-only workspace.
    await writeFile(fixture, `#!/bin/sh
set -eu
[ -z "\${GOLEM_CREDENTIAL_PRIVATE_KEY+x}" ]
[ -z "\${GOLEM_APP_PRIVATE_KEY+x}" ]
[ -z "\${ACTIONS_ID_TOKEN_REQUEST_TOKEN+x}" ]
[ -z "\${ACTIONS_ID_TOKEN_REQUEST_URL+x}" ]
[ "$(printf '%s' "$GOLEM_PROFILE_STAGING_READ" | sha256sum | cut -d ' ' -f 1)" = '${digest}' ]
IFS= read -r prompt
[ "$prompt" = 'synthetic pinned task' ]
if (printf '%s' "$GOLEM_PROFILE_STAGING_READ" >/workspace/unsafe-output) 2>/dev/null; then exit 90; fi
printf '%s' "$GOLEM_PROFILE_STAGING_READ"
printf '%s' "$GOLEM_PROFILE_STAGING_READ" | base64 >&2
`, {mode:0o700});
    const node = await realpath(process.execPath);
    const source = fileURLToPath(new URL('../../runner/container.cjs',import.meta.url));
    const sandbox = ['--unshare-all','--die-with-parent','--clearenv','--proc','/proc','--dev','/dev','--tmpfs','/tmp',
      '--ro-bind','/usr','/usr','--symlink','usr/bin','/bin','--symlink','usr/lib','/lib','--symlink','usr/lib','/lib64',
      '--ro-bind',workspace,'/workspace','--ro-bind',tools,'/target-tools','--tmpfs','/home/agent','--dir','/opt/golem',
      '--ro-bind',source,'/opt/golem/container.cjs','--ro-bind',fixture,'/opt/golem/claude-entry','--ro-bind',node,'/opt/golem/node',
      '--setenv','GOLEM_WRITABLE','1','--setenv','GOLEM_CREDENTIAL_FRAME','1',
      '--setenv','GOLEM_CREDENTIAL_PRIVATE_KEY','synthetic-host-only','--setenv','GOLEM_APP_PRIVATE_KEY','synthetic-host-only',
      '--setenv','ACTIONS_ID_TOKEN_REQUEST_TOKEN','synthetic-host-only','--setenv','ACTIONS_ID_TOKEN_REQUEST_URL','https://fixture.invalid',
      '/opt/golem/node','/opt/golem/container.cjs'];
    async function check(env, expected) {
      const result = await new Promise((resolve,reject) => {
        const child = spawn('bwrap',sandbox,{stdio:['pipe','pipe','pipe'],timeout:10000});
        let bytes = 0;
        for (const stream of [child.stdout,child.stderr]) stream.on('data',chunk => { bytes += chunk.length; });
        child.stdin.on('error',reject); child.on('error',reject);
        child.on('close',code => resolve({code,bytes}));
        child.stdin.end(JSON.stringify({env,prompt:'synthetic pinned task\n'}));
      });
      assert.equal(result.code,expected,'credential entrypoint exit status');
      assert.equal(result.bytes,0,'no credential or transformed output reaches host stdout/stderr');
      assert.deepEqual(await readdir(workspace),[],'no file written to host workspace');
    }
    await check({GOLEM_PROFILE_STAGING_READ:value},0);
    await check({PATH:value},64);
  } finally { await rm(root,{recursive:true,force:true}); }
}
