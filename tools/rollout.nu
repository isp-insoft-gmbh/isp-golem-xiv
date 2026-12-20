#!/usr/bin/env nu
# Rolls a runner change out to golems in the order docs/OPERATIONS.md#release-and-verify describes:
# release, ops pin, reviewed ops merge, no-seat identity probe and production pin, mirror, reviewed
# mirror merge with deploy, health and agent image checks.
# Each step re-reads GitHub, checks exact SHAs and refuses on drift instead of repairing it.
# Steps record their progress in one JSON state file, so rerunning a step resumes it without
# repeating a completed write; the two review points stop and print the exact resume command.
# `ops-change` carries a reviewed ops pull request that pins no runner through the same merge gate,
# probe, production pin, mirror and deploy checks; it shares the state file and lock with them.

const CODE = "isp-insoft-gmbh/isp-golem-xiv"
const OPS = "isp-insoft-gmbh/isp-golem-xiv-ops"
const OWNER = "isp-insoft-gmbh"
const HEALTH = "https://isp-golem-xiv.isp-insoft-gmbh.workers.dev/health"
const RUNNER_WORKFLOW = ".github/workflows/runner.yml"
const CREDENTIAL_WORKFLOW = ".github/workflows/credential-runner.yml"
const AGENT = "isp-golem-xiv agent"
const CODEX_BOT = "chatgpt-codex-connector"
# The probe job ignores both inputs, which the workflow requires; these match earlier manual probes.
const PROBE_INPUTS = {repo: "isp-insoft-gmbh/isp-golem-xiv", golem: "identity-probe"}
# Live ops file and its byte-for-byte mirror in this repository.
const MIRROR = [
  [ops code];
  [".github/workflows/runner.yml" "ops/runner.yml"]
  [".github/workflows/agent-image.yml" "ops/agent-image.yml"]
  [".github/workflows/ci.yml" "ops/ci.yml"]
  [".github/actionlint.yaml" "ops/actionlint.yaml"]
  ["mise.toml" "ops/mise.toml"]
]
# The push paths of ops/agent-image.yml: no other ops trunk push starts the agent image build.
export const IMAGE_PATHS = [".github/workflows/runner.yml" ".github/workflows/agent-image.yml"]
const EMPTY = {
  version: 1
  # `runner` for a runner rollout, `ops-change` for an ops change.
  kind: runner
  summary: null
  source: null
  tag: null
  tag_object: null
  release_run: null
  sha256: null
  mise: null
  evidence_name: null
  evidence: null
  ops_base: null
  ops_previous: null
  ops_branch: null
  ops_head: null
  ops_pin_blob: null
  ops_pr: null
  # An ops change: the ops paths its pull request changes.
  ops_files: null
  ops_ci: false
  ops_review: null
  ops_merge_request: null
  ops_merge: null
  ops_merged_ci: false
  ops_branch_cleanup: null
  probe_delivery: null
  probe_run: null
  production_pinned: false
  mirror_base: null
  mirror_branch: null
  mirror_head: null
  mirror_pr: null
  mirror_ci: false
  mirror_review: null
  mirror_merge_request: null
  mirror_merge: null
  deploy_run: null
  deploy_attempt: null
  deploy_trunk: null
  image: null
  done: false
}

# --- pure checks, exported for tools/rollout-test.nu -------------------------------------------

export def tag-number [tag: string] {
  if $tag !~ '^v\d+$' { error make {msg: $"not a release tag: ($tag)"} }
  $tag | str substring 1.. | into int
}

# The ordinary runner pins in ops runner.yml: release tag, binary SHA-256 and host Mise version.
export def runner-pins [workflow: string] {
  let url = $workflow | parse --regex '(?m)^ {10}RUNNER_RELEASE_URL: https://github\.com/isp-insoft-gmbh/isp-golem-xiv/releases/download/(?<tag>v\d+)$'
  let sha = $workflow | parse --regex '(?m)^ {10}RUNNER_SHA256: (?<sha>[0-9a-f]{64})$'
  let mise = $workflow | parse --regex '(?m)^ {10}version: (?<mise>\d{4}\.\d{1,2}\.\d{1,3})$'
  if ($url | length) != 1 or ($sha | length) != 1 or ($mise | length) != 1 {
    error make {msg: "ops runner.yml must pin exactly one release URL, one RUNNER_SHA256 and one Mise version"}
  }
  {tag: $url.0.tag, sha256: $sha.0.sha, mise: $mise.0.mise}
}

# runner.yml with the new pins; refuses a downgrade and any change beyond the pin lines.
export def pin-runner [workflow: string, tag: string, sha256: string, mise: string] {
  let old = runner-pins $workflow
  if (tag-number $tag) <= (tag-number $old.tag) {
    error make {msg: $"ops already pins ($old.tag); refusing to pin ($tag), which is not newer"}
  }
  if $sha256 !~ '^[0-9a-f]{64}$' or $mise !~ '^\d{4}\.\d{1,2}\.\d{1,3}$' { error make {msg: "invalid runner digest or Mise version"} }
  let pinned = $workflow
    | str replace --regex '(?m)^( {10}RUNNER_RELEASE_URL: https://github\.com/isp-insoft-gmbh/isp-golem-xiv/releases/download/)v\d+$' ('${1}' + $tag)
    | str replace --regex '(?m)^( {10}RUNNER_SHA256: )[0-9a-f]{64}$' ('${1}' + $sha256)
    | str replace --regex '(?m)^( {10}version: )\d{4}\.\d{1,2}\.\d{1,3}$' ('${1}' + $mise)
  if (runner-pins $pinned) != {tag: $tag, sha256: $sha256, mise: $mise} { error make {msg: "pinning runner.yml failed"} }
  let before = $workflow | lines
  let after = $pinned | lines
  let changed = 0..<($before | length) | where {|i| ($before | get $i) != ($after | get $i) } | length
  if ($before | length) != ($after | length) or $changed > 3 { error make {msg: "pinning runner.yml changed more than its pin lines"} }
  $pinned
}

# The push paths that start the agent-image workflow, from its one-line `paths: [...]`.
export def image-paths [workflow: string] {
  $workflow | parse --regex '(?m)^    paths: \[(?<paths>[^\]]+)\]$' | get paths | each {|paths| $paths | split row ", " } | flatten
}

# The Mise `version` inputs of the mise-action steps of a workflow that hands its installed Mise
# to a pinned runner, as runner.yml and credential-runner.yml do with `--prepare "$(command -v
# mise)"`: the runner's embedded image asserts that exact Mise. Null for any other workflow.
export def host-mise [workflow: string] {
  if not ($workflow | str contains '"$(command -v mise)"') { return null }
  let jobs = $workflow | from yaml | default {} | get -o jobs | default {}
  $jobs | values | each {|job| $job.steps? | default [] } | flatten
    | where {|step| ($step.uses? | default "") starts-with "jdx/mise-action@" }
    | each {|step| $step.with?.version? | default "" | into string }
}

# Why an ops change may not carry this change of `path`. Runner binary pins, and the host Mise
# version a pinned runner's agent image asserts, change only with a verified release: through
# `rollout release` for runner.yml, by hand for credential-runner.yml. Push paths of
# agent-image.yml other than IMAGE_PATHS would leave this tool waiting for the wrong image runs
# and fail its own test on the mirror.
export def pin-changes [path: string, before: string, after: string] {
  let binary = {|text| $text | lines | where {|line| $line =~ '^\s*RUNNER_(RELEASE_URL|RELEASE|SHA256):' } | each {|line| $line | str trim } }
  let mise = (host-mise $before) != (host-mise $after)
  let triggers = $path == ".github/workflows/agent-image.yml" and (image-paths $after) != $IMAGE_PATHS
  [
    [((do $binary $before) != (do $binary $after)) $"($path) changes a runner binary pin; pinning a runner is the job of `mise run rollout -- release`"]
    [$mise $"($path) changes the host Mise version its pinned runner's image asserts; that is a runner or credential runner pin change, outside ops-change"]
    [$triggers $"($path) changes its push paths away from IMAGE_PATHS in tools/rollout.nu; change both by hand, outside ops-change"]
  ] | where {|check| $check.0 } | each {|check| $check.1 }
}

def bot-login [login] { $login | default "" | str replace --regex '\[bot\]$' "" }

# Whether Codex completed code and security review of exactly `head` without unresolved findings.
export def codex-review [comments: list, head: string] {
  let states = $comments
    | where {|c| (bot-login $c.author?.login?) == $CODEX_BOT and $c.author?.__typename? == "Bot" }
    | each {|c| $c.body | parse --regex 'codex-review-state:v1 (?<state>\{.*\}) -->' | get -o 0.state }
    | compact
  if ($states | is-empty) { return {passed: false, why: "no Codex review summary"} }
  let state = try { $states | last | from json } catch { null }
  if $state == null { return {passed: false, why: "unreadable Codex review state"} }
  let code = $state.code_review? | default {}
  let security = $state.security_review? | default {}
  # Clean completed reviews on #134 and #136 report the security review's findings as null, not
  # false; only a review with findings reports true. So code review must say false, security not true.
  let passed = (
    $code.commit_sha? == $head and $code.status? == "completed" and $code.has_unresolved_findings? == false
    and $security.commit_sha? == $head and $security.status? == "completed" and $security.has_unresolved_findings? != true
  )
  {passed: $passed, why: $"Codex code review ($code.status? | default unknown) on ($code.commit_sha? | default none), security review ($security.status? | default unknown) on ($security.commit_sha? | default none)"}
}

# The merge gate. `pr` is the GraphQL pull request. Without a completed clean Codex review of
# exactly `head` the tool never merges; a merge done by hand is adopted by `adoption-failures`.
export def review-gate [pr: record, head: string, operator: string] {
  mut failures = []
  if $pr.state != "OPEN" { $failures ++= [$"pull request is ($pr.state), not open"] }
  if $pr.mergeStateStatus != "CLEAN" { $failures ++= [$"merge state is ($pr.mergeStateStatus), not CLEAN"] }
  if $pr.headRefOid != $head { $failures ++= [$"head moved to ($pr.headRefOid), reviewed ($head)"] }
  if $pr.baseRefName != "trunk" { $failures ++= [$"base is ($pr.baseRefName), not trunk"] }
  if $pr.reviewThreads.totalCount != 0 { $failures ++= [$"($pr.reviewThreads.totalCount) review threads; read them and resolve the change by hand"] }
  if $pr.reviews.totalCount > ($pr.reviews.nodes | length) or $pr.comments.totalCount > ($pr.comments.nodes | length) {
    $failures ++= ["too many reviews or comments to check"]
  }
  for review in ($pr.reviews.nodes | where state != "APPROVED") {
    $failures ++= [$"unexpected ($review.state) review by ($review.author?.login? | default ghost)"]
  }
  let expected = [$CODEX_BOT $operator]
  for comment in ($pr.comments.nodes | where {|c| (bot-login $c.author?.login?) not-in $expected }) {
    $failures ++= [$"unexpected comment by ($comment.author?.login? | default ghost); read it"]
  }
  let codex = codex-review $pr.comments.nodes $head
  if not $codex.passed {
    $failures ++= [$"($codex.why); without that review only a merge by hand is possible, which the step then adopts"]
  }
  {failures: $failures, review: (if $codex.passed { "Codex review" } else { null })}
}

const OUTSIDE = "Codex gate not applied by this tool"

# How an adopted merge came about. Only a merge request this tool sent, after its gate passed,
# and whose answer it never recorded is ambiguous: it may have merged, or a person may have.
export def merge-attribution [request, merge: string] {
  if $request == "sent" {
    $"merged at ($merge) after the Codex gate passed; this tool sent the merge request but did not record its outcome, so a person may also have merged it by hand"
  } else {
    $"merged outside the tool at ($merge); ($OUTSIDE)"
  }
}

# Whether a merged pull request may be adopted: merged, with exactly the recorded head, and every
# [what, actual, expected] content check equal.
export def adoption-failures [pr: record, head: string, checks: list] {
  [
    [($pr.merged == true) "pull request is not merged"]
    [($pr.merge_commit_sha? != null) "pull request has no merge commit"]
    [($pr.head.sha == $head) $"head at merge was ($pr.head.sha), the tool recorded ($head)"]
    [($pr.base.ref == "trunk") $"pull request base is ($pr.base.ref), not trunk"]
  ] ++ ($checks | each {|check| [($check.1 == $check.2) $"($check.0) at the merge is ($check.1), expected ($check.2)"] })
  | where {|check| not $check.0 } | each {|check| $check.1 }
}

# Actions job logs prefix each line with an RFC 3339 timestamp.
export def log-lines [log: string] {
  $log | lines | each {|line| $line | ansi strip | str trim --right | str replace --regex '^\d{4}-\d\d-\d\dT[0-9:.]+Z ' "" }
}

export def probe-verdict [run: record, jobs: list, ops_sha: string, delivery: string] {
  let job = {|name| $jobs | where name == $name | get -o 0.conclusion }
  [
    [($run.head_sha == $ops_sha) $"probe ran on ($run.head_sha), not the merged ops commit ($ops_sha)"]
    [($run.path == $CREDENTIAL_WORKFLOW) $"probe ran ($run.path)"]
    [($run.event == "workflow_dispatch") $"probe event was ($run.event)"]
    [($run.head_branch == "trunk") $"probe ran on ($run.head_branch)"]
    [($run.run_attempt == 1) $"probe is attempt ($run.run_attempt)"]
    [($run.display_title == $"credential ($delivery)") $"probe run is titled ($run.display_title)"]
    [($run.conclusion == "success") $"probe concluded ($run.conclusion)"]
    [((do $job identity_probe) == "success") $"identity_probe concluded (do $job identity_probe | default missing)"]
    [((do $job credential) == "skipped") $"credential job concluded (do $job credential | default missing), not skipped"]
    [(($jobs | length) == 2) $"probe has ($jobs | length) jobs, expected identity_probe and credential"]
  ] | where {|check| not $check.0 } | each {|check| $check.1 }
}

export def deploy-verdict [log: string, trunk: string, ops_sha: string] {
  let lines = log-lines $log
  let pins = $lines | parse --regex '^\s+CREDENTIAL_WORKFLOW_SHA: (?<sha>\S*)$' | get sha
  [
    [(($pins | is-not-empty) and ($pins | all {|pin| $pin == $ops_sha })) $"deploy used CREDENTIAL_WORKFLOW_SHA ($pins | uniq | str join ', ' | default none), expected ($ops_sha)"]
    [($"Deployed isp-golem-xiv at ($trunk)" in $lines) $"deploy log does not report deploying ($trunk)"]
    [("Skip superseded trunk revision" not-in $lines) "deploy skipped a superseded trunk revision"]
  ] | where {|check| not $check.0 } | each {|check| $check.1 }
}

# "built, cached" or "cache hit" when the ops agent-image job warmed the cache; errors otherwise.
export def image-verdict [job: record, log: string] {
  let step = {|name| $job.steps | where name == $name | get -o 0.conclusion }
  if $job.conclusion != "success" { error make {msg: $"agent-image job concluded ($job.conclusion)"} }
  if (do $step "Look for the cached agent image") != "success" { error make {msg: "agent-image cache lookup did not succeed"} }
  match (do $step "Build the agent image") {
    "skipped" => "cache hit"
    "success" => {
      if "golem image: built, cached" not-in (log-lines $log) { error make {msg: "agent-image built the image but did not log 'golem image: built, cached'"} }
      "built, cached"
    }
    $other => { error make {msg: $"agent-image build step concluded ($other | default missing)"} }
  }
}

# The step that continues a rollout in this state.
export def next-step [state] {
  if $state != null and $state.kind? == "ops-change" and not $state.done { return "ops-change" }
  if $state == null or $state.done or $state.evidence == null { return "release" }
  if not $state.ops_ci { return "pin-ops" }
  if not $state.ops_merged_ci { return "merge-ops" }
  if not $state.production_pinned { return "probe" }
  if not $state.mirror_ci { return "mirror" }
  "merge-mirror"
}

# --- boundary -----------------------------------------------------------------------------------

# Every call to GitHub, production health and Node passes here. GOLEM_ROLLOUT_MOCK names a Nu
# script that stands in for them in tools/rollout-test.nu; a script's main gets no stdin, so the
# request body travels in GOLEM_ROLLOUT_MOCK_INPUT. It is a test hook with the trust of PATH.
def --wrapped external [program: string, ...args] {
  let input = $in
  let mock = $env.GOLEM_ROLLOUT_MOCK? | default ""
  if ($mock | is-empty) {
    $input | run-external $program ...$args | complete
  } else {
    with-env {GOLEM_ROLLOUT_MOCK_INPUT: ($input | default "")} {
      run-external $nu.current-exe "--no-config-file" $mock $program ...$args | complete
    }
  }
}

# Request bodies go through stdin and are never part of an error message.
def --wrapped gh [...args] {
  let result = $in | external "gh" ...$args
  if $result.exit_code != 0 {
    # Wrapped arguments can arrive as globs.
    let request = $args | each {|a| $a | into string } | where {|a| not ($a | str starts-with "query=") } | first 5 | str join " "
    error make {msg: $"gh ($request) failed: ($result.stderr | str trim)"}
  }
  $result.stdout
}

def api [path: string] { gh api $path | from json }

# Every page of a list endpoint.
def api-all [path: string] {
  gh api --paginate --slurp $path | from json | reduce --fold [] {|page, all| $all ++ $page }
}

def api-or-null [path: string] {
  let result = external "gh" api $path
  if $result.exit_code == 0 { return ($result.stdout | from json) }
  if ($result.stderr | str contains "HTTP 404") { return null }
  error make {msg: $"gh api ($path) failed: ($result.stderr | str trim)"}
}

def send [method: string, path: string, body: record] {
  $body | to json --raw | gh api --method $method $path --input - | from json
}

def health-version [] {
  let health = if ($env.GOLEM_ROLLOUT_MOCK? | default "" | is-not-empty) {
    let result = external "health"
    if $result.exit_code == 0 { $result.stdout | from json } else { {} }
  } else {
    try { http get --max-time 15sec --redirect-mode error $HEALTH } catch { {} }
  }
  if ($health.app? | default "") != "isp-golem-xiv" { return null }
  $health.version?
}

def ref-sha [repo: string, ref: string] { (api $"repos/($repo)/git/ref/($ref)").object.sha }

def ref-sha-or-null [repo: string, ref: string] { api-or-null $"repos/($repo)/git/ref/($ref)" | get -o object.sha }

def file [repo: string, path: string, ref: string] {
  let found = api $"repos/($repo)/contents/($path)?ref=($ref)"
  if ($found.type? != "file") or ($found.encoding? != "base64") { error make {msg: $"($repo):($path) at ($ref) is not a base64 file"} }
  let base64 = $found.content | str replace --all "\n" ""
  {sha: $found.sha, base64: $base64, text: ($base64 | decode base64 | decode utf-8)}
}

def author [] {
  let user = api user
  let configured = do { ^git config user.email } | complete
  let email = $configured.stdout | str trim
  {name: $AGENT, email: (if ($email | is-empty) { $"($user.id)+($user.login)@users.noreply.github.com" } else { $email })}
}

def operator [] { (api user).login }

def credential-pin [] {
  api-or-null $"repos/($CODE)/environments/production/variables/CREDENTIAL_WORKFLOW_SHA" | get -o value
}

def pull [repo: string, number: int] { api $"repos/($repo)/pulls/($number)" }

def pull-facts [repo: string, number: int] {
  let name = $repo | split row "/"
  let query = 'query($owner: String!, $name: String!, $number: Int!) { repository(owner: $owner, name: $name) { pullRequest(number: $number) { state headRefOid baseRefName mergeStateStatus reviewThreads(first: 1) { totalCount } reviews(first: 100) { totalCount nodes { author { login } state } } comments(first: 100) { totalCount nodes { author { login __typename } body } } } } }'
  let facts = {||
    gh api graphql -f $"query=($query)" -f $"owner=($name.0)" -f $"name=($name.1)" -F $"number=($number)" | from json | get data.repository.pullRequest
  }
  # GitHub computes the merge state lazily and reports UNKNOWN until it has.
  wait-for $"merge state of ($repo)#($number)" 5min {||
    let pr = do $facts
    if $pr.state == "OPEN" and $pr.mergeStateStatus == "UNKNOWN" { null } else { $pr }
  }
}

def tree-of [repo: string, commit: string] { (api $"repos/($repo)/git/commits/($commit)").tree.sha }

# How many commits `head` is ahead of `base`, refusing unless it strictly descends from it. The
# comparison's `files` list stops at 300 files, so it never decides what a change contains.
def commits-ahead [repo: string, base: string, head: string] {
  let comparison = api $"repos/($repo)/compare/($base)...($head)"
  if $comparison.status != "ahead" or $comparison.behind_by != 0 {
    error make {msg: $"($repo) ($head) is not strictly ahead of ($base)"}
  }
  $comparison.ahead_by
}

# Every file, symlink and submodule of a commit as {path, mode, type, sha}, from its complete
# recursive tree; a tree GitHub cannot list completely refuses.
def tree-entries [repo: string, commit: string] {
  let tree = api $"repos/($repo)/git/trees/(tree-of $repo $commit)?recursive=1"
  if $tree.truncated? != false { error make {msg: $"GitHub cannot list the tree of ($repo)@($commit) completely; refusing to judge its changes"} }
  $tree.tree | where type != tree | select path mode type sha
}

# Every path whose blob, mode or type differs between two lists of tree entries, with its blob on
# each side (null where it is absent or not a blob).
def changed-paths [before: list, after: list] {
  let side = {|entries, key, blob|
    $entries | each {|entry| {path: $entry.path, ($key): $"($entry.mode) ($entry.type) ($entry.sha)", ($blob): (if $entry.type == blob { $entry.sha })} }
  }
  do $side $before before before_blob | join --outer (do $side $after after after_blob) path
    | where {|entry| $entry.before? != $entry.after? }
    | each {|entry| {path: $entry.path, before: $entry.before_blob?, after: $entry.after_blob?} } | sort-by path
}

# What `head` changes on `base`, which it strictly descends from.
def compare-files [repo: string, base: string, head: string] {
  let files = changed-paths (tree-entries $repo $base) (tree-entries $repo $head) | get path
  {ahead: (commits-ahead $repo $base $head), files: $files}
}

# The ops paths the rollout reads at the merged ops commit: each mirrored file, which the mirror
# copies and every later step compares, and the credential workflow the identity probe dispatches.
export def required-ops-paths [] { $MIRROR | get ops | append $CREDENTIAL_WORKFLOW }

# Why an ops change from tree entries `before` to `after` would leave the rollout unable to finish
# after its merge: a required path missing, deleted or renamed, or changing its mode or type.
export def structure-failures [before: list, after: list] {
  required-ops-paths | each {|path|
    let old = $before | where path == $path | get -o 0
    let new = $after | where path == $path | get -o 0
    if $old == null {
      $"($path) is missing on ops trunk"
    } else if $new == null {
      $"($path) is deleted or renamed"
    } else if [$new.mode $new.type] != [$old.mode $old.type] {
      $"($path) changes from ($old.type) ($old.mode) to ($new.type) ($new.mode)"
    }
  } | compact
}

# A blob's text; "" for a path absent on that side.
def blob-text [repo: string, blob] {
  if $blob == null { return "" }
  (api $"repos/($repo)/git/blobs/($blob)").content | str replace --all "\n" "" | decode base64 | decode utf-8
}

# --- waiting ------------------------------------------------------------------------------------

def limit [default: duration] {
  let seconds = $env.GOLEM_ROLLOUT_TIMEOUT_SECONDS? | default ""
  if ($seconds | is-empty) { $default } else { ($seconds | into int) * 1sec }
}

# Polls `check` until it returns non-null; errors in `check` end the wait.
def wait-for [what: string, timeout: duration, check: closure] {
  let interval = ($env.GOLEM_ROLLOUT_POLL_SECONDS? | default "20" | into int) * 1sec
  let deadline = (date now) + (limit $timeout)
  loop {
    let result = do $check
    if $result != null { return $result }
    if (date now) > $deadline { error make {msg: $"timed out waiting for ($what); rerun the same command to resume"} }
    print $"waiting for ($what)"
    sleep $interval
  }
}

# The `ci` check GitHub Actions reports on exactly this commit.
def ci-check [repo: string, sha: string] {
  let listed = api $"repos/($repo)/commits/($sha)/check-runs?check_name=ci&per_page=100"
  # GitHub lists the latest check run per check suite by default, so this is normally one; an
  # incomplete listing could still hide a failed one, so it refuses rather than judge part of it.
  if $listed.total_count > ($listed.check_runs | length) { error make {msg: $"($repo)@($sha) has more ci check runs than one page lists; check them by hand"} }
  let checks = $listed.check_runs | where {|c| $c.app?.slug? == "github-actions" }
  if ($checks | is-empty) or ($checks | any {|c| $c.status != "completed" }) { return null }
  let failed = $checks | where conclusion != "success"
  if ($failed | is-not-empty) { error make {msg: $"ci concluded ($failed.0.conclusion) on ($repo)@($sha)"} }
  true
}

def wait-ci [repo: string, sha: string] {
  wait-for $"ci on ($repo)@($sha)" 60min {|| ci-check $repo $sha } | ignore
}

# The latest run of a workflow for a push of exactly `sha`; null while it is missing or running.
def workflow-run [repo: string, workflow: string, sha: string, query: string = ""] {
  let runs = api $"repos/($repo)/actions/workflows/($workflow)/runs?head_sha=($sha)&event=push&per_page=20($query)"
    | get workflow_runs | where head_sha == $sha
  if ($runs | is-empty) { return null }
  let run = $runs | sort-by id | last
  if $run.status != "completed" { return null }
  if $run.conclusion != "success" { error make {msg: $"($workflow) run ($run.id) on ($repo)@($sha) concluded ($run.conclusion)"} }
  $run
}

def wait-workflow [repo: string, workflow: string, sha: string, timeout: duration] {
  wait-for $"($workflow) on ($repo)@($sha)" $timeout {|| workflow-run $repo $workflow $sha }
}

def jobs [repo: string, run: int] { api $"repos/($repo)/actions/runs/($run)/jobs?per_page=100" | get jobs }

# Fetched only to match fixed lines; never printed.
def job-log [repo: string, job: int] { gh api --allow-escape-sequences $"repos/($repo)/actions/jobs/($job)/logs" }

# --- state --------------------------------------------------------------------------------------

# In the Git common directory of the clone holding this script: it survives reboots, is shared
# by every worktree of that clone, and is never committed. GOLEM_ROLLOUT_STATE overrides it.
def state-path [] {
  let override = $env.GOLEM_ROLLOUT_STATE? | default ""
  if ($override | is-not-empty) { return $override }
  let common = do { ^git -C ($env.FILE_PWD | path dirname) rev-parse --path-format=absolute --git-common-dir } | complete
  if $common.exit_code != 0 { error make {msg: $"cannot find the Git common directory for rollout state: ($common.stderr | str trim)"} }
  $common.stdout | str trim | path join "isp-golem-xiv-rollout.json"
}

def load-state [] {
  let path = state-path
  if not ($path | path exists) { return null }
  let state = open --raw $path | decode utf-8 | from json
  if $state.version? != 1 { error make {msg: $"($path) is not a version 1 rollout state"} }
  $EMPTY | merge $state
}

def save-state [state: record] {
  let path = state-path
  $state | to json | save --force $"($path).tmp"
  mv --force $"($path).tmp" $path
  $state
}

# Moves the state aside, or with --keep copies it, next to the live state file.
def archive-state [state: record, reason: string, --keep] {
  let path = state-path
  let label = if $state.kind == "ops-change" { $"ops-change-($state.ops_pr)" } else { $state.tag | default untagged }
  let archived = $path | str replace --regex '\.json$' $"-($label)-($reason)-(date now | format date '%Y%m%dT%H%M%S').json"
  if $keep { cp $path $archived } else { mv $path $archived }
  print $"archived ($path) as ($archived)"
}

def require [step: string] {
  let state = load-state
  if $state != null and $state.kind == "ops-change" {
    if not $state.done { error make {msg: $"the ops change of #($state.ops_pr) is in progress; finish it first: mise run rollout -- ops-change"} }
    error make {msg: $"the ops change of #($state.ops_pr) is done; `mise run rollout -- release '<summary>'` starts a runner rollout"}
  }
  if $state != null and $state.done {
    if $step == "merge-mirror" { return $state }
    error make {msg: $"the rollout of ($state.tag) is done; `mise run rollout -- release '<summary>'` starts the next"}
  }
  let next = next-step $state
  let order = [release pin-ops merge-ops probe mirror merge-mirror]
  if ($order | enumerate | where item == $next | get 0.index) < ($order | enumerate | where item == $step | get 0.index) {
    error make {msg: $"($step) comes after ($next); run: mise run rollout -- ($next)"}
  }
  $state
}

def resume-hint [step: string] {
  let command = match $step {
    "release" => "mise run rollout -- release '<summary>'"
    $other => $"mise run rollout -- ($other)"
  }
  print $"next: ($command)"
}

def review-stop [what: string, url: string, head: string, step: string] {
  print ""
  print $"REVIEW POINT: ($what)"
  print $"  ($url) at ($head)"
  print "  Read every comment, review and thread; the gate refuses any thread, any review other than an approval and any comment not by Codex or you."
  print "  The gate also requires a CLEAN merge state, green ci on this exact head and a completed Codex review of it without unresolved findings."
  print $"  Resume after review: mise run rollout -- ($step)"
  print "  Codex reviews only when the pull request opens; if it cannot review this head, merge by hand (squash, head unchanged)"
  print $"  and rerun the same command: it adopts that merge, recording that the tool did not apply the Codex gate."
}

# --- release ------------------------------------------------------------------------------------

def latest-tag [] {
  let tags = api-all $"repos/($CODE)/git/matching-refs/tags/v?per_page=100"
    | where ref =~ '^refs/tags/v\d+$'
    | each {|ref| {tag: ($ref.ref | str replace "refs/tags/" ""), object: $ref.object.sha, type: $ref.object.type} }
    | insert number {|t| tag-number $t.tag }
  if ($tags | is-empty) { return null }
  let latest = $tags | sort-by number | last
  if $latest.type != "tag" { return ($latest | insert target $latest.object | insert message null | insert tagger null | insert tagger_email null) }
  let annotation = api $"repos/($CODE)/git/tags/($latest.object)"
  $latest | insert target $annotation.object.sha | insert message ($annotation.message | str trim) | insert tagger $annotation.tagger?.name? | insert tagger_email $annotation.tagger?.email?
}

def require-deployed-trunk [trunk: string] {
  for workflow in [ci.yml deploy.yml] {
    if (workflow-run $CODE $workflow $trunk) == null { error make {msg: $"($workflow) has not passed on trunk ($trunk); wait for it or fix it first"} }
  }
  let deployed = health-version
  if $deployed != $trunk { error make {msg: $"/health reports ($deployed | default unknown), not trunk ($trunk)"} }
}

# A rollout whose later steps must refuse is refused before it burns a release number.
def require-continuable [code_trunk: string] {
  let ops_trunk = ref-sha $OPS heads/trunk
  let pinned = credential-pin
  if $pinned != $ops_trunk {
    error make {msg: $"production CREDENTIAL_WORKFLOW_SHA is ($pinned | default unset), not ops trunk ($ops_trunk); the probe step could not rotate it"}
  }
  require-mirror $ops_trunk $code_trunk
  (runner-pins (file $OPS $RUNNER_WORKFLOW $ops_trunk).text).tag
}

# "success" or "failed" once the tag's release runs for `target` finished, else null.
def release-outcome [tag: string, target: string] {
  let runs = api $"repos/($CODE)/actions/workflows/release.yml/runs?branch=($tag)&event=push&per_page=10"
    | get workflow_runs | where {|run| $run.head_branch == $tag and $run.head_sha == $target and $run.status == "completed" }
  if ($runs | is-empty) { null } else if ($runs | all {|run| $run.conclusion == "success" }) { "success" } else { "failed" }
}

def tag-release [state: record] {
  let trunk = ref-sha $CODE heads/trunk
  let ops_pins = require-continuable $trunk
  let latest = latest-tag
  # An interrupted release left this rollout's own tag: annotated by the tool with this summary.
  # Adopt it wherever trunk is now, if its target was a green, deployed trunk commit. A tag whose
  # release failed, or that ops already pins, belongs to an earlier rollout with the same summary.
  let own = ($latest != null and $latest.type == "tag" and $latest.tagger == $AGENT and $latest.tagger_email == (author).email
    and $latest.message == $state.summary)
  let failed = $own and (release-outcome $latest.tag $latest.target) == "failed"
  let finished = $own and (tag-number $latest.tag) <= (tag-number $ops_pins)
  if $failed { print $"not adopting ($latest.tag): its release run failed" }
  if $finished { print $"not adopting ($latest.tag): ops already pins ($ops_pins)" }
  if $own and not $failed and not $finished {
    for workflow in [ci.yml deploy.yml] {
      if (workflow-run $CODE $workflow $latest.target) == null { error make {msg: $"($latest.tag) targets ($latest.target), where ($workflow) did not pass; not adopting it"} }
    }
    print $"adopting ($latest.tag) at ($latest.target), which this rollout already pushed"
    return ($state | merge {source: $latest.target, tag: $latest.tag, tag_object: $latest.object})
  }
  require-deployed-trunk $trunk
  if $latest != null and $latest.target == $trunk {
    error make {msg: $"trunk ($trunk) is already released as ($latest.tag); merge the runner change first"}
  }
  let tag = $"v(($latest | get -o number | default (-1)) + 1)"
  let tagger = author | insert date (date now | date to-timezone UTC | format date "%Y-%m-%dT%H:%M:%SZ")
  let annotation = send POST $"repos/($CODE)/git/tags" {tag: $tag, message: $"($state.summary)\n", object: $trunk, type: commit, tagger: $tagger}
  if $annotation.object.sha != $trunk { error make {msg: $"GitHub annotated ($annotation.object.sha), not ($trunk)"} }
  send POST $"repos/($CODE)/git/refs" {ref: $"refs/tags/($tag)", sha: $annotation.sha} | ignore
  print $"pushed annotated ($tag) at ($trunk); CI validates and publishes it"
  $state | merge {source: $trunk, tag: $tag, tag_object: $annotation.sha}
}

def wait-release-run [tag: string, source: string] {
  wait-for $"release run of ($tag)" 60min {||
    let runs = api $"repos/($CODE)/actions/workflows/release.yml/runs?branch=($tag)&event=push&per_page=10"
      | get workflow_runs | where {|run| $run.head_branch == $tag and $run.head_sha == $source }
    if ($runs | length) > 1 { error make {msg: $"($tag) has ($runs | length) release runs"} }
    if ($runs | is-empty) or $runs.0.status != "completed" { return null }
    if $runs.0.conclusion != "success" {
      error make {msg: $"release run ($runs.0.id) of ($tag) concluded ($runs.0.conclusion); numbers are never reused: fix trunk, `mise run rollout -- reset`, then release again"}
    }
    $runs.0
  }
}

def verify-release [state: record, root: string] {
  let out = $nu.temp-dir | path join $"isp-golem-xiv-verify-($state.tag)-(random uuid).json"
  let checked = external "node" ($root | path join tools verify-release.mjs) $state.tag $state.source --out $out
  if $checked.exit_code != 0 {
    rm --force $out
    error make {msg: $"verify-release refused ($state.tag): ($checked.stderr | str trim)"}
  }
  let text = open --raw $out | decode utf-8
  rm $out
  let record = $text | from json
  let mise = $record.embeddedMiseAssertion | parse --regex "^RUN mise --version \\| grep '\\^(?<v>\\d{4}\\.\\d{1,2}\\.\\d{1,3}) '$"
  let held = [
    ($record.release == $state.tag) ($record.source == $state.source) ($record.releaseRun == $state.release_run) ($record.tagObject == $state.tag_object)
    ($record.sha256 =~ '^[0-9a-f]{64}$') $record.githubDigestMatches $record.sidecarMatches $record.manifestMatches
    $record.knownStringsPresent ($record.embeddedMiseAssertionCount == 1) (($mise | length) == 1)
  ]
  if not ($held | all {|ok| $ok == true }) { error make {msg: $"verify-release record for ($state.tag) does not match this rollout"} }
  let day = $record.verifiedAt | into datetime | format date "%Y%m%d"
  {sha256: $record.sha256, mise: $mise.0.v, evidence_name: $"evidence/native-($state.tag)-integrity-($day).json", evidence: $text}
}

# Open or merged pull requests from a branch; a closed, unmerged one no longer claims it.
def live-pulls [repo: string, branch: string] {
  api $"repos/($repo)/pulls?head=($OWNER):($branch)&state=all" | where {|pr| $pr.state == "open" or $pr.merged_at? != null }
}

# Best effort after a merge: deletes the branch only while it still points at the merged head,
# and reports what happened instead of failing.
export def delete-branch [repo: string, branch: string, head: string] {
  try {
    let current = ref-sha-or-null $repo $"heads/($branch)"
    if $current == null { return "already deleted" }
    if $current != $head { return $"kept: it moved to ($current)" }
    let deleted = external "gh" api --method DELETE $"repos/($repo)/git/refs/heads/($branch)"
    if $deleted.exit_code == 0 { "deleted" } else { $"not deleted: ($deleted.stderr | str trim)" }
  } catch {|error| $"not deleted: ($error.msg)" }
}

# --- ops pin ------------------------------------------------------------------------------------

# The mirror here must equal live ops before ops changes, or someone changed ops outside a rollout.
def require-mirror [ops_sha: string, code_sha: string] {
  for pair in $MIRROR {
    let live = (api $"repos/($OPS)/contents/($pair.ops)?ref=($ops_sha)").sha
    let mirrored = (api $"repos/($CODE)/contents/($pair.code)?ref=($code_sha)").sha
    if $live != $mirrored { error make {msg: $"live ops ($pair.ops) at ($ops_sha) differs from ($pair.code) at ($code_sha); reconcile the mirror first"} }
  }
}

def expected-ops-workflow [state: record] {
  pin-runner (file $OPS $RUNNER_WORKFLOW $state.ops_base).text $state.tag $state.sha256 $state.mise
}

# The one parent of a squash merge; any other shape refuses.
def squash-parent [repo: string, commit: string] {
  let parents = (api $"repos/($repo)/git/commits/($commit)").parents | get sha
  if ($parents | length) != 1 { error make {msg: $"($commit) is not a squash merge: it has ($parents | length) parents"} }
  $parents.0
}

# Whether `commit` is `ancestor` or descends from it.
def contains [repo: string, ancestor: string, commit: string] {
  if $ancestor == $commit { return true }
  let comparison = api $"repos/($repo)/compare/($ancestor)...($commit)"
  $comparison.status == "ahead" and $comparison.behind_by == 0
}

# Stops with every failure listed under `title`, if there is any.
def refuse [title: string, failures: list] {
  if ($failures | is-not-empty) { error make {msg: ([$title] ++ ($failures | each {|f| $"  - ($f)" }) | str join "\n")} }
}

# Merges the `side` (ops or mirror) pull request of `state` at exactly its recorded head once the
# review gate passes, or adopts a merge done by hand. `ready` refuses an open pull request the tool
# must not merge now. A merge by hand is adopted only when the `content` rows ([what, actual,
# expected] at the merge commit) match and `verify` accepts the merge commit. Every refusal comes
# before the first write: a refused adoption leaves the state as it was.
def gate-merge [state: record, side: string, repo: string, ready: closure, content: closure, verify: closure] {
  let number = $state | get $"($side)_pr"
  let head = $state | get $"($side)_head"
  let pr = pull $repo $number
  if $pr.merged {
    let merge = $pr.merge_commit_sha
    refuse $"not adopting the merge of ($repo)#($number):" (adoption-failures $pr $head (if $merge == null { [] } else { do $content $merge }))
    do $verify $merge
    let note = merge-attribution ($state | get $"($side)_merge_request") $merge
    print $note
    return (save-state ($state | merge {($"($side)_review"): $note, ($"($side)_merge"): $merge}))
  }
  do $ready $pr
  if (ci-check $repo $head) == null { error make {msg: $"ci has not finished on ($head)"} }
  let gate = review-gate (pull-facts $repo $number) $head (operator)
  refuse $"($side) merge gate refused:" $gate.failures
  # Intent before the request, outcome after it: a lost answer stays distinguishable.
  let sent = save-state ($state | merge {($"($side)_merge_request"): sent})
  let merged = try { send PUT $"repos/($repo)/pulls/($number)/merge" {merge_method: squash, sha: $head} } catch {|error|
    # GitHub refused (4xx): nothing merged. Anything else may have merged: the request stays sent.
    if ($error.msg =~ '\(HTTP 4\d\d\)') { save-state ($sent | merge {($"($side)_merge_request"): failed}) | ignore }
    $error.raw
  }
  save-state ($sent | merge {($"($side)_merge_request"): done, ($"($side)_review"): $gate.review, ($"($side)_merge"): $merged.sha})
}

def verify-ops-commit [state: record, commit: string] {
  let changed = compare-files $OPS $state.ops_base $commit
  if $changed != {ahead: 1, files: [$RUNNER_WORKFLOW]} { error make {msg: $"ops ($commit) is not exactly one runner.yml commit on ($state.ops_base)"} }
  if (file $OPS $RUNNER_WORKFLOW $commit).text != (expected-ops-workflow $state) { error make {msg: $"ops runner.yml at ($commit) differs from the verified pin"} }
}

def verify-ops-pr [state: record] {
  let pr = pull $OPS $state.ops_pr
  if $pr.head.sha != $state.ops_head or $pr.head.ref != $state.ops_branch or $pr.base.ref != "trunk" {
    error make {msg: $"ops #($state.ops_pr) is ($pr.head.ref)@($pr.head.sha) into ($pr.base.ref), expected ($state.ops_branch)@($state.ops_head) into trunk"}
  }
  verify-ops-commit $state $state.ops_head
  $pr
}

def pin-ops-step [] {
  mut state = require pin-ops
  if $state.ops_base == null {
    let base = ref-sha $OPS heads/trunk
    require-mirror $base (ref-sha $CODE heads/trunk)
    let workflow = file $OPS $RUNNER_WORKFLOW $base
    let previous = runner-pins $workflow.text | insert blob $workflow.sha
    pin-runner $workflow.text $state.tag $state.sha256 $state.mise | ignore
    $state = save-state ($state | merge {ops_base: $base, ops_previous: $previous, ops_branch: $"pin/runner-($state.tag)"})
  }
  if $state.ops_head == null {
    let trunk = ref-sha $OPS heads/trunk
    if $trunk != $state.ops_base { error make {msg: $"ops trunk moved from ($state.ops_base) to ($trunk); `mise run rollout -- reset` after checking it"} }
    let branch = ref-sha-or-null $OPS $"heads/($state.ops_branch)"
    let head = if $branch == null or $branch == $state.ops_base {
      if $branch == null {
        send POST $"repos/($OPS)/git/refs" {ref: $"refs/heads/($state.ops_branch)", sha: $state.ops_base} | ignore
      }
      let identity = author
      let expected = expected-ops-workflow $state
      let commit = send PUT $"repos/($OPS)/contents/($RUNNER_WORKFLOW)" {
        message: $"Pin verified runner ($state.tag): ($state.summary)"
        content: ($expected | encode base64)
        sha: $state.ops_previous.blob
        branch: $state.ops_branch
        author: $identity
        committer: $identity
      }
      $commit.commit.sha
    } else {
      # An interrupted run committed but did not record it; adopt only the exact pin commit.
      verify-ops-commit $state $branch
      $branch
    }
    # Recorded so that a merge done by hand is adopted only with exactly these bytes.
    $state = save-state ($state | merge {ops_head: $head, ops_pin_blob: (file $OPS $RUNNER_WORKFLOW $head).sha})
  }
  if $state.ops_pr == null {
    let existing = live-pulls $OPS $state.ops_branch
    let pr = if ($existing | is-empty) {
      send POST $"repos/($OPS)/pulls" {
        title: $"Pin verified runner ($state.tag)"
        head: $state.ops_branch
        base: trunk
        body: ([
          "Update only the ordinary runner URL and digest."
          $"Verified release run ($state.release_run) against source ($state.source): GitHub asset digest, sidecar and manifest match."
          $"SHA-256: ($state.sha256)."
          "After merge, `mise run rollout -- probe` verifies the exact ops commit with the no-seat identity probe before rotating the production credential workflow pin."
        ] | str join "\n")
      }
    } else if ($existing | length) == 1 and $existing.0.state == "open" and $existing.0.head.sha == $state.ops_head {
      $existing.0
    } else {
      error make {msg: $"($state.ops_branch) already has pull requests that are not this pin; inspect them"}
    }
    $state = save-state ($state | merge {ops_pr: $pr.number})
  }
  let pr = verify-ops-pr $state
  wait-ci $OPS $state.ops_head
  $state = save-state ($state | merge {ops_ci: true})
  review-stop $"ops pin of ($state.tag)" $pr.html_url $state.ops_head merge-ops
}

# Merges the ops pin through the gate, or adopts a merge by hand carrying exactly the pinned bytes.
def merge-ops [state: record] {
  gate-merge $state ops $OPS {|_|
    verify-ops-pr $state | ignore
    let trunk = ref-sha $OPS heads/trunk
    if $trunk != $state.ops_base { error make {msg: $"ops trunk moved from ($state.ops_base) to ($trunk); the pin no longer applies to it"} }
  } {|merge|
    [[runner.yml (api $"repos/($OPS)/contents/($RUNNER_WORKFLOW)?ref=($merge)").sha $state.ops_pin_blob]]
  } {|merge|
    # One parent, and exactly one commit ahead of the pin's base: so that parent is the base.
    squash-parent $OPS $merge | ignore
    verify-ops-commit $state $merge
    let trunk = ref-sha $OPS heads/trunk
    if $trunk != $merge { error make {msg: $"not adopting: ops trunk is ($trunk), not the merge ($merge)"} }
  }
}

def merge-ops-step [] {
  mut state = require merge-ops
  if $state.ops_merge == null { $state = merge-ops $state }
  let trunk = ref-sha $OPS heads/trunk
  if $trunk != $state.ops_merge { error make {msg: $"ops trunk is ($trunk), not the pin merge ($state.ops_merge); the probe would test another commit"} }
  verify-ops-commit $state $state.ops_merge
  if $state.ops_branch_cleanup == null {
    let cleanup = delete-branch $OPS $state.ops_branch $state.ops_head
    print $"ops branch ($state.ops_branch): ($cleanup)"
    $state = save-state ($state | merge {ops_branch_cleanup: $cleanup})
  }
  wait-ci $OPS $state.ops_merge
  $state = save-state ($state | merge {ops_merged_ci: true})
  print $"ops pin merged at ($state.ops_merge) after ($state.ops_review)"
  resume-hint probe
}

# --- probe and production pin -------------------------------------------------------------------

def probe-step [fresh: bool] {
  let state = require probe
  if $state.production_pinned { print $"production already pins ($state.ops_merge)"; resume-hint mirror; return }
  probe-ops $state $fresh | ignore
  resume-hint mirror
}

# Dispatches the no-seat identity probe on the merged ops commit and, once it passed, moves
# production CREDENTIAL_WORKFLOW_SHA from the pre-merge ops trunk to that commit.
def probe-ops [start: record, fresh: bool] {
  mut state = $start
  let trunk = ref-sha $OPS heads/trunk
  if $trunk != $state.ops_merge { error make {msg: $"ops trunk is ($trunk), not the pin merge ($state.ops_merge)"} }
  let pinned = credential-pin
  if $pinned not-in [$state.ops_base $state.ops_merge] {
    error make {msg: $"production CREDENTIAL_WORKFLOW_SHA is ($pinned | default unset), expected the pre-rollout ops trunk ($state.ops_base)"}
  }
  if $state.probe_run == null and $state.probe_delivery != null and not $fresh {
    # An interrupted step may have dispatched without recording the run; its title is unique.
    let saved = $state.probe_delivery
    let found = api $"repos/($OPS)/actions/workflows/credential-runner.yml/runs?event=workflow_dispatch&head_sha=($state.ops_merge)&per_page=50"
      | get workflow_runs | where display_title == $"credential ($saved)" | get -o 0.id
    if $found != null {
      print $"adopting probe run ($found) dispatched earlier with delivery ($saved)"
      $state = save-state ($state | merge {probe_run: $found})
    }
  }
  if $state.probe_run == null or $fresh {
    let delivery = random uuid
    $state = save-state ($state | merge {probe_delivery: $delivery, probe_run: null})
    let dispatched = send POST $"repos/($OPS)/actions/workflows/credential-runner.yml/dispatches" {
      ref: trunk
      inputs: ($PROBE_INPUTS | merge {request: ({delivery_id: $delivery} | to json --raw), probe: "true"})
      return_run_details: true
    }
    let ops_merge = $state.ops_merge
    let run = if ($dispatched | get -o workflow_run_id) != null { $dispatched.workflow_run_id } else {
      # The probe holds no credential, so finding it by its unique title is safe.
      wait-for $"probe run titled credential ($delivery)" 5min {||
        api $"repos/($OPS)/actions/workflows/credential-runner.yml/runs?event=workflow_dispatch&head_sha=($ops_merge)&per_page=50"
          | get workflow_runs | where display_title == $"credential ($delivery)" | get -o 0.id
      }
    }
    $state = save-state ($state | merge {probe_run: $run})
    print $"dispatched no-seat identity probe ($run) with delivery ($delivery)"
  }
  let run_id = $state.probe_run
  let run = wait-for $"identity probe ($run_id)" 15min {||
    let run = api $"repos/($OPS)/actions/runs/($run_id)"
    if $run.status == "completed" { $run } else { null }
  }
  let failures = probe-verdict $run (jobs $OPS $run.id) $state.ops_merge $state.probe_delivery
  if ($failures | is-not-empty) {
    let step = if $state.kind == "ops-change" { "ops-change" } else { "probe" }
    error make {msg: (["identity probe refused; production pin unchanged:"] ++ ($failures | each {|f| $"  - ($f)" }) ++ [$"after investigating, dispatch another with: mise run rollout -- ($step) --fresh"] | str join "\n")}
  }
  # GitHub has no compare-and-set for variables: recheck right before writing, verify after.
  let current = credential-pin
  if $current == $state.ops_base {
    send PATCH $"repos/($CODE)/environments/production/variables/CREDENTIAL_WORKFLOW_SHA" {name: CREDENTIAL_WORKFLOW_SHA, value: $state.ops_merge} | ignore
  } else if $current != $state.ops_merge {
    error make {msg: $"production CREDENTIAL_WORKFLOW_SHA changed to ($current | default unset) during the rollout; not overwriting it"}
  }
  if (credential-pin) != $state.ops_merge { error make {msg: "production CREDENTIAL_WORKFLOW_SHA did not take the new value"} }
  $state = save-state ($state | merge {production_pinned: true})
  print $"probe ($run.id) passed on ($state.ops_merge); production CREDENTIAL_WORKFLOW_SHA now pins it, the next Worker deploy activates it"
  $state
}

# --- mirror -------------------------------------------------------------------------------------

def require-ops-pinned [state: record] {
  let trunk = ref-sha $OPS heads/trunk
  if $trunk != $state.ops_merge { error make {msg: $"ops trunk moved to ($trunk) after the pin merge ($state.ops_merge)"} }
  let pinned = credential-pin
  if $pinned != $state.ops_merge { error make {msg: $"production CREDENTIAL_WORKFLOW_SHA is ($pinned | default unset), not ($state.ops_merge)"} }
}

# The mirror equals live ops byte for byte: Git blob IDs are content hashes.
def require-mirrored [state: record, commit: string] {
  for pair in $MIRROR {
    let live = (api $"repos/($OPS)/contents/($pair.ops)?ref=($state.ops_merge)").sha
    let mirrored = (api $"repos/($CODE)/contents/($pair.code)?ref=($commit)").sha
    if $live != $mirrored { error make {msg: $"($pair.code) at ($commit) is not byte-identical to live ops ($pair.ops) at ($state.ops_merge)"} }
  }
}

# The mirror pairs whose live ops file an ops change touches.
def changed-mirror [state: record] { $MIRROR | where {|pair| $pair.ops in $state.ops_files } }

# The command that merges and checks the mirror of this state.
def resume-step [state: record] { if $state.kind == "ops-change" { "ops-change" } else { "merge-mirror" } }

# What the mirror commit changes: a rollout's runner pin and integrity record, or the mirrored
# files an ops change touched.
def mirror-files [state: record] {
  if $state.kind == "ops-change" { changed-mirror $state | get code | sort } else { [ops/runner.yml $state.evidence_name] | sort }
}

def verify-mirror-commit [state: record, base: string, commit: string] {
  let changed = compare-files $CODE $base $commit
  if $changed != {ahead: 1, files: (mirror-files $state)} { error make {msg: $"($commit) is not exactly the mirror commit on ($base)"} }
  require-mirrored $state $commit
  if $state.kind == "runner" {
    if (file $CODE $state.evidence_name $commit).text != $state.evidence { error make {msg: $"($state.evidence_name) at ($commit) is not the verified record"} }
  }
}

def verify-mirror-pr [state: record] {
  let pr = pull $CODE $state.mirror_pr
  if $pr.head.sha != $state.mirror_head or $pr.head.ref != $state.mirror_branch or $pr.base.ref != "trunk" {
    error make {msg: $"#($state.mirror_pr) is ($pr.head.ref)@($pr.head.sha) into ($pr.base.ref), expected ($state.mirror_branch)@($state.mirror_head) into trunk"}
  }
  verify-mirror-commit $state $state.mirror_base $state.mirror_head
  $pr
}

def mirror-commit [state: record, base: string] {
  let live = file $OPS $RUNNER_WORKFLOW $state.ops_merge
  for pair in ($MIRROR | skip 1) {
    if (api $"repos/($OPS)/contents/($pair.ops)?ref=($state.ops_merge)").sha != (api $"repos/($CODE)/contents/($pair.code)?ref=($base)").sha {
      error make {msg: $"live ops ($pair.ops) differs from ($pair.code) on trunk; only runner.yml may change in a rollout"}
    }
  }
  if (api $"repos/($CODE)/contents/ops/runner.yml?ref=($base)").sha != $state.ops_previous.blob {
    error make {msg: "ops/runner.yml on trunk is not the pre-rollout live workflow"}
  }
  if (api-or-null $"repos/($CODE)/contents/($state.evidence_name)?ref=($base)") != null { error make {msg: $"($state.evidence_name) already exists on trunk"} }
  let blob = {|base64| (send POST $"repos/($CODE)/git/blobs" {content: $base64, encoding: base64}).sha }
  let runner = do $blob $live.base64
  if $runner != $live.sha { error make {msg: "GitHub stored different bytes for ops/runner.yml"} }
  let tree = send POST $"repos/($CODE)/git/trees" {
    base_tree: (api $"repos/($CODE)/git/commits/($base)").tree.sha
    tree: [
      {path: ops/runner.yml, mode: "100644", type: blob, sha: $runner}
      {path: $state.evidence_name, mode: "100644", type: blob, sha: (do $blob ($state.evidence | encode base64))}
    ]
  }
  let commit = send POST $"repos/($CODE)/git/commits" {
    message: $"Record ($state.tag) integrity and mirror the verified ordinary runner pin"
    tree: $tree.sha
    parents: [$base]
    author: (author)
  }
  $commit.sha
}

def mirror-step [] {
  let state = require mirror
  require-ops-pinned $state
  open-mirror $state $"ops/runner-($state.tag)" $"Mirror the ($state.tag) runner pin and record release integrity" [
    $"Mirror ops #($state.ops_pr) at ($state.ops_merge)."
    $"Release verification: run ($state.release_run) on ($state.source); SHA-256 ($state.sha256)."
    $"No-seat identity probe ($state.probe_run) succeeded on the exact ops merge commit with the credential job skipped."
    "Production CREDENTIAL_WORKFLOW_SHA now points to that commit; trunk deployment activates it."
    $"Ops pin merged after ($state.ops_review)."
    ""
    "Created by `mise run rollout -- mirror`."
  ] $"mirror of ($state.tag)" merge-mirror {|base| mirror-commit $state $base }
}

# Makes the mirror `commit` on current trunk once, opens its pull request from `branch`, waits for
# `ci` and stops for review; rerunning resumes without a second commit or pull request.
def open-mirror [start: record, branch: string, title: string, body: list, what: string, resume: string, commit: closure] {
  mut state = $start
  if $state.mirror_head == null {
    if (ref-sha-or-null $CODE $"heads/($branch)") != null or (live-pulls $CODE $branch | is-not-empty) {
      error make {msg: $"($branch) or an open pull request from it exists; close the pull request and delete the branch first"}
    }
    let base = ref-sha $CODE heads/trunk
    $state = save-state ($state | merge {mirror_base: $base, mirror_head: (do $commit $base), mirror_branch: $branch})
  }
  let branch = ref-sha-or-null $CODE $"heads/($state.mirror_branch)"
  if $branch == null and $state.mirror_pr == null {
    send POST $"repos/($CODE)/git/refs" {ref: $"refs/heads/($state.mirror_branch)", sha: $state.mirror_head} | ignore
  } else if $branch != $state.mirror_head and $state.mirror_pr == null {
    error make {msg: $"($state.mirror_branch) exists at ($branch | default deleted), not ($state.mirror_head); inspect it"}
  }
  if $state.mirror_pr == null {
    let existing = live-pulls $CODE $state.mirror_branch
    let pr = if ($existing | is-empty) {
      send POST $"repos/($CODE)/pulls" {title: $title, head: $state.mirror_branch, base: trunk, body: ($body | str join "\n")}
    } else if ($existing | length) == 1 and $existing.0.state == "open" and $existing.0.head.sha == $state.mirror_head {
      $existing.0
    } else {
      error make {msg: $"($state.mirror_branch) already has pull requests that are not this mirror; inspect them"}
    }
    $state = save-state ($state | merge {mirror_pr: $pr.number})
  }
  let pr = verify-mirror-pr $state
  wait-ci $CODE $state.mirror_head
  $state = save-state ($state | merge {mirror_ci: true})
  review-stop $what $pr.html_url $state.mirror_head $resume
}

# Merges the mirror, then checks the deploy that carries it. When trunk moved past the merge,
# `deployed` names the current trunk, which must contain the merge; its deploy is checked instead.
def merge-mirror-step [deployed?: string] {
  let state = require merge-mirror
  if $state.done { print-summary $state; return }
  print-summary (finish-mirror (merge-mirror $state) $deployed)
}

# Merges the mirror through the gate, or adopts a merge by hand whose mirrored files are
# byte-identical to live ops and that trunk contains.
def merge-mirror [state: record] {
  if $state.mirror_merge != null { return $state }
  require-ops-pinned $state
  gate-merge $state mirror $CODE {|_| verify-mirror-pr $state | ignore } {|_| [] } {|merge|
    verify-mirror-commit $state (squash-parent $CODE $merge) $merge
    let trunk = ref-sha $CODE heads/trunk
    if not (contains $CODE $merge $trunk) { error make {msg: $"not adopting: trunk ($trunk) does not contain the merge ($merge)"} }
  }
}

# Checks the deploy of the mirror merge, or of `deployed`, the current trunk containing it, then
# finishes the rollout.
def finish-mirror [state: record, deployed?: string] {
  let merge = $state.mirror_merge
  verify-mirror-commit $state (squash-parent $CODE $merge) $merge
  let current = ref-sha $CODE heads/trunk
  let target = $deployed | default $merge
  if $current != $target {
    if $deployed == null {
      error make {msg: $"trunk moved past the mirror merge ($merge) to ($current); after checking what moved it: mise run rollout -- (resume-step $state) --trunk ($current)"}
    }
    error make {msg: $"($deployed) is not the current trunk ($current)"}
  }
  if $target != $merge {
    commits-ahead $CODE $merge $target | ignore
    print $"checking the deploy of trunk ($target), which contains the mirror merge ($merge)"
  }
  wait-workflow $CODE ci.yml $target 60min | ignore
  finish (check-deploy $state (wait-workflow $CODE deploy.yml $target 60min) $target)
}

# Checks that `deploy` deployed exactly trunk `target` with production CREDENTIAL_WORKFLOW_SHA
# pinning the merged ops commit, and that /health reports `target`.
def check-deploy [start: record, deploy: record, target: string] {
  let state = save-state ($start | merge {deploy_run: $deploy.id, deploy_attempt: $deploy.run_attempt, deploy_trunk: $target})
  let deploy_jobs = jobs $CODE $deploy.id
  if ($deploy_jobs | where conclusion == "success" | get name | sort) != [deploy validate] { error make {msg: $"deploy run ($deploy.id) did not pass validate and deploy"} }
  refuse "deploy check refused:" (deploy-verdict (job-log $CODE ($deploy_jobs | where name == deploy | get 0.id)) $target $state.ops_merge)
  wait-for $"/health to report ($target)" 10min {|| if (health-version) == $target { true } else { null } } | ignore
  $state
}

# Waits for the agent-image run the ops merge started, if it started one, and marks the rollout done.
def finish [state: record] {
  let image = if $state.kind == "runner" or ($state.ops_files | any {|path| $path in $IMAGE_PATHS }) {
    let image_run = wait-workflow $OPS agent-image.yml $state.ops_merge 60min
    let warm = jobs $OPS $image_run.id
    if ($warm | length) != 1 { error make {msg: $"agent-image run ($image_run.id) has ($warm | length) jobs"} }
    image-verdict $warm.0 (job-log $OPS $warm.0.id)
  } else {
    "not rebuilt: the change touched neither runner.yml nor agent-image.yml"
  }
  save-state ($state | merge {image: $image, done: true})
}

# --- ops change ---------------------------------------------------------------------------------

# Records a reviewed ops pull request for `ops-change`: open into trunk, its head containing ops
# trunk, no runner pin changed, production pinning ops trunk and the mirror equal to live ops.
# Every later step refuses drift from these exact commits.
def start-ops-change [number: int] {
  let pr = pull $OPS $number
  if $pr.state != "open" or $pr.base.ref != "trunk" {
    error make {msg: $"ops #($number) is ($pr.state) into ($pr.base.ref); ops-change takes an open pull request into trunk"}
  }
  let base = ref-sha $OPS heads/trunk
  let head = $pr.head.sha
  let pinned = credential-pin
  if $pinned != $base {
    error make {msg: $"production CREDENTIAL_WORKFLOW_SHA is ($pinned | default unset), not ops trunk ($base); the probe could not rotate it"}
  }
  require-mirror $base (ref-sha $CODE heads/trunk)
  # Then the squash merge has exactly the head's tree, which a merge by hand must match.
  if not (contains $OPS $base $head) {
    error make {msg: $"ops #($number) at ($head) does not contain ops trunk ($base); bring the branch up to date with trunk first"}
  }
  let before = tree-entries $OPS $base
  let after = tree-entries $OPS $head
  let changes = changed-paths $before $after
  let files = $changes | get path
  if ($files | is-empty) { error make {msg: $"ops #($number) changes no file"} }
  refuse $"ops #($number) changes files the rollout reads after the merge; such a structural change needs a hand-made mirror change outside ops-change:" (structure-failures $before $after)
  refuse $"ops #($number) is not an ops change:" ($changes | each {|change| pin-changes $change.path (blob-text $OPS $change.before) (blob-text $OPS $change.after) } | flatten)
  print $"ops change #($number) at ($head) on ops trunk ($base): ($files | str join ', ')"
  save-state ($EMPTY | merge {kind: ops-change, ops_pr: $number, ops_base: $base, ops_head: $head, ops_files: $files})
}

# Merges the ops change through the gate, or adopts a merge by hand: a squash of exactly the
# recorded head onto the recorded ops trunk, with the head's tree, that is still ops trunk.
def merge-ops-change [state: record] {
  gate-merge $state ops $OPS {|pr|
    if $pr.head.sha != $state.ops_head or $pr.base.ref != "trunk" {
      error make {msg: $"ops #($state.ops_pr) is at ($pr.head.sha) into ($pr.base.ref), recorded ($state.ops_head) into trunk"}
    }
    let trunk = ref-sha $OPS heads/trunk
    if $trunk != $state.ops_base { error make {msg: $"ops trunk moved from ($state.ops_base) to ($trunk) since the change was recorded"} }
    let pinned = credential-pin
    if $pinned != $state.ops_base { error make {msg: $"production CREDENTIAL_WORKFLOW_SHA is ($pinned | default unset), not ops trunk ($state.ops_base)"} }
  } {|merge| [[tree (tree-of $OPS $merge) (tree-of $OPS $state.ops_head)]] } {|merge|
    let parent = squash-parent $OPS $merge
    if $parent != $state.ops_base { error make {msg: $"not adopting: the merge ($merge) sits on ($parent), not ops trunk ($state.ops_base)"} }
    let trunk = ref-sha $OPS heads/trunk
    if $trunk != $merge { error make {msg: $"not adopting: ops trunk is ($trunk), not the merge ($merge)"} }
    # With the tree check, the merge is exactly the head on exactly the base whose structure the
    # start checked, so a deleted or renamed required file cannot be adopted either.
  }
}

# One commit on `base` copying the mirrored files the ops change touched, byte for byte.
def change-mirror-commit [state: record, base: string] {
  # The mirror matched live ops when the change started; anything else changed it since.
  require-mirror $state.ops_base $base
  let entries = changed-mirror $state | each {|pair|
    let live = file $OPS $pair.ops $state.ops_merge
    let stored = (send POST $"repos/($CODE)/git/blobs" {content: $live.base64, encoding: base64}).sha
    if $stored != $live.sha { error make {msg: $"GitHub stored different bytes for ($pair.code)"} }
    {path: $pair.code, mode: "100644", type: blob, sha: $stored}
  }
  let tree = send POST $"repos/($CODE)/git/trees" {base_tree: (tree-of $CODE $base), tree: $entries}
  (send POST $"repos/($CODE)/git/commits" {message: $"Mirror ops #($state.ops_pr)", tree: $tree.sha, parents: [$base], author: (author)}).sha
}

# Nothing mirrored changed, so no trunk push deploys the new production pin. Rerun the deploy run
# of the current trunk instead: a rerun keeps its push event and commit, and its deploy job reads
# the production variables anew (deploy runs 47459314936 and 47825693682 picked up a changed
# CREDENTIAL_WORKFLOW_SHA on attempt 2). It skips a revision that is no longer trunk.
# `deployed` names a later trunk whose own push deploy is checked instead.
def redeploy [start: record, deployed?: string] {
  mut state = $start
  let trunk = ref-sha $CODE heads/trunk
  if $deployed != null {
    if $deployed != $trunk { error make {msg: $"($deployed) is not the current trunk ($trunk)"} }
    wait-workflow $CODE ci.yml $trunk 60min | ignore
    return (check-deploy $state (wait-workflow $CODE deploy.yml $trunk 60min) $trunk)
  }
  if $state.deploy_run == null {
    require-deployed-trunk $trunk
    let run = workflow-run $CODE deploy.yml $trunk
    if ((date now) - ($run.created_at | into datetime)) > 29day {
      error make {msg: $"deploy run ($run.id) of trunk ($trunk) is from ($run.created_at); GitHub reruns a run only within 30 days. Merge a trunk change, then: mise run rollout -- ops-change --trunk <new trunk>"}
    }
    # Recorded before the rerun: only an attempt from this one on is the rerun.
    $state = save-state ($state | merge {deploy_trunk: $trunk, deploy_run: $run.id, deploy_attempt: ($run.run_attempt + 1)})
  }
  if $trunk != $state.deploy_trunk {
    error make {msg: $"trunk moved from ($state.deploy_trunk) to ($trunk); after checking what moved it: mise run rollout -- ops-change --trunk ($trunk)"}
  }
  let run_id = $state.deploy_run
  let attempt = $state.deploy_attempt
  # A rerun request whose answer was lost may be sent again; that only deploys the same trunk again.
  if (api $"repos/($CODE)/actions/runs/($run_id)").run_attempt < $attempt {
    gh api --method POST $"repos/($CODE)/actions/runs/($run_id)/rerun" | ignore
    print $"reran deploy run ($run_id) of trunk ($trunk) as attempt ($attempt), so the Worker reads the new production pin"
  }
  # Validation runs again before the deploy job.
  let deploy = wait-for $"attempt ($attempt) of deploy run ($run_id)" 90min {||
    let run = api $"repos/($CODE)/actions/runs/($run_id)"
    if $run.run_attempt < $attempt or $run.status != "completed" { return null }
    if $run.conclusion != "success" { error make {msg: $"deploy run ($run_id) attempt ($run.run_attempt) concluded ($run.conclusion)"} }
    $run
  }
  check-deploy $state $deploy $trunk
}

def ops-change-step [fresh: bool, number?: int, deployed?: string] {
  mut state = load-state
  if $state != null and $state.kind == "ops-change" and $state.done and ($number == null or $number == $state.ops_pr) {
    print-summary $state
    return
  }
  if $state != null and $state.done {
    archive-state $state done
    $state = null
  }
  if $state != null and $state.kind != "ops-change" {
    error make {msg: $"the rollout of ($state.tag | default 'an untagged release') is in progress; finish it, or check it and `mise run rollout -- reset`"}
  }
  if $state == null {
    if $number == null { error make {msg: "start with the reviewed ops pull request: mise run rollout -- ops-change --pr <n>"} }
    $state = start-ops-change $number
  } else if $number != null and $number != $state.ops_pr {
    error make {msg: $"the ops change of #($state.ops_pr) is in progress; finish it, or check it and `mise run rollout -- reset`"}
  }
  if $state.ops_merge == null { $state = merge-ops-change $state }
  if not $state.ops_merged_ci {
    let trunk = ref-sha $OPS heads/trunk
    if $trunk != $state.ops_merge { error make {msg: $"ops trunk is ($trunk), not the merge ($state.ops_merge); the probe would test another commit"} }
    wait-ci $OPS $state.ops_merge
    $state = save-state ($state | merge {ops_merged_ci: true})
    print $"ops #($state.ops_pr) merged at ($state.ops_merge) after ($state.ops_review)"
  }
  if not $state.production_pinned { $state = probe-ops $state $fresh }
  require-ops-pinned $state
  if (changed-mirror $state | is-empty) {
    $state = finish (redeploy $state $deployed)
  } else if not $state.mirror_ci {
    let current = $state
    open-mirror $state $"ops/change-($state.ops_pr)" $"Mirror ops #($state.ops_pr)" [
      $"Mirror ops #($state.ops_pr) at ($state.ops_merge): (mirror-files $state | str join ', ')."
      $"No-seat identity probe ($state.probe_run) succeeded on the exact ops merge commit with the credential job skipped."
      "Production CREDENTIAL_WORKFLOW_SHA now points to that commit; trunk deployment activates it."
      $"Ops change merged after ($state.ops_review)."
      ""
      "Created by `mise run rollout -- ops-change`."
    ] $"mirror of ops #($state.ops_pr)" ops-change {|base| change-mirror-commit $current $base }
    return
  } else {
    $state = finish-mirror (merge-mirror $state) $deployed
  }
  print-summary $state
}

# --- reporting ----------------------------------------------------------------------------------

def print-summary [state: record] {
  if $state.kind == "ops-change" {
    print $"ops change #($state.ops_pr) complete"
    print $"  ops paths: ($state.ops_files | str join ', ')"
  } else {
    print $"rollout of ($state.tag) complete"
    print $"  release ($state.tag) from ($state.source), run ($state.release_run), SHA-256 ($state.sha256)"
  }
  print $"  ops ($OPS)#($state.ops_pr) merged at ($state.ops_merge) after ($state.ops_review)"
  print $"  identity probe ($state.probe_run) passed; production CREDENTIAL_WORKFLOW_SHA = ($state.ops_merge)"
  if $state.mirror_merge != null {
    print $"  mirror #($state.mirror_pr) merged at ($state.mirror_merge) after ($state.mirror_review)"
  } else {
    print "  nothing mirrored changed; the trunk deploy ran again to read the new pin"
  }
  print $"  deploy ($state.deploy_run) attempt ($state.deploy_attempt) of trunk ($state.deploy_trunk) pins ($state.ops_merge); /health matches"
  print $"  agent image: ($state.image)"
  print "The next golem run should log `golem image: loaded from cache`."
}

def "main status" [] {
  if (lock-path | path exists) { print $"a step holds (lock-path): (open --raw (lock-path) | decode utf-8)" }
  let state = load-state
  if $state == null { print $"no rollout in (state-path)"; resume-hint release; return }
  print ($state | reject evidence | transpose field value | where value != null and value != false)
  if $state.done { print "done; `release` starts the next rollout" } else { resume-hint (next-step $state) }
}

def release-step [summary?: string] {
  let root = $env.FILE_PWD | path dirname
  mut state = load-state
  if $state != null and $state.done {
    archive-state $state done
    $state = null
  }
  if $state != null and $state.kind == "ops-change" {
    error make {msg: $"the ops change of #($state.ops_pr) is in progress; finish it first: mise run rollout -- ops-change"}
  }
  if $state == null {
    if ($summary | default "" | str trim | is-empty) or ($summary | str contains "\n") {
      error make {msg: "start with a one-line summary: mise run rollout -- release '<summary>'"}
    }
    $state = save-state ($EMPTY | merge {summary: ($summary | str trim)})
  } else if ($summary | default "" | is-not-empty) and ($summary | str trim) != $state.summary {
    error make {msg: $"a rollout with summary '($state.summary)' is in progress; finish it or `mise run rollout -- reset`"}
  }
  if $state.tag == null { $state = save-state (tag-release $state) }
  if $state.release_run == null { $state = save-state ($state | merge {release_run: (wait-release-run $state.tag $state.source).id}) }
  if $state.evidence == null { $state = save-state ($state | merge (verify-release $state $root)) }
  print $"($state.tag) released from ($state.source) and verified: SHA-256 ($state.sha256), image Mise ($state.mise)"
  resume-hint pin-ops
}

def reset-step [step?: string] {
  let state = load-state
  if $state == null { print "no rollout state"; return }
  if $step == null {
    archive-state $state (if $state.done { "done" } else { "abandoned" })
    if not $state.done { print "GitHub is unchanged: close or keep any open pin or mirror pull request by hand." }
    return
  }
  if $step != "mirror" { error make {msg: "only `--step mirror` resets a single step"} }
  if $state.mirror_merge != null { error make {msg: $"the mirror is already merged at ($state.mirror_merge)"} }
  archive-state $state mirror-reset --keep
  save-state ($state | merge {mirror_base: null, mirror_head: null, mirror_branch: null, mirror_pr: null, mirror_ci: false, mirror_review: null, mirror_merge_request: null}) | ignore
  let next = if $state.kind == "ops-change" { "ops-change" } else { "mirror" }
  print $"mirror step reset; GitHub is unchanged. Close its pull request and delete its branch, then: mise run rollout -- ($next)"
}

# --- lock and commands --------------------------------------------------------------------------

def lock-path [] { $"(state-path).lock" }

# Why a step cannot run. A holder on this host whose process is gone looks stale, but only an
# explicit unlock removes it: the pid may have been reused, or the holder may run elsewhere.
def lock-held [path: string] {
  let text = if ($path | path exists) { open --raw $path | decode utf-8 } else { "unreadable" }
  let holder = try { $text | from json } catch { {} }
  let stale = ($holder.host? == (sys host | get hostname) and ($holder.pid? | describe) == "int"
    and (ps | where pid == $holder.pid | is-empty))
  let hint = if $stale { $"; it looks stale: process ($holder.pid) no longer runs on this host" } else { "" }
  $"another rollout step holds ($path): ($text)($hint); wait for it, or if none runs any more: mise run rollout -- unlock"
}

# One step at a time per clone. Node creates the lock exclusively ('wx'), which Nu cannot.
def with-lock [command: string, body: closure] {
  let path = lock-path
  let holder = {pid: $nu.pid, host: (sys host | get hostname), command: $command, since: (date now | date to-timezone UTC | format date "%Y-%m-%dT%H:%M:%SZ")} | to json --raw
  let created = ^node -e "require('node:fs').writeFileSync(process.argv[1], process.argv[2], {flag: 'wx'})" $path $holder | complete
  if $created.exit_code != 0 { error make {msg: (lock-held $path)} }
  # Nu has no finally: release on both paths, then rethrow. An interrupted process leaves the lock.
  let failure = try { do $body; null } catch {|error| $error }
  rm --force $path
  # The raw error keeps its span and labels.
  if $failure != null { $failure.raw }
}

def "main release" [
  summary?: string # one-line release summary; required unless resuming
] { with-lock release {|| release-step $summary } }

def "main pin-ops" [] { with-lock pin-ops {|| pin-ops-step } }

def "main merge-ops" [] { with-lock merge-ops {|| merge-ops-step } }

def "main probe" [
  --fresh # dispatch a new probe after a failed one
] { with-lock probe {|| probe-step $fresh } }

def "main mirror" [] { with-lock mirror {|| mirror-step } }

def "main merge-mirror" [
  --trunk: string # current trunk containing the mirror merge, when trunk moved past it
] { with-lock merge-mirror {|| merge-mirror-step $trunk } }

# Carries a reviewed ops pull request that pins no runner: merge, probe, production pin, then the
# mirror or a rerun of the trunk deploy. Rerun it to resume; it stops for review of the mirror.
def "main ops-change" [
  --pr: int # the reviewed ops pull request; required to start
  --fresh # dispatch a new probe after a failed one
  --trunk: string # current trunk whose deploy to check, when trunk moved past the one recorded
] { with-lock ops-change {|| ops-change-step $fresh $pr $trunk } }

def "main reset" [
  --step: string # only `mirror`: forget an unmerged mirror commit and pull request, keep everything before it
] { with-lock reset {|| reset-step $step } }

# Removes a lock an interrupted step left behind, and nothing else.
def "main unlock" [] {
  let path = lock-path
  if not ($path | path exists) { print $"no lock at ($path)"; return }
  print $"removing ($path), held by (open --raw $path | decode utf-8)"
  rm --force $path
}

# Roll a runner change out: release, ops pin, probe, mirror. `status` shows where a rollout is.
def main [] {
  print "usage: mise run rollout -- <release '<summary>'|pin-ops|merge-ops|probe|mirror|merge-mirror [--trunk <sha>]|ops-change [--pr <n>] [--fresh] [--trunk <sha>]|status|reset [--step mirror]|unlock>"
  print "Steps run in that order, resume when rerun, and stop for review after pin-ops and mirror."
  print "ops-change carries a reviewed ops pull request that pins no runner, and stops for review of its mirror."
  print $"state: (state-path)"
  resume-hint (next-step (load-state))
}
