#!/usr/bin/env nu
# Checks tools/rollout.nu: its pure checks directly, then the whole state machine against
# tools/fixtures/rollout-mock.nu, which stands in for GitHub, production health and Node.
use std/assert
use rollout.nu [tag-number runner-pins pin-runner pin-changes host-mise image-paths required-ops-paths structure-failures IMAGE_PATHS changes-requested review-gate adoption-failures merge-attribution log-lines probe-verdict deploy-verdict image-verdict next-step delete-branch]

const CODE = "isp-insoft-gmbh/isp-golem-xiv"
const OPS = "isp-insoft-gmbh/isp-golem-xiv-ops"

def sha [name: string] { $name | hash sha256 | str substring 0..39 }

# Edits derive from today's files, never from pinned literals, so the tests hold after a real
# Renovate bump lands in ops/. `text` with every `from` replaced by `to`, which must change it.
def replaced [text: string, from: string, to: string] {
  let changed = $text | str replace --all $from $to
  assert ($from != $to and $changed != $text) $"cannot replace ($from)"
  $changed
}

# The `value` capture of the first match of `pattern`.
def first-match [text: string, pattern: string] { $text | parse --regex $pattern | get 0.value }

# A GraphQL review node by `login`, null for a deleted account, submitted at second `at` of the
# test day on commit `on` (the head by default).
def review [login, state: string, at: int, --on: string] {
  let author = if $login == null { null } else { {login: $login} }
  {author: $author, state: $state, submittedAt: $"2026-05-01T00:00:($at | into string | fill --alignment right --character 0 --width 2)Z", commit: {oid: ($on | default (sha head))}}
}

# A GraphQL review thread started by `login`.
def thread [login: string, resolved: bool] {
  {isResolved: $resolved, path: "runner.yml", comments: {nodes: [{author: {login: $login}}]}}
}

def pure-checks [root: string] {
  assert equal (tag-number v38) 38
  assert error { tag-number "38" }
  let workflow = open --raw ($root | path join ops runner.yml) | decode utf-8
  let pins = runner-pins $workflow
  assert ($pins.tag =~ '^v\d+$')
  let next = $"v((tag-number $pins.tag) + 1)"
  let digest = 1..32 | each { "ab" } | str join
  let pinned = pin-runner $workflow $next $digest $pins.mise
  assert equal (runner-pins $pinned) {tag: $next, sha256: $digest, mise: $pins.mise}
  assert equal (($workflow | lines | length)) (($pinned | lines | length))
  let bumped = pin-runner $workflow $next $digest "2027.1.2"
  assert equal (runner-pins $bumped).mise "2027.1.2"
  assert error { pin-runner $workflow $pins.tag $digest $pins.mise }
  assert error { pin-runner $workflow "v1" $digest $pins.mise }
  assert error { pin-runner $workflow $next "short" $pins.mise }
  assert error { runner-pins ($workflow | str replace "RUNNER_SHA256" "RUNNER_DIGEST") }
  assert error { runner-pins $"($workflow)\n          version: 2026.1.1\n" }

  # The merge gate requires no review and names no reviewer: any person's or bot's comment,
  # COMMENTED, APPROVED or DISMISSED review passes; an unresolved thread or a latest request for
  # changes from anyone refuses.
  let head = sha head
  let clean = {
    state: OPEN, headRefOid: $head, baseRefName: trunk, mergeStateStatus: CLEAN
    reviewThreads: {totalCount: 0, nodes: []}, reviews: {totalCount: 0, nodes: []}
  }
  let reviewed = {|nodes| $clean | merge {reviews: {totalCount: ($nodes | length), nodes: $nodes}} }
  let discussed = {|nodes| $clean | merge {reviewThreads: {totalCount: ($nodes | length), nodes: $nodes}} }
  assert equal (review-gate $clean $head) {failures: [], review: "the tool's gate"} "no review at all"
  # The gate does not read comments; GitHub's query for it does not even list them.
  assert equal (review-gate ($clean | merge {comments: {totalCount: 1, nodes: [{author: {login: mallory}, body: "hold on"}]}}) $head).failures []
  for passing in [
    [(review "chatgpt-codex-connector" COMMENTED 1)]
    [(review mallory COMMENTED 1) (review "renovate[bot]" PENDING 2)]
    [(review someone APPROVED 1)]
    [(review someone CHANGES_REQUESTED 1) (review someone DISMISSED 2)]
    [(review someone CHANGES_REQUESTED 1) (review someone APPROVED 2)]
    [(review someone CHANGES_REQUESTED 1) (review someone APPROVED 2) (review someone COMMENTED 3)]
    [(review someone APPROVED 2) (review someone CHANGES_REQUESTED 1)]
  ] {
    assert equal (review-gate (do $reviewed $passing) $head) {failures: [], review: "the tool's gate"} ($passing | to nuon)
  }
  assert equal (review-gate (do $discussed [(thread mallory true) (thread "chatgpt-codex-connector" true)]) $head).failures []
  let old = sha old-head
  for refused in [
    [[(review someone CHANGES_REQUESTED 1)] [$"changes requested by someone on ($head)"]]
    [[(review someone APPROVED 1) (review someone CHANGES_REQUESTED 2 --on $old)] [$"changes requested by someone on ($old)"]]
    [[(review someone CHANGES_REQUESTED 1) (review someone COMMENTED 2)] [$"changes requested by someone on ($head)"]]
    [[(review someone CHANGES_REQUESTED 1) (review other APPROVED 2)] [$"changes requested by someone on ($head)"]]
    [[(review "some-bot[bot]" CHANGES_REQUESTED 1)] [$"changes requested by some-bot[bot] on ($head)"]]
    [[(review null CHANGES_REQUESTED 1) (review null APPROVED 2)] [$"changes requested by ghost on ($head)"]]
  ] {
    assert equal (review-gate (do $reviewed $refused.0) $head) {failures: $refused.1, review: null} ($refused.0 | to nuon)
  }
  assert equal (changes-requested [(review a CHANGES_REQUESTED 1) (review b CHANGES_REQUESTED 2) (review a DISMISSED 3)]) [$"b on ($head)"]
  assert equal (review-gate (do $discussed [(thread mallory true) (thread "chatgpt-codex-connector" false)]) $head).failures ["unresolved review thread by chatgpt-codex-connector on runner.yml"]
  assert equal (review-gate (do $discussed [(thread mallory false)]) $head).failures ["unresolved review thread by mallory on runner.yml"]
  # More threads or reviews than were listed refuse, whatever the listed ones say.
  let listed = 1..100 | each { thread mallory true }
  assert equal (review-gate ($clean | merge {reviewThreads: {totalCount: 101, nodes: $listed}}) $head).failures ["too many reviews or review threads to check"]
  assert equal (review-gate ($clean | merge {reviews: {totalCount: 101, nodes: (1..100 | each { review someone APPROVED 1 })}}) $head).failures ["too many reviews or review threads to check"]
  for broken in [
    ($clean | merge {mergeStateStatus: BLOCKED})
    ($clean | merge {mergeStateStatus: BEHIND})
    ($clean | merge {headRefOid: (sha moved)})
    ($clean | merge {state: CLOSED})
    ($clean | merge {state: MERGED})
    ($clean | merge {baseRefName: main})
  ] {
    assert ((review-gate $broken $head).failures | is-not-empty)
  }

  # A merge by hand is adopted only with the recorded head and content.
  let merged = {merged: true, merge_commit_sha: (sha merge), head: {sha: $head}, base: {ref: trunk}}
  assert equal (adoption-failures ($merged | merge {base: {ref: main}}) $head []) ["pull request base is main, not trunk"]
  assert equal (adoption-failures $merged $head [[runner.yml (sha blob) (sha blob)]]) []
  assert equal (adoption-failures ($merged | merge {head: {sha: (sha pushed)}}) $head []) [$"head at merge was (sha pushed), the tool recorded ($head)"]
  assert equal (adoption-failures $merged $head [[runner.yml (sha other) (sha blob)]]) [$"runner.yml at the merge is (sha other), expected (sha blob)"]
  assert equal (adoption-failures ($merged | merge {merged: false, merge_commit_sha: null}) $head [] | length) 2
  assert equal (merge-attribution null (sha merge)) $"merged by hand at (sha merge); the tool's gate was not applied"
  assert equal (merge-attribution failed (sha merge)) $"merged by hand at (sha merge); the tool's gate was not applied"
  assert ((merge-attribution sent (sha merge)) | str contains "did not record its outcome")

  assert equal (log-lines "2026-12-19T03:45:55.9931904Z \u{1b}[36mgolem image: built, cached\u{1b}[0m\r\nplain") ["golem image: built, cached" "plain"]

  let ops = sha ops
  let delivery = "ed221c34-1ea9-45a4-a46e-718a085f32a5"
  let run = {head_sha: $ops, path: ".github/workflows/credential-runner.yml", event: workflow_dispatch, head_branch: trunk, run_attempt: 1, display_title: $"credential ($delivery)", conclusion: success}
  let jobs = [{name: identity_probe, conclusion: success} {name: credential, conclusion: skipped}]
  assert equal (probe-verdict $run $jobs $ops $delivery) []
  for broken in [
    [($run | merge {head_sha: (sha older)}) $jobs]
    [($run | merge {run_attempt: 2}) $jobs]
    [($run | merge {display_title: "credential other"}) $jobs]
    [($run | merge {conclusion: failure}) $jobs]
    [($run | merge {path: ".github/workflows/runner.yml"}) $jobs]
    [$run [{name: identity_probe, conclusion: success} {name: credential, conclusion: success}]]
    [$run [{name: identity_probe, conclusion: failure} {name: credential, conclusion: skipped}]]
    [$run ($jobs ++ [{name: extra, conclusion: success}])]
  ] {
    assert ((probe-verdict $broken.0 $broken.1 $ops $delivery) | is-not-empty)
  }

  let trunk = sha trunk
  let script = '2026-12-20T10:00:00Z   echo "Skip superseded trunk revision"'
  let log = [$script $"2026-12-20T10:00:00Z   CREDENTIAL_WORKFLOW_SHA: ($ops)" $"2026-12-20T10:00:01Z Deployed isp-golem-xiv at ($trunk)"] | str join "\n"
  assert equal (deploy-verdict $log $trunk $ops) []
  assert ((deploy-verdict ($log | str replace $ops (sha old)) $trunk $ops) | is-not-empty)
  assert ((deploy-verdict ($log | str replace $"   CREDENTIAL_WORKFLOW_SHA: ($ops)" "") $trunk $ops) | is-not-empty)
  assert ((deploy-verdict $log (sha newer) $ops) | is-not-empty)
  assert ((deploy-verdict $"($log)\n2026-12-20T10:00:02Z Skip superseded trunk revision" $trunk $ops) | is-not-empty)

  let built = {conclusion: success, steps: [{name: "Look for the cached agent image", conclusion: success} {name: "Build the agent image", conclusion: success}]}
  assert equal (image-verdict $built "2026-12-20T10:00:00Z golem image: built, cached") "built, cached"
  assert error { image-verdict $built "2026-12-20T10:00:00Z golem image: built, not cached" }
  let hit = $built | merge {steps: [{name: "Look for the cached agent image", conclusion: success} {name: "Build the agent image", conclusion: skipped}]}
  assert equal (image-verdict $hit "") "cache hit"
  assert error { image-verdict ($hit | merge {conclusion: failure}) "" }

  # An ops change may bump action digests, never a runner binary pin, the image's host Mise or the
  # image's triggers.
  let runner_path = ".github/workflows/runner.yml"
  let cache = first-match $workflow 'actions/cache/restore@(?<value>[0-9a-f]{40})'
  assert equal (pin-changes $runner_path $workflow (replaced $workflow $cache (sha other-cache))) []
  assert equal (pin-changes $runner_path $workflow $pinned | length) 1
  assert equal (pin-changes $runner_path $workflow (replaced $pinned $"version: ($pins.mise)" "version: 1999.1.1") | length) 2
  assert equal (pin-changes renovate.json "" "{}\n") []
  let credential = open --raw ($root | path join ops-staging credential-runner.yml) | decode utf-8
  let release = first-match $credential '(?m)^\s+(?<value>RUNNER_RELEASE: v\d+)$'
  assert equal (pin-changes ".github/workflows/credential-runner.yml" $credential (replaced $credential $release "RUNNER_RELEASE: v0") | length) 1
  # Only pushes of these paths start agent-image, so only they get an image check, and an ops
  # change may not move them.
  let image = open --raw ($root | path join ops agent-image.yml) | decode utf-8
  let image_path = ".github/workflows/agent-image.yml"
  assert equal (image-paths $image) $IMAGE_PATHS
  assert equal (pin-changes $image_path $image $"($image)# bumped\n") []
  assert equal (pin-changes $image_path $image (replaced $image ($IMAGE_PATHS | str join ", ") ($IMAGE_PATHS | append mise.toml | str join ", ")) | length) 1

  # Every workflow that hands its Mise to a pinned runner keeps that Mise as the release pinned it;
  # the credential workflow may still bump the mise-action digest itself, ci.yml its own Mise.
  let credential_path = ".github/workflows/credential-runner.yml"
  let ci = open --raw ($root | path join ops ci.yml) | decode utf-8
  assert equal (host-mise $workflow) [$pins.mise]
  assert equal (host-mise $image) ['${{ steps.pin.outputs.mise }}']
  assert equal (host-mise $ci) null
  let credential_mise = host-mise $credential
  assert equal ($credential_mise | length) 1
  let mise_action = first-match $credential 'jdx/mise-action@(?<value>[0-9a-f]{40})'
  assert equal (pin-changes $credential_path $credential (replaced $credential $mise_action (sha other-mise-action))) []
  let credential_bump = replaced $credential $"version: ($credential_mise.0)" "version: 1999.1.1"
  assert equal (host-mise $credential_bump) ["1999.1.1"]
  assert equal (pin-changes $credential_path $credential $credential_bump | length) 1
  assert equal (pin-changes ".github/workflows/ci.yml" $ci (replaced $ci (first-match $ci 'version: "(?<value>[^"]+)"') "1999.1.1")) []
  # Nor does Renovate bump such a literal Mise pin on its own.
  let held = open ($root | path join ops-staging renovate.json) | get packageRules
    | where {|rule| $rule.enabled? == false and $rule.matchDepTypes? == [uses-with] } | get matchFileNames | flatten
  for pinned in [[$runner_path $workflow] [$credential_path $credential] [$image_path $image]] {
    let literal = host-mise $pinned.1 | default [] | any {|version| $version !~ '\$\{\{' }
    if $literal { assert ($pinned.0 in $held) $"Renovate may bump the host Mise of ($pinned.0)" }
  }
  assert equal ($held | sort) [$credential_path $runner_path]

  # After a merge the rollout reads every mirrored ops file and the credential workflow, so each
  # must stay a regular file at its path.
  let required = required-ops-paths
  assert equal ($required | length) 6
  assert (".github/workflows/credential-runner.yml" in $required)
  let entries = $required | each {|path| {path: $path, mode: "100644", type: blob, sha: (sha $path)} }
  assert equal (structure-failures $entries ($entries | each {|e| $e | merge {sha: (sha $"edited ($e.path)")} } | append {path: new.yml, mode: "100644", type: blob, sha: (sha new)})) []
  assert equal (structure-failures $entries ($entries | skip 1)) [$"($required.0) is deleted or renamed"]
  assert equal (structure-failures ($entries | skip 1) $entries) [$"($required.0) is missing on ops trunk"]
  assert equal (structure-failures $entries (($entries | first 1 | each {|e| $e | merge {mode: "120000"} }) ++ ($entries | skip 1))) [$"($required.0) changes from blob 100644 to blob 120000"]

  assert equal (next-step null) release
  assert equal (next-step {kind: ops-change, done: false}) ops-change
  print "rollout: pure checks passed"
}

def world-path [] { $env.GOLEM_ROLLOUT_WORLD }
def world [] { open --raw (world-path) | decode utf-8 | from json }
def change-world [change: closure] { do $change (world) | to json | save --force (world-path) }
def repo-of [world: record, name: string] { $world.repos | transpose key value | where key == $name | get 0.value }
def with-repo [world: record, name: string, repo: record] { $world | merge {repos: ($world.repos | merge {($name): $repo})} }
def ref-of [name: string, ref: string] { repo-of (world) $name | get refs | transpose key value | where key == $ref | get 0.value }
def set-ref [name: string, ref: string, sha: string] {
  change-world {|w| let repo = repo-of $w $name; with-repo $w $name ($repo | merge {refs: ($repo.refs | merge {($ref): $sha})}) }
}
def change-pull [name: string, number: int, change: closure] {
  change-world {|w|
    let repo = repo-of $w $name
    with-repo $w $name ($repo | merge {pulls: ($repo.pulls | each {|p| if $p.number == $number { do $change $p } else { $p } })})
  }
}
def set-variable [value: string] {
  change-world {|w| let repo = repo-of $w $CODE; with-repo $w $CODE ($repo | merge {variables: {CREDENTIAL_WORKFLOW_SHA: $value}}) }
}
def set-faults [faults: list] { change-world {|w| $w | merge {faults: $faults} } }
def writes [] { world | get calls }
def file-text [name: string, commit: string, path: string] {
  let world = world
  let blob = repo-of $world $name | get commits | transpose key value | where key == $commit | get 0.value.files | transpose key value | where key == $path | get 0.value
  $world.blobs | transpose key value | where key == $blob | get 0.value | decode base64 | decode utf-8
}
def state [] { open --raw $env.GOLEM_ROLLOUT_STATE | decode utf-8 | from json }
def change-state [change: closure] { do $change (state) | to json | save --force $env.GOLEM_ROLLOUT_STATE }
# Refuses like `refuses` and leaves the state file byte for byte as it was.
def --wrapped refuses-unchanged [expected: string, ...args] {
  let before = open --raw $env.GOLEM_ROLLOUT_STATE | decode utf-8
  refuses $expected ...$args
  assert equal (open --raw $env.GOLEM_ROLLOUT_STATE | decode utf-8) $before "a refused adoption changed the state"
}
def lock-free [] { assert (not ($"($env.GOLEM_ROLLOUT_STATE).lock" | path exists)) "a step left its lock behind" }

# World and state, to try a branch of the rollout and return to where it was.
def snapshot [] {
  let state = $env.GOLEM_ROLLOUT_STATE
  {world: (open --raw (world-path) | decode utf-8), state: (if ($state | path exists) { open --raw $state | decode utf-8 } else { null })}
}
def restore [saved: record] {
  $saved.world | save --force (world-path)
  if $saved.state == null { rm --force $env.GOLEM_ROLLOUT_STATE } else { $saved.state | save --force $env.GOLEM_ROLLOUT_STATE }
}

# What a person does on GitHub, through the same mock.
def hand [method: string, path: string, body: record] {
  let result = with-env {GOLEM_ROLLOUT_MOCK_INPUT: ($body | to json --raw)} {
    ^$nu.current-exe --no-config-file $env.GOLEM_ROLLOUT_MOCK gh api --method $method $path --input - | complete
  }
  if $result.exit_code != 0 { error make {msg: $"mock ($method) ($path) failed: ($result.stderr)"} }
  $result.stdout | from json
}
def new-commit [repo: string, parent: string] { (hand POST mock/commit {repo: $repo, parent: $parent}).sha }
def move-trunk [repo: string, parent?: string] { (hand POST mock/move-trunk {repo: $repo, parent: $parent}).sha }
# Rewrites files (path: content) of a commit in place, as if a merge had produced other bytes.
def change-commit-files [repo: string, commit: string, files: record] {
  change-world {|w|
    let r = repo-of $w $repo
    let c = $r.commits | transpose key value | where key == $commit | get 0.value
    let changes = $files | transpose path content | insert base64 {|f| $f.content | encode base64 } | insert id {|f| $f.base64 | hash sha256 | str substring 0..39 }
    let blobs = $changes | reduce --fold $w.blobs {|f, all| $all | merge {($f.id): $f.base64} }
    let changed = $c | merge {files: ($changes | reduce --fold $c.files {|f, all| $all | merge {($f.path): $f.id} })}
    with-repo ($w | merge {blobs: $blobs}) $repo ($r | merge {commits: ($r.commits | merge {($commit): $changed})})
  }
}
def change-commit-file [repo: string, commit: string, path: string, content: string] {
  change-commit-files $repo $commit {($path): $content}
}
# Changes a commit in place with `change` on its record of files and modes.
def change-commit [repo: string, commit: string, change: closure] {
  change-world {|w|
    let r = repo-of $w $repo
    let c = $r.commits | transpose key value | where key == $commit | get 0.value
    with-repo $w $repo ($r | merge {commits: ($r.commits | merge {($commit): (do $change $c)})})
  }
}
def drop-commit-file [repo: string, commit: string, path: string] {
  change-commit $repo $commit {|c| $c | merge {files: ($c.files | reject $path)} }
}
def set-commit-mode [repo: string, commit: string, path: string, mode: string] {
  change-commit $repo $commit {|c| $c | merge {modes: ($c.modes? | default {} | merge {($path): $mode})} }
}
def change-commit-parents [repo: string, commit: string, parents: list] {
  change-world {|w|
    let r = repo-of $w $repo
    let c = $r.commits | transpose key value | where key == $commit | get 0.value
    with-repo $w $repo ($r | merge {commits: ($r.commits | merge {($commit): ($c | merge {parents: $parents})})})
  }
}
def hand-merge [repo: string, number: int, head: string] {
  hand PUT $"repos/($repo)/pulls/($number)/merge" {merge_method: squash, sha: $head} | ignore
}
# A pull request into ops trunk from a new branch whose one commit sets `changes` (path: content).
def ops-pull [branch: string, changes: record] {
  let head = new-commit $OPS (ref-of $OPS heads/trunk)
  change-commit-files $OPS $head $changes
  set-ref $OPS $"heads/($branch)" $head
  {number: (hand POST $"repos/($OPS)/pulls" {head: $branch, base: trunk}).number, head: $head}
}
def production-pin [] { repo-of (world) $CODE | get variables.CREDENTIAL_WORKFLOW_SHA }

# A rerun of the deploy workflow: same run ID, new conclusion and log.
def rerun-deploy [commit: string, conclusion: string, stale: string, pin: string] {
  change-world {|w|
    let repo = repo-of $w $CODE
    let run = $repo.runs | where workflow == "deploy.yml" and head_sha == $commit | last
    let job = $run.jobs | where name == deploy | get 0.id | into string
    let log = $repo.logs | transpose key value | where key == $job | get 0.value | str replace $stale $pin
    let runs = $repo.runs | each {|r| if $r.id == $run.id { $r | merge {conclusion: $conclusion} } else { $r } }
    with-repo $w $CODE ($repo | merge {runs: $runs, logs: ($repo.logs | merge {($job): $log})})
  }
}

def --wrapped rollout [...args] { ^$nu.current-exe --no-config-file ($env.FILE_PWD | path join rollout.nu) ...$args | complete }

def --wrapped succeeds [...args] {
  let result = rollout ...$args
  if $result.exit_code != 0 { error make {msg: $"rollout ($args | str join ' ') failed:\n($result.stdout)\n($result.stderr)"} }
  $result.stdout
}

# Refuses with `expected` in its message and without any write to GitHub.
def --wrapped refuses [expected: string, ...args] {
  let before = writes | length
  let result = rollout ...$args
  if $result.exit_code == 0 { error make {msg: $"rollout ($args | str join ' ') succeeded, expected refusal: ($expected)\n($result.stdout)"} }
  # Nu wraps long error lines behind a "|" margin; compare the words, not the layout.
  let flat = {|text| $text | str replace --all --regex '\s*\n\s*\|?\s*' ' ' }
  if not (do $flat $result.stderr | str contains (do $flat $expected)) { error make {msg: $"rollout ($args | str join ' ') refused differently, expected ($expected):\n($result.stderr)"} }
  assert equal (writes | length) $before $"rollout ($args | str join ' ') wrote while refusing"
}

def --wrapped idempotent [...args] {
  let before = writes | length
  succeeds ...$args | ignore
  assert equal (writes | length) $before $"rerunning rollout ($args | str join ' ') wrote again"
}

def initial-world [root: string] {
  let read = {|path| open --raw ($root | path join $path) | encode base64 }
  # The mocked ops repository pins a fixed earlier release (v37, whose tag the world below holds),
  # not whatever the checkout pins today, so the tests stay the same after every real rollout.
  let fixture_sha256 = 1..32 | each { "ef" } | str join
  let fixture = {|path|
    let text = open --raw ($root | path join $path) | decode utf-8
    match $path {
      "ops/runner.yml" => ($text
        | str replace --regex '(?m)^( {10}RUNNER_RELEASE_URL: https://github\.com/isp-insoft-gmbh/isp-golem-xiv/releases/download/)v\d+$' '${1}v37'
        | str replace --regex '(?m)^( {10}RUNNER_SHA256: )[0-9a-f]{64}$' ('${1}' + $fixture_sha256))
      _ => $text
    } | encode base64
  }
  let mirrored = [
    [ops code];
    [".github/workflows/runner.yml" ops/runner.yml]
    [".github/workflows/agent-image.yml" ops/agent-image.yml]
    [".github/workflows/ci.yml" ops/ci.yml]
    [".github/actionlint.yaml" ops/actionlint.yaml]
    ["mise.toml" ops/mise.toml]
  ] | insert content {|pair| do $fixture $pair.code }
  let credential = do $read ops-staging/credential-runner.yml
  let id = {|content| $content | hash sha256 | str substring 0..39 }
  let blobs = $mirrored | get content | append [$credential] | reduce --fold {} {|c, all| $all | merge {(do $id $c): $c} }
  let code_files = $mirrored | reduce --fold {} {|pair, all| $all | merge {($pair.code): (do $id $pair.content)} }
  let ops_files = $mirrored | reduce --fold {".github/workflows/credential-runner.yml": (do $id $credential)} {|pair, all| $all | merge {($pair.ops): (do $id $pair.content)} }
  let code = sha code-trunk
  let ops = sha ops-trunk
  let previous = sha previous-tag
  let run = {|id, workflow| {id: $id, workflow: $workflow, path: $".github/workflows/($workflow)", head_sha: $code, head_branch: trunk, event: push, status: completed, conclusion: success, run_attempt: 1, display_title: $workflow, jobs: []} }
  {
    operator: operator, counter: 0, calls: [], faults: [], checks: {}, trees: {}, blobs: $blobs, health: $code
    release_sha256: (1..32 | each { "cd" } | str join), release_mise: (runner-pins (do $read ops/runner.yml | decode base64 | decode utf-8)).mise
    repos: {
      ($CODE): {
        refs: {"heads/trunk": $code, "tags/v37": $previous}
        # An earlier rollout with the same summary, which ops already pins.
        tags: {($previous): {sha: $previous, tag: v37, message: "Bump harnesses\n", tagger: {name: "isp-golem-xiv agent", email: "agent@example.invalid"}, object: {sha: (sha old-source), type: commit}}}
        commits: {($code): {parents: [], files: $code_files, message: start}}
        pulls: [], variables: {CREDENTIAL_WORKFLOW_SHA: $ops}, runs: [(do $run 1 ci.yml) (do $run 2 deploy.yml)], logs: {}
      }
      ($OPS): {
        refs: {"heads/trunk": $ops}, tags: {}, commits: {($ops): {parents: [], files: $ops_files, message: start}}
        pulls: [], variables: {}, runs: [], logs: {}
      }
    }
  }
}

# Runs this checkout's repair test against a mirrored ops/runner.yml.
def repair-test-passes [root: string, runner: string] {
  let copy = $nu.temp-dir | path join $"isp-golem-xiv-rollout-repair-(random uuid)"
  mkdir ($copy | path join tools fixtures) ($copy | path join router src) ($copy | path join ops)
  cp ($root | path join tools repair-unbound.mjs) ($root | path join tools repair-unbound-test.mjs) ($copy | path join tools)
  cp ($root | path join tools fixtures repair-reviewed-coordinator.js.gz) ($root | path join tools fixtures repair-runner-v3.yml) ($copy | path join tools fixtures)
  cp ($root | path join router src coordinator.js) ($copy | path join router src)
  $runner | save ($copy | path join ops runner.yml)
  let result = ^node ($copy | path join tools repair-unbound-test.mjs) | complete
  rm --recursive --force $copy
  if $result.exit_code != 0 { error make {msg: $"repair test failed on the mirrored files:\n($result.stderr)"} }
}

# delete-branch reports instead of failing, and never deletes a branch that moved.
def branch-cleanup [] {
  let head = sha cleanup-head
  set-ref $OPS heads/cleanup $head
  assert equal (delete-branch $OPS cleanup (sha other-head)) $"kept: it moved to ($head)"
  set-faults [branch-delete-fails]
  assert ((delete-branch $OPS cleanup $head) | str starts-with "not deleted: ")
  set-faults []
  assert equal (delete-branch $OPS cleanup $head) deleted
  assert equal (delete-branch $OPS cleanup $head) "already deleted"
}

def --wrapped git-ok [...args] {
  let result = ^git ...$args | complete
  if $result.exit_code != 0 { error make {msg: $"git ($args | str join ' ') failed: ($result.stderr)"} }
}

# Without an override, state lives in the clone's Git common directory, shared by its worktrees,
# and reset archives it there.
def state-location [root: string] {
  let scratch = $nu.temp-dir | path join $"isp-golem-xiv-rollout-git-(random uuid)"
  let main = $scratch | path join main
  let worktree = $scratch | path join worktree
  mkdir ($main | path join tools)
  cp ($root | path join tools rollout.nu) ($main | path join tools)
  git-ok -C $main init --quiet
  git-ok -C $main add tools/rollout.nu
  git-ok -C $main -c user.name=test -c user.email=test@example.invalid -c commit.gpgsign=false commit --quiet --message init
  git-ok -C $main worktree add --quiet $worktree
  let location = {|checkout|
    hide-env --ignore-errors GOLEM_ROLLOUT_STATE
    let out = ^$nu.current-exe --no-config-file ($checkout | path join tools rollout.nu) | complete
    $out.stdout | lines | where {|l| $l | str starts-with "state: " } | get 0 | str replace "state: " ""
  }
  let from_main = do $location $main
  let from_worktree = do $location $worktree
  let common = ^git -C $worktree rev-parse --path-format=absolute --git-common-dir | str trim
  assert equal $from_main $from_worktree
  assert equal $from_main ($common | path join isp-golem-xiv-rollout.json)
  assert (($common | path basename) == ".git")
  {version: 1, tag: v1, done: true} | to json | save $from_main
  let reset = with-env {} { hide-env --ignore-errors GOLEM_ROLLOUT_STATE; ^$nu.current-exe --no-config-file ($worktree | path join tools rollout.nu) reset | complete }
  rm --recursive --force $scratch
  assert equal $reset.exit_code 0 $reset.stderr
  assert ($reset.stdout | str contains $"archived ($from_main) as ($common | path join isp-golem-xiv-rollout-v1-done-)")
  print "rollout: state location passed"
}

# An interrupted release is adopted wherever trunk moved; a same-summary tag whose release run
# failed is not, so reset and release again with the same summary cuts a new number.
def release-adoption [code_start: string] {
  let start = snapshot
  let tagger = {name: "isp-golem-xiv agent", email: "agent@example.invalid", date: "2026-12-20T09:00:00Z"}
  let tag = {tag: v38, message: "Bump harnesses\n", object: $code_start, type: commit, tagger: $tagger}
  let annotation = hand POST $"repos/($CODE)/git/tags" $tag
  hand POST $"repos/($CODE)/git/refs" {ref: refs/tags/v38, sha: $annotation.sha} | ignore
  move-trunk $CODE | ignore
  let before = writes | length
  let out = succeeds release "Bump harnesses"
  assert ($out | str contains $"adopting v38 at ($code_start)")
  assert equal [(state).tag (state).source (state).tag_object] [v38 $code_start $annotation.sha]
  assert equal (writes | length) $before "adopting the interrupted release wrote"
  restore $start

  # Another tagger with the same summary, by name or by email, is not this rollout.
  for other in [{name: "someone else"} {email: "someone@example.invalid"}] {
    let foreign = hand POST $"repos/($CODE)/git/tags" ($tag | merge {tagger: ($tagger | merge $other)})
    hand POST $"repos/($CODE)/git/refs" {ref: refs/tags/v38, sha: $foreign.sha} | ignore
    let moved = move-trunk $CODE
    let out = succeeds release "Bump harnesses"
    assert (not ($out | str contains "adopting v38")) $"adopted a tag by ($other)"
    assert equal [(state).tag (state).source] [v39 $moved]
    restore $start
  }

  set-faults [release-fails]
  let failed = hand POST $"repos/($CODE)/git/tags" $tag
  hand POST $"repos/($CODE)/git/refs" {ref: refs/tags/v38, sha: $failed.sha} | ignore
  set-faults []
  refuses "already released as v38" release "Bump harnesses"
  let fixed = move-trunk $CODE
  let out = succeeds release "Bump harnesses"
  assert ($out | str contains "not adopting v38: its release run failed")
  assert equal [(state).tag (state).source] [v39 $fixed]
  restore $start
}

def state-machine [root: string] {
  let state = $env.GOLEM_ROLLOUT_STATE
  let previous = runner-pins (open --raw ($root | path join ops runner.yml) | decode utf-8)
  let code_start = ref-of $CODE heads/trunk
  let ops_start = ref-of $OPS heads/trunk

  assert ((succeeds status) | str contains "no rollout")
  # One step at a time: a held lock refuses every step and reset, until reset --force clears it.
  let lock = $"($state).lock"
  {pid: 999999999, host: (sys host | get hostname), command: probe} | to json --raw | save $lock
  refuses "it looks stale: process 999999999 no longer runs on this host" pin-ops
  refuses "mise run rollout -- unlock" reset
  {pid: 999999999, host: elsewhere, command: probe} | to json --raw | save --force $lock
  let elsewhere = rollout pin-ops
  assert ($elsewhere.exit_code != 0)
  assert (not ($elsewhere.stderr | str contains "looks stale")) "a holder on another host looked stale"
  assert ((succeeds status) | str contains "a step holds")
  assert ((succeeds unlock) | str contains "removing")
  lock-free
  assert ((succeeds unlock) | str contains "no lock")
  refuses "comes after release" pin-ops
  lock-free
  refuses "one-line summary" release
  set-variable $ops_start
  change-world {|w| $w | merge {health: (sha stale)} }
  refuses "/health reports" release "Bump harnesses"
  change-world {|w| $w | merge {health: $code_start} }
  # No release number is burnt on a rollout that could not get past the pin.
  set-variable (sha someone-else)
  refuses "not ops trunk" release "Bump harnesses"
  set-variable $ops_start
  let start = snapshot
  change-world {|w|
    let repo = repo-of $w $CODE
    let commit = $repo.commits | transpose key value | where key == $code_start | get 0.value
    let drift = "ZHJpZnQK"
    let id = $drift | hash sha256 | str substring 0..39
    let changed = $commit | merge {files: ($commit.files | merge {"ops/ci.yml": $id})}
    with-repo ($w | merge {blobs: ($w.blobs | merge {($id): $drift})}) $CODE ($repo | merge {commits: ($repo.commits | merge {($code_start): $changed})})
  }
  refuses "reconcile the mirror" release "Bump harnesses"
  restore $start
  release-adoption $code_start

  # Release: tag, release run, verified record. The record must name the tag object it made.
  set-faults [verify-tag-object-mismatch]
  let mismatch = rollout release "Bump harnesses"
  set-faults []
  assert ($mismatch.exit_code != 0)
  assert ($mismatch.stderr | str contains "does not match this rollout")
  assert ($mismatch.stdout | str contains "not adopting v37: ops already pins v37")
  lock-free
  let out = succeeds release "Bump harnesses"
  assert ($out | str contains "next: mise run rollout -- pin-ops")
  let released = state
  assert equal $released.tag v38
  assert equal $released.source $code_start
  assert equal $released.evidence_name "evidence/native-v38-integrity-20261220.json"
  assert equal ((writes | get method)) [POST POST]
  assert equal (writes | get 0.body.message) "Bump harnesses\n"
  idempotent release
  refuses "is in progress" release "Something else"

  # Ops pin: branch, one-file commit, pull request, then stop for review.
  refuses "comes after pin-ops" merge-ops
  let out = succeeds pin-ops
  assert ($out | str contains "REVIEW POINT: ops pin of v38")
  assert ($out | str contains "mise run rollout -- merge-ops")
  let pinned = state
  assert equal $pinned.ops_base $ops_start
  let ops_text = file-text $OPS $pinned.ops_head ".github/workflows/runner.yml"
  assert equal (runner-pins $ops_text) {tag: v38, sha256: (world).release_sha256, mise: $previous.mise}
  assert equal (writes | skip 2 | each {|c| $"($c.method) ($c.path)" }) [
    $"POST repos/($OPS)/git/refs" $"PUT repos/($OPS)/contents/.github/workflows/runner.yml" $"POST repos/($OPS)/pulls"
  ]
  assert equal (writes | get 3.body.author.name) "isp-golem-xiv agent"
  idempotent pin-ops
  # unlock removes the lock and nothing else: no archive, no reset.
  let kept = open --raw $state | decode utf-8
  '{"command": "pin-ops"}' | save $lock
  succeeds unlock | ignore
  lock-free
  assert equal (open --raw $state | decode utf-8) $kept
  assert equal (ls ($state | path dirname) | where name =~ 'abandoned|done' | length) 0

  # The merge gate: an unresolved thread or a latest request for changes from anyone, more threads
  # or reviews than one page lists, drift and a moved head refuse.
  let pr = $pinned.ops_pr
  let head = $pinned.ops_head
  change-pull $OPS $pr {|p| $p | merge {threads: [(thread mallory true) (thread "chatgpt-codex-connector" false)]} }
  refuses "unresolved review thread by chatgpt-codex-connector on runner.yml" merge-ops
  let resolved = [(thread mallory true) (thread "chatgpt-codex-connector" true)]
  change-pull $OPS $pr {|p| $p | merge {threads: $resolved, reviews: [(review someone APPROVED 1) (review someone CHANGES_REQUESTED 2 --on $head)]} }
  refuses $"changes requested by someone on ($head)" merge-ops
  change-pull $OPS $pr {|p| $p | merge {threads: ($resolved ++ (1..100 | each { thread mallory true })), reviews: []} }
  refuses "too many reviews or review threads to check" merge-ops
  change-pull $OPS $pr {|p| $p | merge {threads: $resolved, reviews: (1..101 | each { review someone APPROVED 1 })} }
  refuses "too many reviews or review threads to check" merge-ops
  # Resolved threads and a dismissed request for changes pass the gate the drift checks below meet.
  change-pull $OPS $pr {|p| $p | merge {reviews: [(review someone CHANGES_REQUESTED 1) (review "chatgpt-codex-connector" COMMENTED 2) (review someone DISMISSED 3)], merge_state: BLOCKED} }
  refuses "not CLEAN" merge-ops
  change-pull $OPS $pr {|p| $p | merge {merge_state: CLEAN} }
  set-ref $OPS heads/trunk (sha someone-else)
  refuses "ops trunk moved" merge-ops
  set-ref $OPS heads/trunk $ops_start
  set-ref $OPS heads/pin/runner-v38 (sha pushed-later)
  refuses "expected pin/runner-v38@" merge-ops
  set-ref $OPS heads/pin/runner-v38 $head
  change-world {|w| $w | merge {checks: {($head): failure}} }
  refuses "ci concluded failure" merge-ops
  change-world {|w| $w | merge {checks: {}} }
  set-faults [tree-truncated]
  refuses "cannot list the tree" merge-ops
  set-faults [checks-paged]
  refuses "more ci check runs than one page lists" merge-ops
  set-faults []

  # Merges by hand: adopted only with the recorded head, and attributed by what the tool sent.
  let gated = snapshot
  let pushed = new-commit $OPS $head
  set-ref $OPS heads/pin/runner-v38 $pushed
  hand-merge $OPS $pr $pushed
  refuses-unchanged $"head at merge was ($pushed)" merge-ops
  restore $gated
  hand-merge $OPS $pr $head
  change-commit-file $OPS (ref-of $OPS heads/trunk) ".github/workflows/runner.yml" "other bytes\n"
  refuses-unchanged $"runner.yml at the merge is" merge-ops
  restore $gated
  hand-merge $OPS $pr $head
  change-pull $OPS $pr {|p| $p | merge {base_ref: main} }
  refuses-unchanged "pull request base is main, not trunk" merge-ops
  restore $gated
  hand-merge $OPS $pr $head
  move-trunk $OPS | ignore
  refuses-unchanged "not adopting: ops trunk is" merge-ops
  restore $gated
  hand-merge $OPS $pr $head
  change-commit-parents $OPS (ref-of $OPS heads/trunk) [$ops_start $head]
  refuses-unchanged "is not a squash merge: it has 2 parents" merge-ops
  restore $gated
  # A merge by hand is adopted whatever the gate would say.
  change-pull $OPS $pr {|p| $p | merge {reviews: [(review someone CHANGES_REQUESTED 4)]} }
  hand-merge $OPS $pr $head
  let out = succeeds merge-ops
  assert ($out | str contains $"merged by hand at ((state).ops_merge); the tool's gate was not applied")
  restore $gated
  set-faults [merge-answer-lost]
  let lost = rollout merge-ops
  set-faults []
  assert ($lost.exit_code != 0)
  assert ($lost.stderr | str contains "HTTP 502")
  assert equal (state).ops_merge_request sent
  lock-free
  let out = succeeds merge-ops
  assert ($out | str contains "this tool sent the merge request but did not record its outcome")
  restore $gated
  # The gate passed and GitHub refused the request; a person merged afterwards.
  set-faults [merge-put-fails]
  let refused = rollout merge-ops
  set-faults []
  assert ($refused.exit_code != 0)
  assert ($refused.stderr | str contains "(HTTP 405)")
  assert equal (state).ops_merge_request failed
  lock-free
  hand-merge $OPS $pr $head
  let before = writes | length
  let out = succeeds merge-ops
  assert ($out | str contains "next: mise run rollout -- probe")
  assert ($out | str contains "ops branch pin/runner-v38: deleted")
  let merged = state
  assert equal $merged.ops_review $"merged by hand at ($merged.ops_merge); the tool's gate was not applied"
  assert equal $merged.ops_branch_cleanup deleted
  assert equal (writes | skip $before | select method path body) [
    {method: DELETE, path: $"repos/($OPS)/git/refs/heads/pin/runner-v38", body: null}
  ]
  assert ("heads/pin/runner-v38" not-in (repo-of (world) $OPS | get refs | columns))
  assert equal (ref-of $OPS heads/trunk) $merged.ops_merge
  idempotent merge-ops
  branch-cleanup

  # Probe: refuses a drifted production pin and a probe that ran the credential job.
  set-variable (sha someone-else)
  refuses "expected the pre-rollout ops trunk" probe
  set-variable $ops_start
  set-faults [probe-credential-ran]
  let before = writes | length
  let failed = rollout probe
  assert ($failed.exit_code != 0)
  assert ($failed.stderr | str contains "credential job concluded success, not skipped")
  assert equal (writes | skip $before | get path) [$"repos/($OPS)/actions/workflows/credential-runner.yml/dispatches"]
  set-faults []
  refuses "probe --fresh" probe
  # An interrupted step dispatched but did not record the run: it is adopted by its unique title.
  change-state {|s| $s | merge {probe_run: null} }
  let before = writes | length
  let adopted = rollout probe
  assert ($adopted.exit_code != 0)
  assert ($adopted.stdout | str contains "adopting probe run")
  assert ($adopted.stderr | str contains "credential job concluded success, not skipped")
  assert equal (writes | length) $before "adopting the probe dispatched again"
  set-faults [dispatch-without-id]
  let out = succeeds probe --fresh
  set-faults []
  assert ($out | str contains "now pins it")
  let probed = state
  let dispatches = writes | where path =~ dispatches
  assert equal ($dispatches | length) 2
  assert equal ($dispatches | last | get body.inputs.probe) "true"
  assert equal ($dispatches | last | get body.inputs.request | from json) {delivery_id: $probed.probe_delivery}
  assert equal (writes | last | select method body) {method: PATCH, body: {name: CREDENTIAL_WORKFLOW_SHA, value: $merged.ops_merge}}
  idempotent probe

  # Mirror: one commit with the live workflow and the record, on which the repair test still passes.
  set-ref $OPS heads/trunk (sha someone-else)
  refuses "ops trunk moved" mirror
  set-ref $OPS heads/trunk $merged.ops_merge
  let out = succeeds mirror
  assert ($out | str contains "REVIEW POINT: mirror of v38")
  let mirrored = state
  let runner = file-text $CODE $mirrored.mirror_head ops/runner.yml
  assert equal $runner (file-text $OPS $merged.ops_merge ".github/workflows/runner.yml")
  assert equal (file-text $CODE $mirrored.mirror_head $mirrored.evidence_name) $released.evidence
  repair-test-passes $root $runner
  idempotent mirror
  # What a commit changes comes from complete trees; one GitHub cannot list completely refuses.
  set-faults [tree-truncated]
  refuses "cannot list the tree" mirror
  set-faults []

  # trunk moved during review: BEHIND refuses; the mirror step is reset and rebuilt on new trunk.
  change-pull $CODE $mirrored.mirror_pr {|p| $p | merge {merge_state: BEHIND} }
  refuses "not CLEAN" merge-mirror
  refuses "only" reset --step probe
  let moved = sha later-trunk
  change-world {|w|
    let repo = repo-of $w $CODE
    let files = $repo.commits | transpose key value | where key == $code_start | get 0.value.files
    with-repo $w $CODE ($repo | merge {commits: ($repo.commits | merge {($moved): {parents: [$code_start], files: $files, message: later}})})
  }
  set-ref $CODE heads/trunk $moved
  succeeds reset --step mirror | ignore
  let reset = state
  assert equal [$reset.mirror_head $reset.mirror_pr $reset.mirror_ci $reset.production_pinned] [null null false true]
  assert equal (ls ($env.GOLEM_ROLLOUT_STATE | path dirname) | where name =~ 'mirror-reset' | length) 1
  refuses "close the pull request and delete the branch first" mirror
  change-pull $CODE $mirrored.mirror_pr {|p| $p | merge {state: CLOSED} }
  refuses "close the pull request and delete the branch first" mirror
  change-world {|w| let repo = repo-of $w $CODE; with-repo $w $CODE ($repo | merge {refs: ($repo.refs | reject "heads/ops/runner-v38")}) }
  succeeds mirror | ignore
  let mirrored = state
  assert equal $mirrored.mirror_base $moved
  assert ($mirrored.mirror_pr != $reset.mirror_pr)
  assert equal (file-text $CODE $mirrored.mirror_head ops/runner.yml) $runner

  # Mirror merge: the same gate on the exact head, then deploy, health and image checks.
  let mirror_pr = $mirrored.mirror_pr
  change-pull $CODE $mirror_pr {|p| $p | merge {reviews: [(review "chatgpt-codex-connector" CHANGES_REQUESTED 1 --on $mirrored.mirror_head)]} }
  refuses $"changes requested by chatgpt-codex-connector on ($mirrored.mirror_head)" merge-mirror
  # Mirror merges by hand: adopted only with the recorded head and byte-identical mirrored files.
  let unmerged = snapshot
  let pushed = new-commit $CODE $mirrored.mirror_head
  set-ref $CODE heads/ops/runner-v38 $pushed
  hand-merge $CODE $mirror_pr $pushed
  refuses-unchanged $"head at merge was ($pushed)" merge-mirror
  restore $unmerged
  hand-merge $CODE $mirror_pr $mirrored.mirror_head
  change-commit-file $CODE (ref-of $CODE heads/trunk) ops/runner.yml "other bytes\n"
  refuses-unchanged "is not byte-identical to live ops" merge-mirror
  restore $unmerged
  hand-merge $CODE $mirror_pr $mirrored.mirror_head
  change-pull $CODE $mirror_pr {|p| $p | merge {base_ref: main} }
  refuses-unchanged "pull request base is main, not trunk" merge-mirror
  restore $unmerged
  hand-merge $CODE $mirror_pr $mirrored.mirror_head
  change-commit-parents $CODE (ref-of $CODE heads/trunk) [$mirrored.mirror_base $mirrored.mirror_head]
  refuses-unchanged "is not a squash merge: it has 2 parents" merge-mirror
  restore $unmerged
  hand-merge $CODE $mirror_pr $mirrored.mirror_head
  let merged_by_hand = ref-of $CODE heads/trunk
  move-trunk $CODE $mirrored.mirror_base | ignore
  refuses-unchanged $"does not contain the merge ($merged_by_hand)" merge-mirror
  restore $unmerged
  # The request for changes stands; a merge by hand is adopted regardless.
  hand-merge $CODE $mirror_pr $mirrored.mirror_head
  let by_hand = ref-of $CODE heads/trunk
  let out = succeeds merge-mirror
  assert ($out | str contains $"merged by hand at ($by_hand); the tool's gate was not applied")
  assert ($out | str contains "rollout of v38 complete")
  assert equal [(state).done (state).mirror_merge (state).mirror_review (state).deploy_trunk] [true $by_hand $"merged by hand at ($by_hand); the tool's gate was not applied" $by_hand]
  assert equal (writes | where method == PUT and path =~ $"pulls/($mirror_pr)/merge$" | length) 1 "only the hand merge"
  restore $unmerged
  # The same reviewer's later approval clears its request for changes.
  change-pull $CODE $mirror_pr {|p| $p | merge {reviews: [(review "chatgpt-codex-connector" CHANGES_REQUESTED 1) (review "chatgpt-codex-connector" APPROVED 2)]} }
  set-variable (sha someone-else)
  refuses "production CREDENTIAL_WORKFLOW_SHA is" merge-mirror
  set-variable $merged.ops_merge
  set-faults [deploy-stale-pin]
  let stale = rollout merge-mirror
  assert ($stale.exit_code != 0)
  assert ($stale.stderr | str contains "deploy used CREDENTIAL_WORKFLOW_SHA")
  assert equal (state).mirror_review "the tool's gate"
  # The merge happened before the deploy check refused; rerunning the deploy keeps its run ID.
  set-faults []
  let merge = (state).mirror_merge
  let stale_pin = "0" | fill --character 0 --width 40
  rerun-deploy $merge failure $stale_pin $stale_pin
  refuses "concluded failure" merge-mirror
  rerun-deploy $merge success $stale_pin $merged.ops_merge
  # trunk moved past the merge: --trunk names the current trunk, which must contain the merge.
  let deployed = snapshot
  let child = move-trunk $CODE
  refuses $"mise run rollout -- merge-mirror --trunk ($child)" merge-mirror
  refuses "is not the current trunk" merge-mirror --trunk $merge
  let sibling = move-trunk $CODE $mirrored.mirror_base
  refuses "is not strictly ahead" merge-mirror --trunk $sibling
  let later = move-trunk $CODE $child
  let out = succeeds merge-mirror --trunk $later
  assert ($out | str contains $"checking the deploy of trunk ($later), which contains the mirror merge ($merge)")
  assert equal [(state).done (state).deploy_trunk] [true $later]
  restore $deployed
  let out = succeeds merge-mirror
  assert ($out | str contains "rollout of v38 complete")
  assert ($out | str contains "agent image: built, cached")
  let finished = state
  assert $finished.done
  assert equal [$finished.deploy_trunk $finished.mirror_review $finished.mirror_merge_request] [$merge "the tool's gate" done]
  lock-free
  assert equal (writes | where method == PUT and path =~ "/merge$" | last | get body) {merge_method: squash, sha: $mirrored.mirror_head}
  idempotent merge-mirror
  assert ((succeeds status) | str contains "done")

  succeeds reset | ignore
  assert (not ($state | path exists))
  print "rollout: mocked state machine passed"
}

# A reviewed ops pull request that pins no runner: `ops-change` merges it through the gate or adopts
# a merge by hand, probes the merged ops commit and pins production, then mirrors the mirrored files
# it changed, or reruns the trunk deploy when it changed none.
def ops-change-flow [root: string] {
  let state = $env.GOLEM_ROLLOUT_STATE
  let lock = $"($state).lock"
  let ops_start = ref-of $OPS heads/trunk
  let code_start = ref-of $CODE heads/trunk
  let workflow = file-text $OPS $ops_start ".github/workflows/runner.yml"
  let credential = file-text $OPS $ops_start ".github/workflows/credential-runner.yml"
  let image = file-text $OPS $ops_start ".github/workflows/agent-image.yml"
  assert equal (production-pin) $ops_start
  refuses "ops-change --pr <n>" ops-change

  # Runner pins, and the host Mise the pinned image asserts, are the job of `rollout release`.
  let start = snapshot
  let pins = runner-pins $workflow
  for change in [
    [".github/workflows/runner.yml" (replaced $workflow $pins.sha256 (1..32 | each { "aa" } | str join)) "changes a runner binary pin"]
    [".github/workflows/runner.yml" (replaced $workflow $"version: ($pins.mise)" "version: 1999.1.1") "changes the host Mise version"]
    [".github/workflows/credential-runner.yml" (replaced $credential (first-match $credential '(?m)^\s+(?<value>RUNNER_RELEASE: v\d+)$') "RUNNER_RELEASE: v0") "changes a runner binary pin"]
    [".github/workflows/credential-runner.yml" (replaced $credential $"version: ((host-mise $credential).0)" "version: 1999.1.1") "changes the host Mise version"]
    [".github/workflows/agent-image.yml" (replaced $image ($IMAGE_PATHS | str join ", ") ($IMAGE_PATHS | append mise.toml | str join ", ")) "changes its push paths away from IMAGE_PATHS"]
  ] {
    let pin = ops-pull renovate/pin {($change.0): $change.1}
    refuses $change.2 ops-change --pr $pin.number
    assert (not ($state | path exists)) "a refused start recorded state"
    restore $start
  }

  # GitHub's comparison lists at most 300 files. A pull request hiding a runner pin change behind
  # 300 other files is judged from the complete trees and refused all the same.
  let noise = 1..300 | reduce --fold {} {|i, all| $all | merge {($"docs/note-($i).md"): $"note ($i)\n"} }
  let hidden = ops-pull renovate/many ($noise | merge {".github/workflows/runner.yml": (replaced $workflow $pins.sha256 (1..32 | each { "bb" } | str join))})
  let listed = hand GET $"repos/($OPS)/compare/($ops_start)...($hidden.head)" {} | get files.filename
  assert equal ($listed | length) 300
  assert (".github/workflows/runner.yml" not-in $listed) "the mock's comparison must hide runner.yml"
  refuses "changes a runner binary pin" ops-change --pr $hidden.number
  assert (not ($state | path exists)) "a refused start recorded state"
  restore $start
  # A tree GitHub cannot list completely is never judged.
  let plain = ops-pull renovate/plain {"renovate.json": "{}\n"}
  set-faults [tree-truncated]
  refuses "cannot list the tree" ops-change --pr $plain.number
  set-faults []
  assert (not ($state | path exists)) "a refused start recorded state"
  restore $start

  # A file the rollout reads after the merge that is deleted, renamed or changes its mode needs a
  # hand-made mirror change; ops-change refuses it before anything merges.
  let lint = ".github/actionlint.yaml"
  let lint_text = file-text $OPS $ops_start $lint
  for structural in [
    [{"renovate.json": "{}\n"} {|head| drop-commit-file $OPS $head $lint } "needs a hand-made mirror change outside ops-change: - .github/actionlint.yaml is deleted or renamed"]
    [{".github/lint/actionlint.yaml": $lint_text} {|head| drop-commit-file $OPS $head $lint } ".github/actionlint.yaml is deleted or renamed"]
    [{"renovate.json": "{}\n"} {|head| set-commit-mode $OPS $head $lint "100755" } ".github/actionlint.yaml changes from blob 100644 to blob 100755"]
    [{"renovate.json": "{}\n"} {|head| drop-commit-file $OPS $head ".github/workflows/credential-runner.yml" } ".github/workflows/credential-runner.yml is deleted or renamed"]
  ] {
    let pull = ops-pull renovate/structure $structural.0
    do $structural.1 $pull.head
    refuses $structural.2 ops-change --pr $pull.number
    assert (not ($state | path exists)) "a refused start recorded state"
    restore $start
  }

  # Nothing mirrored: renovate.json added and the credential workflow changed.
  # The credential workflow's mise-action digest may move; its Mise version may not (above).
  let credential_action = replaced $credential (first-match $credential 'jdx/mise-action@(?<value>[0-9a-f]{40})') (sha credential-mise-action)
  let change = ops-pull renovate/configure {"renovate.json": "{}\n", ".github/workflows/credential-runner.yml": $credential_action}
  # A runner rollout in progress, a drifted production pin and a head behind ops trunk refuse.
  {version: 1, tag: v39, summary: "Next"} | to json | save --force $state
  refuses "the rollout of v39 is in progress" ops-change --pr $change.number
  rm $state
  set-variable (sha someone-else)
  refuses "not ops trunk" ops-change --pr $change.number
  set-variable $ops_start
  let current = snapshot
  set-variable (move-trunk $OPS)
  refuses "bring the branch up to date with trunk first" ops-change --pr $change.number
  restore $current
  assert (not ($state | path exists)) "a refused start recorded state"

  # The first run records the change; an unresolved thread makes the gate refuse, and runner steps wait.
  change-pull $OPS $change.number {|p| $p | merge {threads: [(thread mallory false)]} }
  refuses "unresolved review thread by mallory on runner.yml" ops-change --pr $change.number
  let recorded = state
  assert equal [$recorded.kind $recorded.ops_base $recorded.ops_head $recorded.ops_files] [ops-change $ops_start $change.head [".github/workflows/credential-runner.yml" renovate.json]]
  refuses $"the ops change of #($change.number) is in progress" release "Next"
  refuses $"the ops change of #($change.number) is in progress" pin-ops
  refuses $"the ops change of #($change.number) is in progress" ops-change --pr ($change.number + 1)
  assert ((succeeds status) | str contains "next: mise run rollout -- ops-change")
  {pid: 999999999, host: elsewhere, command: probe} | to json --raw | save $lock
  refuses "another rollout step holds" ops-change
  rm $lock

  # Drift before the merge refuses.
  # Any number of COMMENTED reviews passes: the query lists only reviews that decide.
  change-pull $OPS $change.number {|p| $p | merge {threads: [(thread mallory true)], reviews: (1..101 | each { review "chatgpt-codex-connector" COMMENTED 1 })} }
  set-ref $OPS heads/trunk (sha someone-else)
  refuses "ops trunk moved" ops-change
  set-ref $OPS heads/trunk $ops_start
  set-variable (sha someone-else)
  refuses "production CREDENTIAL_WORKFLOW_SHA is" ops-change
  set-variable $ops_start
  set-ref $OPS heads/renovate/configure (sha pushed-later)
  refuses $"recorded ($change.head) into trunk" ops-change
  set-ref $OPS heads/renovate/configure $change.head

  # The gate passes and the tool merges; a failed probe leaves production as it was.
  set-faults [probe-fails]
  let failed = rollout ops-change
  set-faults []
  assert ($failed.exit_code != 0)
  assert ($failed.stderr | str contains "identity probe refused; production pin unchanged")
  lock-free
  let merged = state
  assert equal [$merged.ops_review $merged.ops_merge_request (production-pin) (ref-of $OPS heads/trunk)] ["the tool's gate" done $ops_start $merged.ops_merge]
  assert equal (writes | where method == PUT and path == $"repos/($OPS)/pulls/($change.number)/merge" | get body) [{merge_method: squash, sha: $change.head}]
  refuses "mise run rollout -- ops-change --fresh" ops-change

  # GitHub reruns a run only within 30 days.
  let probed = snapshot
  change-world {|w|
    let repo = repo-of $w $CODE
    let runs = $repo.runs | each {|r| if $r.workflow == "deploy.yml" and $r.head_sha == $code_start { $r | merge {created_at: "2026-01-01T00:00:00Z"} } else { $r } }
    with-repo $w $CODE ($repo | merge {runs: $runs})
  }
  let old = rollout ops-change --fresh
  assert ($old.exit_code != 0)
  assert ($old.stderr | str contains "GitHub reruns a run only within 30 days")
  assert equal [(state).production_pinned (state).deploy_run (writes | where path =~ '/rerun$' | length)] [true null 0]
  restore $probed

  # The rerun deploy reads a stale pin: refused, and resuming refuses again without a second rerun.
  set-faults [deploy-stale-pin]
  let stale = rollout ops-change --fresh
  assert ($stale.exit_code != 0)
  assert ($stale.stderr | str contains "deploy used CREDENTIAL_WORKFLOW_SHA")
  let rerun = state
  assert equal [$rerun.production_pinned (production-pin) $rerun.deploy_trunk $rerun.deploy_attempt] [true $merged.ops_merge $code_start 2]
  assert equal (writes | where path =~ '/rerun$' | length) 1
  refuses "deploy used CREDENTIAL_WORKFLOW_SHA" ops-change
  set-faults []

  # Trunk moved past the rerun: the deploy of the current trunk is checked with --trunk.
  let rerun_done = snapshot
  let later = move-trunk $CODE
  refuses $"mise run rollout -- ops-change --trunk ($later)" ops-change
  refuses "is not the current trunk" ops-change --trunk $code_start
  succeeds ops-change --trunk $later | ignore
  assert equal [(state).done (state).deploy_trunk] [true $later]
  restore $rerun_done

  # After another rerun by hand, the latest attempt carries the pin.
  let run = (state).deploy_run
  hand POST $"repos/($CODE)/actions/runs/($run)/rerun" {} | ignore
  let out = succeeds ops-change
  assert ($out | str contains $"ops change #($change.number) complete")
  assert ($out | str contains "nothing mirrored changed")
  assert ($out | str contains "agent image: not rebuilt")
  let done = state
  assert equal [$done.done $done.deploy_run $done.deploy_attempt $done.mirror_pr] [true $run 3 null]
  assert equal (writes | where path =~ '/rerun$' | length) 2 "the tool's rerun and the one by hand"
  lock-free
  idempotent ops-change

  # A mirrored change merged by hand: adopted only exactly, then mirrored and deployed by trunk CI.
  # It bumps the cache actions in runner.yml, whose mirror the repair test must still accept.
  let ops_now = ref-of $OPS heads/trunk
  let runner_now = file-text $OPS $ops_now ".github/workflows/runner.yml"
  let cache = first-match $runner_now 'actions/cache/restore@(?<value>[0-9a-f]{40} # \S+)'
  let bumped = $"(sha bumped-cache) # vNext"
  let mirrored = ops-pull renovate/actions {
    ".github/workflows/runner.yml": (replaced $runner_now $cache $bumped)
    ".github/workflows/ci.yml": $"(file-text $OPS $ops_now '.github/workflows/ci.yml')# bumped\n"
    ".github/workflows/agent-image.yml": $"(file-text $OPS $ops_now '.github/workflows/agent-image.yml')# bumped\n"
  }
  change-pull $OPS $mirrored.number {|p| $p | merge {reviews: [(review oliver CHANGES_REQUESTED 1 --on $mirrored.head)]} }
  refuses $"changes requested by oliver on ($mirrored.head)" ops-change --pr $mirrored.number
  assert equal (ls ($state | path dirname) | where name =~ $"ops-change-($change.number)-done" | length) 1
  let unmerged = snapshot
  let pushed = new-commit $OPS $mirrored.head
  set-ref $OPS heads/renovate/actions $pushed
  hand-merge $OPS $mirrored.number $pushed
  refuses-unchanged $"head at merge was ($pushed)" ops-change
  restore $unmerged
  hand-merge $OPS $mirrored.number $mirrored.head
  change-commit-file $OPS (ref-of $OPS heads/trunk) ".github/workflows/ci.yml" "other bytes\n"
  refuses-unchanged "tree at the merge is" ops-change
  restore $unmerged
  # A merge by hand that dropped a mirrored file is not the checked head, so it is not adopted.
  hand-merge $OPS $mirrored.number $mirrored.head
  drop-commit-file $OPS (ref-of $OPS heads/trunk) ".github/actionlint.yaml"
  refuses-unchanged "tree at the merge is" ops-change
  restore $unmerged
  hand-merge $OPS $mirrored.number $mirrored.head
  move-trunk $OPS | ignore
  refuses-unchanged "not adopting: ops trunk is" ops-change
  restore $unmerged
  let moved = move-trunk $OPS
  hand-merge $OPS $mirrored.number $mirrored.head
  refuses-unchanged $"sits on ($moved), not ops trunk ($ops_now)" ops-change
  restore $unmerged
  hand-merge $OPS $mirrored.number $mirrored.head
  change-commit-parents $OPS (ref-of $OPS heads/trunk) [$ops_now $mirrored.head]
  refuses-unchanged "is not a squash merge: it has 2 parents" ops-change
  restore $unmerged
  hand-merge $OPS $mirrored.number $mirrored.head
  let out = succeeds ops-change
  let opened = state
  assert ($out | str contains $"merged by hand at ($opened.ops_merge); the tool's gate was not applied")
  assert ($out | str contains $"REVIEW POINT: mirror of ops #($mirrored.number)")
  assert ($out | str contains "Resume after review: mise run rollout -- ops-change")
  for path in [ci.yml agent-image.yml runner.yml] {
    assert equal (file-text $CODE $opened.mirror_head $"ops/($path)") (file-text $OPS $opened.ops_merge $".github/workflows/($path)")
  }
  let runner_mirror = file-text $CODE $opened.mirror_head ops/runner.yml
  assert (($runner_mirror | str contains $bumped) and not ($runner_mirror | str contains $cache))
  repair-test-passes $root $runner_mirror
  assert equal (production-pin) $opened.ops_merge
  change-pull $CODE $opened.mirror_pr {|p| $p | merge {threads: [(thread "renovate[bot]" false)]} }
  refuses "unresolved review thread by renovate[bot] on runner.yml" ops-change
  change-pull $CODE $opened.mirror_pr {|p| $p | merge {threads: [(thread "renovate[bot]" true)]} }
  let out = succeeds ops-change
  assert ($out | str contains "agent image: built, cached")
  let finished = state
  assert equal [$finished.done $finished.mirror_review $finished.deploy_trunk $finished.deploy_attempt] [true "the tool's gate" $finished.mirror_merge 1]
  assert equal (writes | where path =~ '/rerun$' | length) 2 "the mirror merge deploys without a rerun"
  idempotent ops-change
  succeeds reset | ignore
  print "rollout: mocked ops change passed"
}

def main [] {
  let root = $env.FILE_PWD | path dirname
  pure-checks $root
  state-location $root
  let scratch = $nu.temp-dir | path join $"isp-golem-xiv-rollout-test-(random uuid)"
  mkdir $scratch
  let result = try {
    with-env {
      GOLEM_ROLLOUT_MOCK: ($root | path join tools fixtures rollout-mock.nu)
      GOLEM_ROLLOUT_WORLD: ($scratch | path join world.json)
      GOLEM_ROLLOUT_STATE: ($scratch | path join state.json)
      GOLEM_ROLLOUT_POLL_SECONDS: "0"
      GOLEM_ROLLOUT_TIMEOUT_SECONDS: "0"
      # The author email the tool tags with and compares, whatever this machine's Git config says.
      GIT_CONFIG_COUNT: "1"
      GIT_CONFIG_KEY_0: "user.email"
      GIT_CONFIG_VALUE_0: "agent@example.invalid"
    } {
      initial-world $root | to json | save $env.GOLEM_ROLLOUT_WORLD
      state-machine $root
      ops-change-flow $root
    }
    null
  } catch {|error| $error }
  rm --recursive --force $scratch
  # The raw error keeps the failing assertion's span.
  if $result != null { $result.raw }
}
