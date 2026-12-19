# Development

## Working rules

- **Two repositories.** Code, tests and releases live in this public repository; the runner workflow, seats and every golem run live in the private ops repository `isp-golem-xiv-ops`. Nothing from a target repository ever reaches this repository.
- **Pull requests only.** Changes reach `trunk` through pull requests with a green `ci` check on the exact head; the rules are in `.github/settings.nuon`, applied with `mise run gh-settings`. The ops repository has no branch protection, so the same gate is applied by hand there.
- **CI deploys.** The router is deployed and releases are published only by CI; nobody deploys from a workstation.
- **Released runners only.** Ops pins a released runner by URL and SHA-256, never an unreleased build; [OPERATIONS.md](OPERATIONS.md#release-and-verify) has the order of a runner change.
- **Test repositories for end-to-end work.** `accept.nu` creates and deletes test repositories named as `contract.nuon` defines under `test_repos`; a run that spends a seat on a real repository, such as a canary, needs Oliver's approval and pass criteria written before it starts.
- **Secrets stay secret.** They live in `~/.secrets/isp-golem-xiv/`, described in its `README.md`, and are copied into GitHub or Cloudflare secrets without being printed; deployment secrets sit in the `production` environment.

## Code

The style is [TigerStyle](https://github.com/tigerbeetle/tigerbeetle/blob/main/docs/TIGER_STYLE.md), applied to Rust.

- **Safety first, then performance, then developer experience.**
- **Assert everything internal.** Arguments, return values, invariants, and forbidden states are asserted; external input is validated and returns errors instead.
- **Bound everything.** Every loop, queue, retry, timeout, body, file, and batch has an explicit limit.
- **No recursion, no unbounded work.** Control flow is simple and visible.
- **Push control flow up, data transformation down.** Nondeterministic I/O sits at the edges, around deterministic logic.
- **Small interfaces with defined failure behavior.**
- **Precise names.** Nouns and verbs without abbreviations; qualifiers as suffixes, e.g. `timeout_ms_max`.
- **No dependency without a reason.** Standard library first; justify dependencies in the pull request.
- **Documentation comments only where they add something** the signature does not say; comments explain why, not what.
- **No `unsafe`.**

## Linting

- Rust edition 2024, toolchain pinned to an exact version in `rust-toolchain.toml` with `clippy`, `rustfmt`, and the `wasm32-unknown-unknown` target; rustup reads it, mise does not manage Rust.
  A toolchain bump is its own pull request, so new lints never break `trunk` unannounced.
- Silence lints only at the narrowest scope and explain why in a comment.

## Router on Cloudflare Workers

The router runs as WebAssembly, where some of the standard library fails at runtime and a panic loses the request.

- Logic lives in a crate that compiles and is tested on the host; the worker crate only translates between Workers and that logic.
- CI runs Clippy for `wasm32-unknown-unknown` and builds the worker on every pull request.
- Time comes from the Workers runtime at the edge and is passed in; `std::time::Instant` and `SystemTime` are never used in wasm code.
- External input never panics; it becomes an error answer.
- Webhook deliveries are deduplicated by `X-GitHub-Delivery`, because a redelivered event would otherwise start and charge a second run.
- Slow work never delays the webhook answer.

## Tests

Tests protect behavior, not construction history.

| Kind | Used for | Goal |
|---|---|---|
| unit | rules, decisions, parsing, limits | every branch that could regress unnoticed |
| snapshot | stable text a human reviews: replies, check run summaries, dashboard Markdown | every changed snapshot is reviewed and traced to code |
| property | parsers, the seat-name mapping, fallback selection, anything with an input space | invariants instead of hand-picked examples |
| mutation | the code being written, while it is written | stronger tests; never a gate |
| coverage | a diagnostic, not a target | a ratchet: line coverage per crate (the pinned stable toolchain rejects branch coverage), kept in `coverage.toml` as Linux CI measures it and updated by the pull request that changes it, may only drop with a reason in the pull request, e.g. removed code or I/O glue covered by `accept.nu` |
| acceptance | the deployed system | `accept.nu` against `contract.nuon` |

- Tools: the standard test harness, `insta` for snapshots, `proptest` for properties, `cargo-mutants` for mutation, `cargo-llvm-cov` for coverage.
- Test names state the situation and the expectation.
- Parsers of GitHub payloads are tested with real deliveries captured from the App, not hand-written ones.
- A failing test is diagnosed before it is changed; tests are never weakened to get green.
- Fast tests run on every change.

On Windows, `mise run test-worker` builds the Worker natively, then runs the unchanged workerd suites in the default WSL distribution.
That distribution needs `mise` on its executable search path, this repository trusted, and its mise tools installed.
WSL failures fail the task; there is no automatic native retry.
Set `GOLEM_WORKER_TESTS_NATIVE` for a native diagnostic run, where oversized uploads can reset instead of returning 413.
Linux CI runs the same suites natively and remains the merge gate.

Run mutation tests against changed behavior during development, not as a CI gate.
Limit the scope to relevant tests, record wall time, CPU time and peak disk use, then clean up build output.

## Mise

Mise is the single entry point for people, the agent, and CI.

- Every tool and version comes from `mise.toml`; nobody installs tools by hand.
- Every routine action is a task: `ci`, `test`, `test-worker`, `test-agent`, `coverage`, `fmt`, `worker`, `dist`, `deploy`, `accept`, `release`, `verify-release`, `rollout`, `gh-settings`, `doctor`.
- `mise run ci` locally and in CI is the same gate.
- Orchestration is one-way: mise calls the tools, the tools never call mise tasks.
  The Windows xtask uses WSL `mise exec` only to initialize the Linux environment for the unchanged Worker suites.

## Changelog and releases

- A release is one intent: normally `mise run rollout -- release "<message>"` creates the next annotated tag `v<n>`, counting up from `v0`, with that message, and continues into the [rollout](OPERATIONS.md#release-and-verify).
- `mise run release -- "<message>"` stays for manual use; it only pushes the tag.
- CI validates the tagged commit, builds `dist/`, and publishes a GitHub release.
- Release notes are generated from the tag message, merged pull requests, and commits not covered by them.
- There is no `CHANGELOG.md` in the repository; release notes live in GitHub releases, and the Pages site builds its changelog page from them.
- Released artifacts are immutable; the ops repository pins a version.
- Agent harness versions are pinned only in `runner/agent.mise.toml`; Renovate proposes their updates, and `tools/rollout-test.nu` checks the rollout against a mocked GitHub.

## GitHub Pages

The code repository publishes an [mdBook](https://rust-lang.github.io/mdBook/) site from `trunk`, built with mise:

- user documentation,
- the latest release and its notes,
- reports from CI that are worth reading without downloading anything, such as coverage and mutation results.

### Preview locally

Run `mise run book -- <new-output-directory>` from the repository root with GitHub CLI authentication for reading public Actions logs.
Mise supplies the pinned mdBook, Node and GitHub CLI.
Choose a new directory in system temp and open its `index.html`; if serving it, use the `/isp-golem-xiv/` prefix to match Pages, including its 404 page.
The build reads the latest published release and the latest successful `trunk` push CI attempt from the public code repository.
It fails if it cannot obtain the release notes or all three coverage measurements; it does not substitute local numbers or coverage thresholds for measured results.
Mutation testing does not currently produce a CI report.

### Publish after review

After the preview is approved and the changes land on `trunk`, select **GitHub Actions** as the Pages source and set the repository variable `PAGES_ENABLED` to `true`.
The `pages` workflow refreshes the site daily and can be dispatched on `trunk` for an immediate refresh.
Only its deploy job has Pages and OIDC write permissions.
It publishes only the rendered book, not raw logs, workspaces, or private ops data.

## CI and reports

- Each workflow gets only the permissions it needs.
- Every external action is pinned to a full commit SHA, with its tag in a comment.
- Every job has a measured `timeout-minutes`.
- Superseded pull request runs are cancelled; publication and deployment runs are not.
- Results are reported where people look: check runs for status, the failing step's log for the cause, and the Pages site for reports worth reading.
- Artifacts only when data must be downloaded, with a short retention.
- Untrusted pull request code never sees secrets; `pull_request_target` is not used.
- Deployment secrets live in the `production` environment, reachable only from `trunk` and release tags.
- Repository Actions settings, including required SHA pinning and read-only default tokens, are part of `.github/settings.nuon`.
- Nothing from a target repository ever appears in the code repository's CI; end-to-end scenarios run through `accept.nu` outside it.

## Acceptance contract

`contract.nuon` holds every promise the deployed system keeps, with an id, its slice and a guide that says what to do when it fails; it is the single source of truth for names, markers, limits and required App settings.
`accept.nu` checks those promises: static checks of GitHub, the App, both repositories and the router first, then live scenarios in fresh test repositories.
Every failure prints the promise, what was observed and the next step.

Promises come in three kinds:

- **prerequisite**: provided by Oliver, such as App settings and tokens; a failing one is reported as blocked.
- **check**: verified live by `accept.nu` against the deployed system.
- **evidence**: behavior `accept.nu` cannot drive, such as a second person, a browser sign-in or a schedule; it is proven by a test or a recorded run listed in `evidence/promises.txt` as `- <id>: <link or test path> <one line>`.

Rules for the judge:

- **Fix, never weaken.** Bugs in `accept.nu`, such as a wrong API path, parsing or flakiness, are fixed; promises are never relaxed.
- **The contract changes only with Oliver.** Promises are added, removed or reworded only with his approval.
- **One commit per change.** Each change to `accept.nu` or `contract.nuon` is its own commit `fix(accept): <what>` with the reason and the failing output.
- **Red before green.** A new check is seen failing against a system without the behavior before it is seen passing.

Usage: `mise run accept -- --slice <n>`; `--preflight` runs only the static checks and the evidence lookup and creates nothing; `--keep` keeps the test repositories.
A full `--slice 4` run spends about a dozen seat runs and deletes its test repositories afterwards; it sweeps leftovers older than a day at start.

## Queue recovery

The coordinator must not grant a second run while the first might still publish.
Communication is retried; execution is retried only as a fresh run after a runner-attested transient failure, because a delivery claim prevents duplicate dispatch but cannot make GitHub Actions transactional.
Keep cron discovery on its existing cadence and suppress the fallback alarm only after reading an empty authoritative journal.

## Internals

The router dispatches one `runner.yml` workflow run per golem run in the ops repository, with inputs `repo`, `golem` and `request` (JSON) and the run name `<repo> <golem>`.
The router sends request version 2; the runner still accepts version 1, which carries no trigger, branch, verify or owner.
Version 2 adds `trigger` (`mention`, `dashboard`, `event`, `schedule`), the owned `branch`, a nullable `verify`, a nullable `owner` and the coordinator's opaque `queue_generation`; comment and actor fields are null when no such context exists.
The runner validates the request against the golem definition at `head_sha` and recomputes the seat choice before any container starts.

One SQLite Durable Object `Coordinator` (`router/src/coordinator.js`) arbitrates seat and repository/golem resources together, so queued runs use no Actions runner.
The authoritative queue is a bounded JSON journal `queue.json` on the ops branch `golem-state`, written with compare-and-swap on its blob SHA; immutable request bodies live in annotated `golem-request/<id>` tags of a blob, and SQLite is a rebuildable projection.
The Durable Object answers `enqueue`, `bind`, `complete`, `stop` and `tick`; the native runner reaches `bind` and `complete` through `POST /internal/queue`, signed with `X-Golem-Signature-256` (HMAC-SHA256 over the exact body, keyed with the trimmed App PEM) and a timestamp within 60 seconds.
The coordinator records the Actions run ID returned by dispatch so it can reconcile startup failures even when the runner never calls back.
The runner binds before any agent access and sends `complete` only after agent and verifier containers are destroyed and publication is done; reconciliation then writes the run's `golem-admin/<id>` audit and retires the row with a `golem-terminal/<id>` receipt.

A granted bind answers `{state: "granted", retries_left, quota_resumable}`: the transient retries left (0 to 2) and whether a quota stop would still resume once.
The runner does not read them: it sends `retry` after every transient or quota failure that published nothing, so the coordinator alone decides, and a refused quota stop still pauses the seat.
Without `retry_at` in the `complete` answer the check has one writer, the coordinator: a stopped row's check is already `stopped`, which the runner reads back and then neither labels nor answers; otherwise maintenance closes the refused retry's check, and the runner only adds the `blocked` label and the reply with its fixed reason.
A quota `resume_at` comes from the agent's own stream, so the runner caps it at five hours from now and omits a past one, leaving the coordinator's hour.
A run out of time with a final transient, quota or sign-in failure, or while Codex reconnects, is judged `incomplete` and publishes its verified work without a retry or a seat pause; only when the agent left no candidate changes does it end in that failure, sending `retry` for a transient or quota one.
A `complete` may carry `retry: {class: "transient", after_s?}` or `retry: {class: "quota", resume_at?}`; `after_s` and `resume_at` (Unix seconds, not milliseconds) are positive integers, and any other shape, including 0, answers 400 without a journal write; the field itself attests that nothing was published, since `publication_complete` only says publication attempts ended.
Only the first completion of a `bound` row is honoured: a replay, a `stop_requested` row, an operator release or a row reconciliation already ended never retries, and the answer stays `{state: "terminal"}`, with `retry_at` when a retry is pending.
The two budgets are separate: at most two transient retries and one quota resumption per original request, so at most four runs.
The row becomes terminal at once and records `retry: {state, class, at, retry_attempt, quota_resumed}` set once, naming the successor's budgets.
A transient retry raises `retry_attempt` and is due 5 or 20 minutes later, or after `after_s` if longer, capped at a day.
A quota stop sets `paused[<seat>] = <ms>` in `queue.json`, from `resume_at`, or an hour later when it is absent or already past, capped at seven days, so a millisecond `resume_at` pauses a full week; the resumption sets `quota_resumed`, keeps `retry_attempt` and is due when the pause ends.
A second quota stop still pauses the seat, but is refused.
`dispatchable` skips paused seats; ticks and each new pause prune ended pauses, so seats bound their number.
While a seat is paused, `enqueue` admits new non-successor work as a terminal `blocked` row with `paused_refusal`, `paused_until` (`YYYY-MM-DDTHH:MMZ`) and `reason: "seat paused until <UTC minute>"`, completes its queued check and answers `{state: "refused", paused_until}`; the row deduplicates replays and retires normally.
`paused_until` and the reason round the pause end up to the minute, so the stated time is never early.
The edge answers a mention or run box with a `seat-paused` refusal; credential requests still queue.
Like other refusals that reply is at least once: a replayed admission after a lost event retirement posts it again, and a reply that keeps failing to post until the refusal row retires never appears, because a later replay finds only the receipt; the blocked check still records the refusal.
`refusal_closed` records the completed check, because `check_repaired` is persisted before the PATCH and maintenance retries until then.
A retry that cannot be granted, because its budget is used or the journal has no slot left, is recorded as `refused` with a reason, and maintenance closes the runner's `retrying` check as `blocked`.
A pending retry reserves a journal slot: admissions fail with 429 when rows plus pending retries reach 32, so a successor always fits.

The tick promotes at most one due retry before reconciliation, and each step persists before the next non-idempotent call.
The successor ID hashes `retry/<root>/<retry_attempt>`, plus `/quota` once resumed, into a UUID; each step raises one budget, so the ID is unique along a request's chain.
First the tick finds that ID as external ID among the commit's `golem/<name>` checks, listed with `filter=all`, or creates the check, and persists `retry.check_run_id`.
Then it admits the successor through `enqueue`, whose request tag recovery and receipt lookup deduplicate a replay, with the original request's fields except `delivery_id`, `check_run_id` and `queue_generation`, so the dispatched request has no new fields.
The successor row carries `retry_of` (the root delivery ID), `retry_attempt` and, once resumed, `quota_resumed: true`.
The same CAS write records the original's `retry.state = "enqueued"`, so no cancel can fall between admission and closing the retry; a failed write leaves neither in memory.
The original then audits as `retrying` and retires normally; a `retrying` check on a terminal row without an enqueued retry is closed as `blocked` instead of audited.
A failed promotion records `retry.failures` and waits that many minutes; the 48th failure, about 20 hours in, refuses the retry with `promotion failed`, and a permanently conflicting request tag refuses it at once.
Maintenance persists the count; a failure that also leaves no call budget or time to save is not counted, which needs GitHub to stall, since each step starts only with headroom.
When closing a retry, the lookup of an orphaned successor check is best effort: a listing that keeps failing is logged and the retry still closes.
`stop` and the operator cancel set `retry.state = "cancelled"`; maintenance closes the original check and any successor check as `stopped`, recorded or found once by external ID, and marks the retry `closed` before the row may retire.
A lost check response beyond the first 100 checks of that name on the commit can still leave one orphaned queued check.
Rolling the router back drops pending retries and pauses, as OPERATIONS.md describes; deploy the router before a runner sends `retry`.

Worker bindings are `APP_PRIVATE_KEY`, `APP_CLIENT_SECRET`, `WEBHOOK_SECRET`, `VERSION`, the Durable Object `COORDINATOR` and the private D1 database `SESSION_CACHE`.
Session capture uses a separate signed runner route, not a queue operation.
The coordinator only checks the persisted bind projection for that route; event chunks never enter the queue journal or an audit.
