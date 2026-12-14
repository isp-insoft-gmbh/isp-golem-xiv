// Real receive-pack, no network or production credentials. Interpose a writer after discovery.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {deleteLeasedBranch} from '../src/runtime.js';
const dir = mkdtempSync(join(tmpdir(),'golem-lease-'));
const git = (args,input) => execFileSync('git',['--git-dir',dir,'-c','user.name=fixture','-c','user.email=fixture@example.invalid',...args],{cwd:dir,input,stdio:['pipe','pipe','pipe']});
const ref = 'refs/heads/golem/test';
const oldFetch = globalThis.fetch;
try {
  git(['init','--bare','--object-format=sha1','--initial-branch=trunk','.']);
  const tree = git(['mktree'],'').toString().trim();
  const head = git(['commit-tree',tree,'-m','old']).toString().trim();
  const changed = git(['commit-tree',tree,'-p',head,'-m','new']).toString().trim();
  git(['update-ref',ref,head]);
  let race = true, posts = 0;
  globalThis.fetch = async (url, init) => {
    assert.equal(init.redirect,'manual');
    assert.equal(new URL(url).origin,'https://github.com');
    const adv = init.method === 'GET';
    if (!adv) { posts++; if (race) git(['update-ref',ref,changed,head]); }
    const args = ['receive-pack','--stateless-rpc',...(adv ? ['--advertise-refs'] : []),'.'];
    const body = git(args,init.body);
    return new Response(adv ? Buffer.concat([Buffer.from('001f# service=git-receive-pack\n0000'),body]) : body,{headers:{'content-type':`application/x-git-receive-pack-${adv?'advertisement':'result'}`}});
  };
  const retire = () => deleteLeasedBranch('isp-insoft-gmbh/fixture','golem/test',head,'fixture');
  await assert.rejects(retire(),/lease rejected/);
  assert.equal(git(['rev-parse',ref]).toString().trim(),changed);
  assert.equal(await retire(),false); assert.equal(posts,1);
  race = false; git(['update-ref',ref,head,changed]);
  assert.equal(await retire(),true); assert.equal(posts,2);
  assert.equal(git(['for-each-ref','--format=%(refname)',ref]).toString(),'');
} finally { globalThis.fetch = oldFetch; rmSync(dir,{recursive:true,force:true}); }
