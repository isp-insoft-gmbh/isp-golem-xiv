#!/usr/bin/env nu
# Stands in for gh, production health and Node in tools/rollout-test.nu.
# It keeps a small model of both repositories in the JSON file GOLEM_ROLLOUT_WORLD: refs, commits
# with their files, pull requests, workflow runs with jobs and logs, and the production variable.
# Writes that GitHub would follow with workflows start them, already finished, so every wait in
# tools/rollout.nu resolves on its first poll. Faults listed in `faults` make one thing go wrong.
const CODE = "isp-insoft-gmbh/isp-golem-xiv"
const OPS = "isp-insoft-gmbh/isp-golem-xiv-ops"

def lookup [record: record, key: string] { $record | transpose key value | where key == $key | get -o 0.value }

def new-id [world: record, salt: string] {
  let id = $"($world.counter)-($salt)" | hash sha256 | str substring 0..39
  {world: ($world | merge {counter: ($world.counter + 1)}), id: $id}
}

def blob-id [base64: string] { $base64 | hash sha256 | str substring 0..39 }

def repo [world: record, name: string] { lookup $world.repos $name }

def with-repo [world: record, name: string, repo: record] {
  $world | merge {repos: ($world.repos | merge {($name): $repo})}
}

def files-of [repo: record, commit: string] { lookup $repo.commits $commit | get -o files }

def fault [world: record, name: string] { $name in $world.faults }

def ok [world: record, value] { {world: $world, out: ($value | to json --raw), err: "", code: 0} }

def fail [world: record, message: string] { {world: $world, out: "", err: $"gh: ($message)", code: 1} }

def run-record [world: record, fields: record] {
  let made = new-id $world run
  let id = $made.world.counter * 1000
  let jobs = $fields.jobs | enumerate | each {|j| $j.item | insert id ($id + $j.index + 1) }
  let run = {
    id: $id, status: completed, conclusion: success, run_attempt: 1, display_title: $fields.workflow
    created_at: (date now | date to-timezone UTC | format date "%Y-%m-%dT%H:%M:%SZ")
    path: $".github/workflows/($fields.workflow)", event: push
  } | merge ($fields | reject jobs logs) | insert jobs $jobs
  let logs = $fields.logs | enumerate | reduce --fold {} {|l, acc| $acc | merge {($"($id + $l.index + 1)"): $l.item} }
  {world: $made.world, run: $run, logs: $logs}
}

def add-run [world: record, name: string, fields: record] {
  let made = run-record $world ($fields | default [] jobs | default [] logs)
  let repo = repo $made.world $name
  let repo = $repo | merge {runs: ($repo.runs ++ [$made.run]), logs: ($repo.logs | merge $made.logs)}
  with-repo $made.world $name $repo
}

# The deploy workflow's jobs and logs for `sha`. Its deploy job reads the production pin when it
# runs and skips a revision that is no longer trunk, as on a rerun after trunk moved.
def deploy-fields [world: record, sha: string] {
  let variable = lookup (repo $world $CODE).variables CREDENTIAL_WORKFLOW_SHA
  let superseded = (fault $world deploy-superseded) or (lookup (repo $world $CODE).refs heads/trunk) != $sha
  let deployed = if $superseded { "Skip superseded trunk revision" } else { $"Deployed isp-golem-xiv at ($sha)" }
  let pin = if (fault $world deploy-stale-pin) { "0" | fill --character 0 --width 40 } else { $variable }
  let log = [
    "2026-12-20T10:00:00.0000000Z ##[group]Run current=$(git ls-remote origin refs/heads/trunk | cut -f1)"
    '2026-12-20T10:00:00.0000000Z   echo "Skip superseded trunk revision"'
    "2026-12-20T10:00:00.0000000Z env:"
    "2026-12-20T10:00:00.0000000Z   CLOUDFLARE_API_TOKEN: ***"
    $"2026-12-20T10:00:00.0000000Z   CREDENTIAL_WORKFLOW_SHA: ($pin)"
    $"2026-12-20T10:00:01.0000000Z ($deployed)"
  ] | str join "\n"
  {
    workflow: deploy.yml, head_sha: $sha, head_branch: trunk, logs: ["validated" $log]
    jobs: [{name: validate, conclusion: success, steps: []} {name: deploy, conclusion: success, steps: []}]
  }
}

# A deploy that ran for the current trunk updates /health.
def deployed [world: record, sha: string] {
  let current = (lookup (repo $world $CODE).refs heads/trunk) == $sha
  if (fault $world health-stale) or not $current { $world } else { $world | merge {health: $sha} }
}

# A trunk move starts the push workflows of that repository.
def trunk-moved [world: record, name: string, sha: string] {
  if $name == $CODE {
    let world = add-run $world $CODE {workflow: ci.yml, head_sha: $sha, head_branch: trunk, jobs: [{name: ci, conclusion: success, steps: []}]}
    deployed (add-run $world $CODE (deploy-fields $world $sha)) $sha
  } else {
    let hit = fault $world image-cache-hit
    let steps = [
      {name: "Look for the cached agent image", conclusion: success}
      {name: "Build the agent image", conclusion: (if $hit { "skipped" } else { "success" })}
    ]
    let log = if $hit { "2026-12-20T10:00:00.0000000Z Cache hit" } else { "2026-12-20T10:00:00.0000000Z golem image: no usable cache, building\n2026-12-20T10:03:00.0000000Z golem image: built, cached" }
    let world = add-run $world $OPS {workflow: ci.yml, head_sha: $sha, head_branch: trunk, jobs: [{name: ci, conclusion: success, steps: []}]}
    add-run $world $OPS {workflow: agent-image.yml, head_sha: $sha, head_branch: trunk, jobs: [{name: warm, conclusion: success, steps: $steps}], logs: [$log]}
  }
}

def new-commit [world: record, name: string, parents: list, files: record, message: string] {
  let made = new-id $world commit
  let repo = repo $made.world $name
  let repo = $repo | merge {commits: ($repo.commits | merge {($made.id): {parents: $parents, files: $files, message: $message}})}
  {world: (with-repo $made.world $name $repo), id: $made.id}
}

def set-ref [world: record, name: string, ref: string, sha: string] {
  let repo = repo $world $name
  let world = with-repo $world $name ($repo | merge {refs: ($repo.refs | merge {($ref): $sha})})
  if $ref == "heads/trunk" { trunk-moved $world $name $sha } else { $world }
}

def ancestry [repo: record, from: string] {
  mut chain = [$from]
  loop {
    let parent = lookup $repo.commits ($chain | last) | get -o parents.0
    if $parent == null { break }
    $chain ++= [$parent]
  }
  $chain
}

def pull-rest [repo: record, pr: record] {
  let head = if $pr.merged { $pr.head_sha } else { lookup $repo.refs $"heads/($pr.head_ref)" | default $pr.head_sha }
  {
    number: $pr.number, state: (if $pr.state == "OPEN" { "open" } else { "closed" }), merged: $pr.merged
    merge_commit_sha: $pr.merge_commit_sha, merged_at: (if $pr.merged { "2026-12-20T10:00:00Z" } else { null })
    html_url: $"https://github.com/pulls/($pr.number)"
    head: {ref: $pr.head_ref, sha: $head}, base: {ref: $pr.base_ref}
  }
}

def update-pull [world: record, name: string, number: int, change: closure] {
  let repo = repo $world $name
  with-repo $world $name ($repo | merge {pulls: ($repo.pulls | each {|p| if $p.number == $number { do $change $p } else { $p } })})
}

def handle-repo [world: record, name: string, method: string, rest: string, query: record, body] {
  let repo = repo $world $name
  if $repo == null { return (fail $world "Not Found (HTTP 404)") }
  let match = {|pattern| $rest | parse --regex $pattern | get -o 0 }
  if (do $match '^git/refs/(?<ref>.+)$') != null and $method == DELETE {
    let ref = (do $match '^git/refs/(?<ref>.+)$').ref
    if (lookup $repo.refs $ref) == null { return (fail $world "Reference does not exist (HTTP 422)") }
    if (fault $world branch-delete-fails) { return (fail $world "Resource not accessible by integration (HTTP 403)") }
    return (ok (with-repo $world $name ($repo | merge {refs: ($repo.refs | reject $ref)})) null)
  }
  if (do $match '^git/ref/(?<ref>.+)$') != null {
    let sha = lookup $repo.refs (do $match '^git/ref/(?<ref>.+)$').ref
    if $sha == null { return (fail $world "Not Found (HTTP 404)") }
    return (ok $world {object: {sha: $sha, type: commit}})
  }
  if (do $match '^git/matching-refs/(?<prefix>.+)$') != null {
    let prefix = (do $match '^git/matching-refs/(?<prefix>.+)$').prefix
    return (ok $world ($repo.refs | transpose ref sha | where {|r| $r.ref | str starts-with $prefix } | each {|r| {ref: $"refs/($r.ref)", object: {sha: $r.sha, type: (if ($r.ref | str starts-with tags/) { "tag" } else { "commit" })}} }))
  }
  if $rest == "git/refs" and $method == POST {
    let ref = $body.ref | str replace "refs/" ""
    if (lookup $repo.refs $ref) != null { return (fail $world "Reference already exists (HTTP 422)") }
    let world = set-ref $world $name $ref $body.sha
    let world = if ($ref | str starts-with tags/) {
      let tag = $ref | str replace tags/ ""
      let target = (lookup $repo.tags $body.sha).object.sha
      add-run $world $name {workflow: release.yml, head_sha: $target, head_branch: $tag, conclusion: (if (fault $world release-fails) { "failure" } else { "success" }), jobs: [{name: release, conclusion: success, steps: []}]}
    } else { $world }
    return (ok $world {ref: $body.ref, object: {sha: $body.sha}})
  }
  if $rest == "git/tags" and $method == POST {
    let made = new-id $world tag
    let repo = repo $made.world $name
    let tag = {sha: $made.id, tag: $body.tag, message: $body.message, tagger: $body.tagger?, object: {sha: $body.object, type: commit}}
    return (ok (with-repo $made.world $name ($repo | merge {tags: ($repo.tags | merge {($made.id): $tag})})) $tag)
  }
  if (do $match '^git/tags/(?<sha>[0-9a-f]+)$') != null {
    return (ok $world (lookup $repo.tags (do $match '^git/tags/(?<sha>[0-9a-f]+)$').sha))
  }
  if $rest == "git/blobs" and $method == POST {
    let id = blob-id $body.content
    return (ok ($world | merge {blobs: ($world.blobs | merge {($id): $body.content})}) {sha: $id})
  }
  if $rest == "git/trees" and $method == POST {
    let base = lookup $world.trees $body.base_tree
    let files = $body.tree | reduce --fold $base {|entry, files| $files | merge {($entry.path): $entry.sha} }
    let made = new-id $world tree
    return (ok ($made.world | merge {trees: ($made.world.trees | merge {($made.id): $files})}) {sha: $made.id})
  }
  if (do $match '^git/blobs/(?<sha>[0-9a-f]+)$') != null and $method == GET {
    let sha = (do $match '^git/blobs/(?<sha>[0-9a-f]+)$').sha
    let content = lookup $world.blobs $sha
    if $content == null { return (fail $world "Not Found (HTTP 404)") }
    return (ok $world {sha: $sha, encoding: base64, content: ($content | split chars | chunks 60 | each {|c| $c | str join } | str join "\n")})
  }
  if (do $match '^git/trees/(?<sha>[0-9a-f]+)$') != null and $method == GET {
    let id = (do $match '^git/trees/(?<sha>[0-9a-f]+)$').sha
    let files = lookup $world.trees $id
    if $files == null { return (fail $world "Not Found (HTTP 404)") }
    let modes = lookup ($world.tree_modes? | default {}) $id | default {}
    let blobs = $files | transpose path sha | each {|f| {path: $f.path, mode: (lookup $modes $f.path | default "100644"), type: blob, sha: $f.sha} }
    # Recursive listings include every directory, whose ID changes with anything below it.
    let dirs = $blobs | get path | each {|p| $p | path dirname } | where {|d| $d != "" } | uniq | each {|d|
      let below = $blobs | where {|b| $b.path | str starts-with $"($d)/" } | to json --raw
      {path: $d, mode: "040000", type: tree, sha: ($below | hash sha256 | str substring 0..39)}
    }
    return (ok $world {truncated: (fault $world tree-truncated), tree: ($dirs ++ $blobs)})
  }
  if $rest == "git/commits" and $method == POST {
    let made = new-commit $world $name $body.parents (lookup $world.trees $body.tree) $body.message
    return (ok $made.world {sha: $made.id})
  }
  if (do $match '^git/commits/(?<sha>[0-9a-f]+)$') != null {
    let sha = (do $match '^git/commits/(?<sha>[0-9a-f]+)$').sha
    let commit = lookup $repo.commits $sha
    # Git tree IDs are content hashes: commits with the same files and modes share their tree.
    # A commit's optional `modes` (path: mode) overrides the default 100644.
    let modes = $commit.modes? | default {}
    let tree = [($commit.files | transpose path blob | sort-by path) ($modes | transpose path mode | sort-by path)] | to json --raw | hash sha256 | str substring 0..39
    let world = $world | merge {trees: ($world.trees | merge {($tree): $commit.files}), tree_modes: ($world.tree_modes? | default {} | merge {($tree): $modes})}
    return (ok $world {sha: $sha, tree: {sha: $tree}, parents: ($commit.parents | each {|p| {sha: $p} })})
  }
  if (do $match '^contents/(?<path>.+)$') != null {
    let path = (do $match '^contents/(?<path>.+)$').path
    if $method == PUT {
      let head = lookup $repo.refs $"heads/($body.branch)"
      let files = files-of $repo $head
      if (lookup $files $path) != $body.sha { return (fail $world "sha does not match (HTTP 409)") }
      let id = blob-id $body.content
      let world = $world | merge {blobs: ($world.blobs | merge {($id): $body.content})}
      let made = new-commit $world $name [$head] ($files | merge {($path): $id}) $body.message
      return (ok (set-ref $made.world $name $"heads/($body.branch)" $made.id) {content: {sha: $id}, commit: {sha: $made.id}})
    }
    let files = files-of $repo $query.ref
    let blob = if $files == null { null } else { lookup $files $path }
    if $blob == null { return (fail $world "Not Found (HTTP 404)") }
    # GitHub wraps base64 content at 60 characters.
    let content = lookup $world.blobs $blob | split chars | chunks 60 | each {|c| $c | str join } | str join "\n"
    return (ok $world {type: file, encoding: base64, sha: $blob, content: $content})
  }
  if (do $match '^compare/(?<base>[0-9a-f]+)\.\.\.(?<head>[0-9a-f]+)$') != null {
    let range = do $match '^compare/(?<base>[0-9a-f]+)\.\.\.(?<head>[0-9a-f]+)$'
    let chain = ancestry $repo $range.head
    let ahead = $chain | enumerate | where item == $range.base | get -o 0.index
    if $ahead == null { return (ok $world {status: diverged, ahead_by: 0, behind_by: 1, files: []}) }
    let before = files-of $repo $range.base
    let after = files-of $repo $range.head
    let paths = ($before | columns) ++ ($after | columns) | uniq | where {|p| (lookup $before $p) != (lookup $after $p) }
    # GitHub lists at most 300 files, in no order a client may rely on; this mock lists them in
    # reverse, so its cap drops .github/ first.
    let listed = $paths | sort --reverse | first 300 | each {|p| {filename: $p} }
    return (ok $world {status: (if $ahead == 0 { "identical" } else { "ahead" }), ahead_by: $ahead, behind_by: 0, files: $listed})
  }
  if $rest == "pulls" and $method == GET {
    let branch = $query.head | split row ":" | last
    return (ok $world ($repo.pulls | where head_ref == $branch | each {|p| pull-rest $repo $p }))
  }
  if $rest == "pulls" and $method == POST {
    let number = ($repo.pulls | length) + 100
    let pr = {number: $number, state: OPEN, merged: false, merge_commit_sha: null, head_ref: $body.head, head_sha: (lookup $repo.refs $"heads/($body.head)"), base_ref: $body.base, merge_state: CLEAN, threads: [], reviews: []}
    return (ok (with-repo $world $name ($repo | merge {pulls: ($repo.pulls ++ [$pr])})) (pull-rest $repo $pr))
  }
  if (do $match '^pulls/(?<n>\d+)/merge$') != null {
    let number = (do $match '^pulls/(?<n>\d+)/merge$').n | into int
    if (fault $world merge-put-fails) { return (fail $world "Pull Request is not mergeable (HTTP 405)") }
    let pr = $repo.pulls | where number == $number | get 0
    let head = lookup $repo.refs $"heads/($pr.head_ref)"
    if $body.sha != $head { return (fail $world "Head branch was modified. Review and try the merge again. (HTTP 409)") }
    if $body.merge_method != squash { return (fail $world "merge method not allowed (HTTP 405)") }
    let trunk = lookup $repo.refs heads/trunk
    let made = new-commit $world $name [$trunk] (files-of $repo $head) $"squash #($number)"
    let world = set-ref $made.world $name heads/trunk $made.id
    let world = update-pull $world $name $number {|p| $p | merge {state: MERGED, merged: true, merge_commit_sha: $made.id, head_sha: $head} }
    # The merge happened, but its answer never arrived.
    if (fault $world merge-answer-lost) { return (fail $world "Bad Gateway (HTTP 502)") }
    return (ok $world {sha: $made.id, merged: true})
  }
  if (do $match '^pulls/(?<n>\d+)$') != null {
    let number = (do $match '^pulls/(?<n>\d+)$').n | into int
    return (ok $world (pull-rest $repo ($repo.pulls | where number == $number | get 0)))
  }
  if (do $match '^commits/(?<sha>[0-9a-f]+)/check-runs$') != null {
    let sha = (do $match '^commits/(?<sha>[0-9a-f]+)/check-runs$').sha
    let conclusion = lookup $world.checks $sha | default success
    let check = if $conclusion == pending { {status: in_progress, conclusion: null} } else { {status: completed, conclusion: $conclusion} }
    # Fault: more check runs than one page lists; only the count matters here.
    let total = if (fault $world checks-paged) { 101 } else { 1 }
    return (ok $world {total_count: $total, check_runs: [({name: ci, head_sha: $sha, app: {slug: github-actions}} | merge $check)]})
  }
  if (do $match '^actions/workflows/(?<wf>[^/]+)/dispatches$') != null {
    let trunk = lookup $repo.refs heads/trunk
    let delivery = ($body.inputs.request | from json).delivery_id
    let credential = if (fault $world probe-credential-ran) { "success" } else { "skipped" }
    let world = add-run $world $name {
      workflow: credential-runner.yml, head_sha: $trunk, head_branch: trunk, event: workflow_dispatch
      display_title: $"credential ($delivery)", conclusion: (if (fault $world probe-fails) { "failure" } else { "success" })
      jobs: [{name: credential, conclusion: $credential, steps: []} {name: identity_probe, conclusion: success, steps: []}]
    }
    let run = (repo $world $name).runs | last
    let details = if (fault $world dispatch-without-id) { {} } else { {workflow_run_id: $run.id} }
    return (ok $world $details)
  }
  if (do $match '^actions/workflows/(?<wf>[^/]+)/runs$') != null {
    let workflow = (do $match '^actions/workflows/(?<wf>[^/]+)/runs$').wf
    let runs = $repo.runs | where workflow == $workflow
      | where {|r| ($query.head_sha? == null or $r.head_sha == $query.head_sha) and ($query.branch? == null or $r.head_branch == $query.branch) and ($query.event? == null or $r.event == $query.event) }
    return (ok $world {workflow_runs: ($runs | reject jobs)})
  }
  if (do $match '^actions/runs/(?<id>\d+)/rerun$') != null and $method == POST {
    let id = (do $match '^actions/runs/(?<id>\d+)/rerun$').id | into int
    let old = $repo.runs | where id == $id | get 0
    if $old.workflow != deploy.yml { return (fail $world "mock reruns only deploy runs") }
    # The next attempt of the same run, with new jobs that read the production pin anew.
    let made = run-record $world (deploy-fields $world $old.head_sha)
    let rerun = $old | merge {run_attempt: ($old.run_attempt + 1), status: completed, conclusion: success, jobs: $made.run.jobs}
    let repo = repo $made.world $name
    let runs = $repo.runs | each {|r| if $r.id == $id { $rerun } else { $r } }
    return (ok (deployed (with-repo $made.world $name ($repo | merge {runs: $runs, logs: ($repo.logs | merge $made.logs)})) $old.head_sha) null)
  }
  if (do $match '^actions/runs/(?<id>\d+)/jobs$') != null {
    let id = (do $match '^actions/runs/(?<id>\d+)/jobs$').id | into int
    return (ok $world {jobs: ($repo.runs | where id == $id | get 0.jobs)})
  }
  if (do $match '^actions/runs/(?<id>\d+)$') != null {
    let id = (do $match '^actions/runs/(?<id>\d+)$').id | into int
    return (ok $world ($repo.runs | where id == $id | get 0 | reject jobs))
  }
  if (do $match '^actions/jobs/(?<id>\d+)/logs$') != null {
    return {world: $world, out: (lookup $repo.logs (do $match '^actions/jobs/(?<id>\d+)/logs$').id), err: "", code: 0}
  }
  if (do $match '^environments/production/variables/(?<v>[A-Z_]+)$') != null {
    let variable = (do $match '^environments/production/variables/(?<v>[A-Z_]+)$').v
    if $method == PATCH {
      return (ok (with-repo $world $name ($repo | merge {variables: ($repo.variables | merge {($variable): $body.value})})) null)
    }
    let value = lookup $repo.variables $variable
    if $value == null { return (fail $world "Not Found (HTTP 404)") }
    return (ok $world {name: $variable, value: $value})
  }
  fail $world $"mock has no route for ($method) repos/($name)/($rest)"
}

def handle-graphql [world: record, fields: record] {
  let name = $"($fields.owner)/($fields.name)"
  let repo = repo $world $name
  let pr = $repo.pulls | where number == ($fields.number | into int) | get 0
  let rest = pull-rest $repo $pr
  # Like GitHub: the first page of 100 with the total count, and only the review states the
  # query asks for.
  let page = {|nodes| {totalCount: ($nodes | length), nodes: ($nodes | first 100)} }
  let decisive = $fields.query | str contains "reviews(first: 100, states: [APPROVED, CHANGES_REQUESTED, DISMISSED])"
  let reviews = if $decisive { $pr.reviews | where state in [APPROVED CHANGES_REQUESTED DISMISSED] } else { $pr.reviews }
  ok $world {data: {repository: {pullRequest: {
    state: $pr.state, headRefOid: $rest.head.sha, baseRefName: $pr.base_ref, mergeStateStatus: $pr.merge_state
    reviewThreads: (do $page $pr.threads)
    reviews: (do $page $reviews)
  }}}}
}

def handle-gh [world: record, args: list] {
  mut method = "GET"
  mut path = ""
  mut fields = {}
  mut flags = []
  mut index = 1
  while $index < ($args | length) {
    let arg = $args | get $index
    if $arg in ["--method" "-X"] {
      $method = $args | get ($index + 1)
      $index += 2
    } else if $arg in ["-f" "-F"] {
      let pair = $args | get ($index + 1) | split row --number 2 "="
      $fields = $fields | merge {($pair.0): $pair.1}
      $index += 2
    } else if $arg == "--input" {
      $index += 2
    } else if ($arg | str starts-with "-") {
      $flags ++= [$arg]
      $index += 1
    } else {
      $path = $arg
      $index += 1
    }
  }
  let input = $env.GOLEM_ROLLOUT_MOCK_INPUT? | default ""
  let body = if ($input | is-empty) { null } else { $input | from json }
  let world = if $method != GET { $world | merge {calls: ($world.calls ++ [{method: $method, path: $path, body: $body}])} } else { $world }
  if $path == "graphql" { return (handle-graphql $world $fields) }
  if $path == "user" { return (ok $world {login: $world.operator, id: 7}) }
  # Test controls, never GitHub routes: a commit with its parent's files, and a trunk move onto one.
  if $path in ["mock/commit" "mock/move-trunk"] {
    let parent = $body.parent? | default (lookup (repo $world $body.repo).refs heads/trunk)
    let made = new-commit $world $body.repo [$parent] (files-of (repo $world $body.repo) $parent) "test commit"
    let world = if $path == "mock/move-trunk" { set-ref $made.world $body.repo heads/trunk $made.id } else { $made.world }
    return (ok $world {sha: $made.id})
  }
  let split = $path | split row --number 2 "?"
  let query = $split.1? | default "" | split row "&" | where {|kv| $kv != "" } | each {|kv| $kv | split row --number 2 "=" }
    | reduce --fold {} {|kv, all| $all | merge {($kv.0): ($kv.1? | default "")} }
  let route = $split.0 | parse --regex '^repos/(?<owner>[^/]+)/(?<name>[^/]+)/(?<rest>.+)$' | get -o 0
  if $route == null { return (fail $world $"mock has no route for ($path)") }
  let result = handle-repo $world $"($route.owner)/($route.name)" $method $route.rest $query $body
  if "--paginate" in $flags and "--slurp" in $flags and $result.code == 0 {
    $result | merge {out: $"[($result.out)]"}
  } else { $result }
}

# `node tools/verify-release.mjs <tag> <source> --out <path>` with a passing record.
def handle-node [world: record, args: list] {
  if not ($args.0 | str ends-with verify-release.mjs) { return (fail $world $"mock cannot run node ($args.0)") }
  let tag = $args.1
  let source = $args.2
  let run = (repo $world $CODE).runs | where workflow == release.yml and head_branch == $tag | get 0
  let tag_object = if (fault $world verify-tag-object-mismatch) { "f" | fill --character f --width 40 } else { lookup (repo $world $CODE).refs $"tags/($tag)" }
  let record = {
    release: $tag, releaseId: 1, releaseRun: $run.id, source: $source, tagObject: $tag_object, assetId: 2, size: 3
    sha256: $world.release_sha256, elf: "ELF64 little-endian x86_64", githubDigestMatches: true, sidecarMatches: true
    manifestMatches: true, knownStringsPresent: true
    embeddedMiseAssertion: $"RUN mise --version | grep '^($world.release_mise) '", embeddedMiseAssertionCount: 1
    hostingImmutable: false, integrityScope: "point-in-time asset/source association; not build attestation"
    verifiedAt: "2026-12-20T10:00:00.000Z"
  }
  $"($record | to json --indent 2)\n" | save $args.4
  {world: $world, out: ($record | to json --indent 2), err: "", code: 0}
}

def --wrapped main [program: string, ...args] {
  # Wrapped arguments can arrive as globs.
  let args = $args | each {|a| $a | into string }
  let path = $env.GOLEM_ROLLOUT_WORLD
  let world = open --raw $path | decode utf-8 | from json
  let result = match $program {
    "gh" => (handle-gh $world $args)
    "health" => (ok $world {app: "isp-golem-xiv", version: $world.health})
    "node" => (handle-node $world $args)
    _ => (fail $world $"mock cannot run ($program)")
  }
  $result.world | to json | save --force $path
  if ($result.out | is-not-empty) { print --no-newline $result.out }
  if $result.code != 0 {
    print --stderr $result.err
    exit $result.code
  }
}
