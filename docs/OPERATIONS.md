# Operating golems

## Enable a repository

Install the organization GitHub App and add `.golems/*.md`.
No repository allowlist, activation flag, local runner, or repository workflow is required.

Pushes and App installation never open starter pull requests.
For optional starter files, sign in at `/admin`, find the repository, and choose **Create starter PR**.
Organization membership and repository write access are required; no subscription seat is needed.
Repeated requests link the existing PR, even when closed or created before the authoring link was added; they never amend, reopen, or duplicate it.
Review and merge a new starter PR to add runtime house rules, the `hello` golem, and a `.golems/AGENTS.md` link to the [authoring index](https://isp-insoft-gmbh.github.io/isp-golem-xiv/llms.txt).
The App creates and pins **Golems**, the repository dashboard.
Keep repository tool requirements in its own mise configuration; harnesses load repository context, skills, hooks and other project configuration natively.
Repository hooks and MCP servers run inside the agent sandbox and can access its provider sign-in, so review them before enabling a repository.

Add golems as `.golems/<name>.md`, following [SPEC.md](SPEC.md).
Pull requests changing `.golems/` receive the `golems/validate` check.
Invalid definitions appear under **Disabled** and do not run.

## Register a seat

Open [Seats](https://isp-golem-xiv.isp-insoft-gmbh.workers.dev/seats) and sign in with GitHub as an organization member.
Choose Anthropic or OpenAI Codex and follow the page's sign-in instructions.
Use a fresh, golem-only sign-in, never the credential used by your own CLI.
Refreshing sign-ins rotate; sharing one with another CLI can invalidate either copy.

The browser encrypts the sign-in for the private ops repository before uploading it.
The router relays ciphertext and cannot read the credential.
Registering the same provider again replaces that seat; selecting a preferred provider influences fallback when the requested provider is unavailable.
After successful registration, remove the temporary local sign-in folder as the page instructs.

Anthropic seats support Claude and Pi; OpenAI Codex seats support Codex and Pi.
The same stored Codex seat serves both harnesses, with token refresh written back by the runner.
A fallback names the requested and selected seat/harness/model and its reason.
The seat page exposes only your own registered providers.

## Run, observe, stop

Comment with `@isp-golem-xiv <name>` on the first line, followed by your instruction.
A bare `@isp-golem-xiv` lists the repository's golems; `@isp-golem-xiv seat` shows your providers and the registration link.
Tick a **Run** box on the pinned **Golems** issue to start that golem on your seat.
The App clears the box after handling it.

Eyes acknowledge the mention; a rocket indicates dispatch.
The `golem/<name>` check shows outcome, paying seat, harness, model, budget and private ops log link.
The repository dashboard shows the last ordinary runner result per golem, not a historical ledger.
Open **Triggers and seats** for schedules, events and unattended payers, or **Last-run details** for audit metadata and the private log.
A blocked result with a confirmed destination opens the target check directly.
Same-seat and same-golem runs queue rather than overlap.
Changes that pass the golem's verification command are published on its owned branch and pull request.
A new signed close or merge event can retire that branch; no cleanup job sweeps historical PRs.
The PR must still be the latest matching bot-owned close, the branch must be uniquely assigned in the default-branch definitions, and the closing tip must be a verified bot commit.
The router checks for open PRs using the branch as head or base, and never targets a protected, default or onboarding branch or the ops repository.
Git checks the expected closing commit during deletion; the router never retries with an unconditional delete.
PR metadata is a preflight check, not part of Git's ref transaction: do not reopen or start another PR on the unchanged branch while cleanup is running.
If cleanup reports a refusal or uncertain result, inspect the branch tip and PRs before reusing the name; do not blindly delete a historical branch to unblock a run.

A run first prepares the agent image: usually it loads a cached image within about a minute, but after a change to the image sources or the pinned Mise, at a UTC month boundary, or once the cache was evicted (the eviction policy of the Blacksmith cache is not verified), the first run builds it, which takes about three minutes.
The ops `agent-image` workflow fills that cache on a miss after any trunk change to `runner.yml` or `agent-image.yml`, daily at 00:05 UTC, and when started by hand before an important run.

A `retrying` check means the runner reported a transient failure or a used-up quota before publishing anything.
Its `reason:` line is `provider temporarily unavailable` or `seat usage limit reached`; the agent container reduces provider errors to such a fixed class, and the provider's own text never reaches a check, reply or log.
The runner asks for a retry after every such failure and the coordinator decides within the request's budgets; legacy read-only Claude runs never bind and never retry.
When the coordinator refuses, the run ends `blocked`: the runner adds the `blocked` label and, for a mention, the usual blocked reply with its own reason, and coordinator maintenance closes the check with the coordinator's reason, such as `transient failure; retry not scheduled (retries exhausted)`; until then the check still reads `retrying`.
A refused quota stop still pauses the seat.
A run stopped meanwhile keeps its `stopped` check and gets neither label nor reply.
To tell the two apart the runner reads the check back; if that read fails, the run ends without label, reply or dashboard update rather than risk answering a stopped run, and maintenance still closes the check.
If the runner cannot reach the coordinator after writing the `retrying` check, nobody is answered: reconciliation closes that check as `blocked` with `execution/publication outcome unconfirmed`.
A run that ends on its time budget is `incomplete` and publishes its verified work as usual, whatever its final provider failure: transient, Codex still reconnecting, a used-up quota or a rejected sign-in; it then asks for no retry and pauses no seat, which pauses on its next quota hit.
Only such a run that left no candidate changes ends in its failure instead: a transient retry, a quota stop with its capped reset, or for a rejected sign-in the usual `blocked`.
A fresh run with its own `golem/<name>` check on the original commit follows, at most twice per request after transient failures, about 5 and then 20 minutes later; the dashboard says when, in UTC.
A used-up quota pauses that seat until the provider's reset, at most five hours (the runner caps what the run reports; the coordinator itself allows seven days) and an hour when unknown or already past, and its queued runs wait; the request then resumes once, keeping its transient retries.
While the seat is paused, new runs for it are refused at once with `seat paused until <UTC time>`: a mention or run box gets a refusal reply, other runs a `blocked` check; there is no early resume.
A resumed run that hits the quota again ends `blocked` with `provider quota used up; run not resumed (quota already resumed once)`.
Each scheduled retry holds one of the coordinator's 32 queue places, so admissions are refused earlier while retries are scheduled, and a scheduled retry always finds room.
A run that ends while the queue is full cannot schedule its retry and ends `blocked` with `retry not scheduled (queue full)`.
A promotion that keeps failing backs off a minute more each time and gives up after 48 attempts, about 20 hours, with `promotion failed`.
A mention gets its reply from the final run only.
After a cancelled or refused retry the repository dashboard keeps its `retrying at …` line until that golem's next run updates it; the checks show the final outcome.

Comment `@isp-golem-xiv stop` in the run's thread to request cancellation.
It selects one request in the thread: the newest running mention, otherwise the newest waiting one, including a pending retry.
The stop reaches the run when its runner admits it, right after preparation, so a stop during a cached start takes about a minute.
Cancellation acknowledgment alone does not release execution ownership; reconciliation waits for a confirmed terminal workflow.
Do not replay a delivery merely because a reply is slow.

## Read the organization dashboard

The admin dashboard is at [/admin](https://isp-golem-xiv.isp-insoft-gmbh.workers.dev/admin).
Organization members sign in with GitHub; every data request rechecks current membership.

- **Runs:** paginated metadata for the last 30 days, with repository, golem, trigger, seat, observed model, outcome, duration and ops log.
- **Usage:** counts and observed time per paying person/provider over loaded verified records, not provider charges or billed Actions minutes.
- **Health:** workflow failures, blocked/incomplete/stopped outcomes, missing audits, and runs from before audits existed.
- **Seats:** registered providers with each seat's latest successful and blocked run among loaded audits, and unmatched secret-name identities for people who left the organization.
- **Repositories:** installed repositories, enabled golems and invalid definitions; unavailable repository metadata does not prevent loading later repositories.

Use the pagination controls before interpreting totals; partial, missing, malformed and pending records are explicitly labeled.
Duration is Actions start to final target check completion, not billing time.
Unknown values are not requested settings or inferred successful results.
Runs created before 2026-11-13 predate audits and are counted apart from missing audits; nothing is backfilled.
Sign-in expiry and refresh state are not recorded, so the dashboard cannot warn before a seat expires; a failing seat shows as blocked runs, and a failed Codex refresh write-back adds a `seat refresh` note to that run's check, and expiry is never inferred from a secret's update time.
Private log links require separate access to `isp-golem-xiv-ops`.
Repositories groups configured, unconfigured and unknown entries; configured repositories can have mixed, disabled, or no definitions.
Open an unconfigured repository to review its proposed starter PR and files; submission can return an existing or closed PR and never reopens it.

### Inspect Queue as an organization owner

Open Operations → Queue and refresh before interpreting a hold.
If Queue is unavailable on an older login, use **Sign in again** to bind the browser session to your GitHub identity.
Ordinary members can still read the other dashboard sections and use repository-authorized onboarding.
Queue groups requests by paying seat, shows reservations first, and keeps pending requests in journal order.
Cross-seat blockers link to their exact requests; seat grouping does not imply global dispatch order.
Waiting age is measured from immutable request creation to the displayed snapshot time.
Candidate requests still need normal dispatch preflight; the view and evidence recheck do not advance the queue.

- **Review pending cancellation:** requires the exact pending request, no dispatch intent or run, and verification of its original queued check.
  Confirmation records a stop request, not an Actions cancellation; normal maintenance completes its check.
- **Cancel pending retry:** a terminal request with a scheduled fresh run, cancellable like a pending request; maintenance completes its checks as `stopped`.
  The status line names seats paused for provider quota and until when.
- **Recheck release evidence:** requires the exact bound attempt, terminal workflow proof and a verified completed check or durable audit.
  **Verify and release** appears only for eligible evidence and confirms just that reservation, without dispatching a replacement.
- **Unknown run or missing proof:** keep the reservation; inspect private evidence or ask the operations owner to investigate.
  The inline missing fact explains what blocks release; open **Why?** for the next step.
  A matching title alone cannot repair an unbound dispatch, including the historical Anthropic incident.

An expired or changed preview must be checked again; do not repeat an unconfirmed request without reviewing fresh queue state.
Actor, action and request association are in the authoritative `queue.json` commit history even after ordinary retirement.

### Read private session activity

Open Operations → Run history → an audited run → **Load session**.
This requires a current organization owner and a browser sign-in that carries the stable GitHub identity; use **Sign in again** if needed.
Role and identity are rechecked with GitHub on every load.
Organization membership or a bearer token alone cannot read sessions.
The session reader is under the existing owner identity cookie path, but it does not read or change queue actions.

Activity is ordered by observed harness record, not a complete or authoritative record of what the agent did.
Expect assistant-message markers, known tool categories, tool completion where observed, and fixed exit reasons.
Raw prompt and system records, intermediate prose, hidden reasoning, environment values, tool arguments, arbitrary output, and unknown tool names are not copied from the harness stream.
A session can include up to 1,024 UTF-8 bytes from the typed final report or blocked explanation, only after the same text was successfully posted in an eligible target reply and the completed check was confirmed.
The host checks the entire typed text with `OutputGuard` after credential refresh and publication-token minting, then rejects control characters other than line feed and tab, rejects bidirectional controls, and clips on a UTF-8 boundary.
This is not arbitrary secret redaction, and the system cannot independently certify the contents of prose already approved for the target.
Untyped partial prose, unattended and check-only results, failed replies or checks, and rejected excerpts leave only activity markers.
Editing or deleting a target reply does not invalidate its already-stored excerpt; normal expiry and eviction still apply.
A finished capture means its upload and observed process exit completed, not that verification or publication succeeded.
The runner keeps the start marker, the latest 479 activity events and the exit reason.
Older activity rolls out of the window without stopping the agent or increasing the upload budget.
A partial or truncated capture is labeled; a missing session means not recorded, expired, evicted, or no usable upload.
Use **Open private run log** for existing ops evidence and access requirements.

Capture starts with new protocol v2 runs for Claude Code, Codex and Pi, including both Pi seat types.
Legacy read-only Claude v1 has no exact coordinator bind and is deliberately excluded.
Historical runs are not backfilled, and the dashboard has no session entry point for runs without a verified audit.
Capture is buffered in runner memory and uploaded only after the agent and any verifier are confirmed destroyed.
A cancelled or crashed host before that point leaves no capture; a failure mid-upload leaves the accepted prefix when there is one.
A lost, stopped or retired coordinator binding rejects further chunks.
Recording can add at most five seconds of upload wait and does not change run disposition or release ownership.

Chunks expire seven days after the first accepted upload, with no expiry extension.
The live reader hides expired rows immediately; hourly maintenance deletes at most 128 expired attempts per tick.
The cache keeps at most 1,024 attempts and evicts the oldest whole attempt when full.
The hard cap is 16 gzip chunks of at most 16 KiB compressed per attempt, or at most 256 MiB of compressed payload overall, excluding database overhead.
A chunk holds at most 32 events and 4 KiB decoded; only the terminal chunk can contain the single approved excerpt.
Eviction and expiry are not promises of physical erasure from Cloudflare snapshots, Time Travel, backups, or already-open clients.
Cloudflare account users with direct D1 access can bypass application authorization; restrict D1 access separately.

## Diagnose a refusal or blocked run

Read the refusal's remedy or the check summary first; a `blocked` or `incomplete` check names its reason on a `reason:` line.
Unknown golem → check its spelling and `.golems/` validation.
No seat → register a supported seat, then make a new mention.
Not a member → ask an organization owner to verify membership.
Invalid definition → fix the golem configuration in a reviewed pull request.

For `blocked`, inspect the private ops log as described below.
Common reasons:

- `Mise release asset unavailable`, `Mise archive SHA-256 mismatch` or another Mise selection failure: check that the workspace's hard minimum names an exact official Linux x64 release with its published checksum; the runner does not fall back to an older executable.
- `verification container execution failed` or `target preparation container execution failed`: the repository's own command failed; its output tail in the log shows why.
- `container failed after a process in it was killed at its memory limit`: the kernel recorded a memory kill; check the VM’s available memory and concurrent processes before retrying.
- `container killed before its time budget`: the container ended with SIGKILL before its time ran out.
- `target preparation used the whole run budget`: installing the repository's toolchain took the golem's whole `timeout`; raise `timeout` or slim the toolchain.
- `verification exceeded its 20-minute budget`: the golem's `verify` command ran too long; point it at a faster check.
- `snapshot file limit exceeded` or `snapshot byte limit exceeded`: a file or the total was over the bounds, 4 MiB per file and 64 MiB in total for the repository snapshot, 64 MiB and 512 MiB for workspace scans excluding new ignored output and disposable harness state.
- `verification mutated workspace; publication blocked`: verification changed a candidate file or restored a deletion.
  The verifier starts from the proposed tree, not the agent’s build directory.
  New files ignored by the original snapshot are discarded before verification and excluded from publication.
- `transient failure; retry not scheduled (<why>)`: the provider stayed overloaded, rate limited or unreachable, or Codex was still reconnecting when the budget ran out, and the request's two transient retries were used up (`retries exhausted`) or could not be scheduled; the reply says `provider temporarily unavailable`; check the provider's status, then start the golem again.
- `provider quota used up; run not resumed (<why>)`: the paying seat hit its subscription limit after its one resumption (`quota already resumed once`), or the resumption could not be scheduled; the seat stays paused until the reset, and the reply says `seat usage limit reached`; wait for the reset or let another seat pay.
- `seat sign-in rejected by provider; register the seat again`: the provider refused the stored sign-in; register a fresh one through Seats.
- `agent reported task blocked`: the golem itself declined.
  If requester feedback is authorized, the reply quotes the golem's explanation and the target check may show its first safe line as literal text.
  Otherwise the check keeps the generic reason.

Never put target code, credentials, raw provider replies or private logs into the public code repository.
A protected-path refusal must be fixed in the task or repository configuration, not by weakening runner guards.
An `incomplete` run can publish only verified work; a later mention continues its owned branch.

If a run remains reserved after startup or transport failure, preserve its request/run identities and investigate coordinator evidence before taking action.
Do not reset queue state, manually mark terminal, or blindly redispatch.
Use the read-only defaults of `tools/repair-unbound.mjs`; any guarded repair needs matching provenance and deployed-source checks.
For a broken provider sign-in, register a fresh replacement through Seats rather than copying an old local credential.

## Read a run log

The check's log link opens the private ops run; read it there or with `gh run view <id> --repo isp-insoft-gmbh/isp-golem-xiv-ops --log`, which prefixes each line with job, step and timestamp.
Lines starting with the word `golem` come from the runner; output tails follow unprefixed between `::stop-commands::` markers, and the image build prints Docker's own output.
Read-only runs print the snapshot, Mise selection and agent phases and end with `golem completed: replied`.

- `golem image:` in the preparation step: loaded from cache, or no usable cache, building, then built, cached; a build also runs the image's own self-tests.
- `golem lifecycle:` admitted, containers_destroyed, publication_credentials_minted, publication_complete, reservation_released, in that order; a missing step shows where the run stopped.
  `admitted` means the run owns the queue reservation, not that target validation passed or an agent started.
- `golem startup:` target installation token or validation failure; `golem GitHub:` reports the HTTP method and rejection status without the URL or body.
- `golem mise: using verified <version>` appears only when using a checked per-run upgrade.
- `golem phase:` precedes each step reached: snapshot, Mise selection, target preparation, agent, agent result, agent workspace scan, verification, verified workspace scan (only after a passing verification), publication (only when there are changes); an error after a phase line belongs to that phase.
- `golem dashboard:` whether the repository dashboard was updated, before publication_complete; for a run asking for a retry, after reservation_released, because the dashboard names when the fresh run is due.
- `golem retry:` after reservation_released, `fresh run due <UTC minute>`, `not scheduled, blocked` (followed by the label and reply; coordinator maintenance closes the check) or `not scheduled, stopped` (nothing follows).
- `golem container:` each container's stage, exit code, duration and output sizes, and whether a memory kill was recorded.
- `golem target preparation` and `golem verification` print the last lines (at most 200 or 16 KiB) of each output stream on every run, or that the stream was empty; a tail containing a registered credential is withheld entirely, and agent output is never printed.
- `golem seat:` for OpenAI Codex seats, also under Pi: unchanged, refreshed, or write-back failed; a failed write-back also appears in the check summary, and the next run may need a fresh sign-in; Anthropic seats print no seat line.
- `golem runner failed:` the run's final error.

## Roll out the session cache

1. Before merging the first change that binds `SESSION_CACHE`, apply [the additive migration](../router/migrations/0001_session_cache.sql) to `isp-golem-xiv-session-cache` (`84eefdd7-fcf5-4945-afe7-c5403d5d958e`) in the router Cloudflare account using the approved D1 migration path.
   Do not use the code repository or an external tool to upload a dump.
   This migration can be applied before the Worker change and replayed; it does not migrate or read existing queue state.
   If the current migration is already applied, no schema change is needed for approved reply excerpts.
2. With the production deploy token, verify D1 database metadata access and the schema-only query.
   Keep the existing Workers permissions; add account-scoped D1 Read if needed for these checks, not D1 Write for deploy.
   `tools/deploy.nu` validates the name, UUID and required schema objects before uploading a Worker with the `SESSION_CACHE` binding.
   It does not apply the migration, fetch session rows, or print API response bodies.
3. Deploy through the existing trunk CI path and check exact Worker SHA, binding and `/health`.
   Inspect only binding metadata; do not dump secrets.
   The router deployment alone cannot record a session from an older runner.
4. Release and pin the new runner in the usual order below; no new runner env variable or target permission is needed.
   Only after approval for a seat run, check that a future test run has a session as an owner and that a current ordinary member is denied.
   Do not copy the resulting private activity into public CI, checks, audits, or this repository.
5. For rollback, revert through CI and pin an approved previous release if needed.
   Stop new writes before removing the binding or schema.
   A Worker without this feature also lacks its cleanup tick, so arrange authorized retention for existing rows if rollback persists.
   Do not assume rollback or deleting a row erases provider-managed copies.

## Repository credential profiles

Management is deployed from #109 (`31bd5ac`); credential execution is staged locally and not enabled in production.
Do not add `credentials: [staging-read]` to production golems until execution rollout is verified.
Credential declarations never start ordinary runs from mentions, events, or GitHub dashboard boxes.
A current target-repository admin with a fresh identity-bearing browser session can open **Load credential profiles** on a configured repository.
The browser seals each value for the profile public key before upload; the Worker stores ciphertext in a dedicated per-repository Durable Object and never returns it to the admin UI.
Grants require a declaration naming that profile at the displayed default-branch commit.
Replacing or deleting a value removes all its grants; recreating a profile does not restore them.
The profile store is not the transcript cache and writes no Git refs, Actions inputs, or GitHub secrets.
The [generic workflow template](../ops-staging/credential-runner.yml) omits private seat identities and is not the deployed file.

### Enable management

1. In GitHub's `production` environment, set the Actions **variable** `CREDENTIAL_PROFILE_PUBLIC_KEY` to standard padded Base64 of the raw 32-byte public key from a dedicated libsodium `crypto_box_keypair` (X25519).
   This is exactly 44 characters with one trailing `=`, no whitespace, PEM, SSH prefix, or Base64URL alphabet.
   Keep the matching raw 32-byte `crypto_box_keypair` secret key separately in approved offline custody; if encoded as text, use standard padded Base64 of those bytes, not a seed or PKCS#8.
   No private key variable or runtime binding exists for this rollout; do not put it in GitHub or Cloudflare.
   Verify the public key matches the retained pair before accepting uploads.
   An unset or empty variable leaves management unavailable without disabling ordinary golems; malformed configuration fails deploy metadata validation.
2. Deploy through existing trunk CI.
   The Worker exports `CredentialProfiles` and binds it as `CREDENTIAL_PROFILES`.
   The additive `credential-profiles-sqlite-v1` migration creates that SQLite namespace without touching the Coordinator or transcript D1; subsequent deployments do not replay it.
   No new GitHub App permissions, runner release, ops pin, or seat run are needed for management.
3. Verify the exact deployed Worker SHA and `/health`, the migration tag and binding metadata, then confirm management is visible to an active target-repository admin and denied to a non-admin.
   Re-sign in if the identity cookie predates this rollout.
   Do not log or fetch credential contents for verification.
4. To disable management, remove the public variable and redeploy the compatible Worker without removing the class, namespace, or current migration tag.
   Do not roll back via a deploy script that predates `credential-profiles-sqlite-v1`.
   Key rotation is a public-key update followed by new sealed values and explicit new grants, not a restore of prior grants.

### Credential execution rollout

The staged mode accepts manual requests only from a freshly authorized target-repository admin in `/admin`, or from the authenticated scheduler with an active named owner.
There is no freeform instruction, issue, pull request, comment, or continuation context.
Each requested profile must be granted to the golem at the exact current default-branch commit.
The first execution mode uses nonrefreshing Anthropic seats with Claude or Pi so a refresh file cannot carry profile contents back to the host.
It rejects definitions with `verify` rather than silently skipping a verification promise.
The agent receives `GOLEM_PROFILE_<UPPERCASE_NAME_WITH_UNDERSCORES>` on a read-only snapshot with disposable writable space; `staging-read` maps to `GOLEM_PROFILE_STAGING_READ`.
The check records workflow status only, not a model report or task success, and no agent session, reply, diff, verifier output, or artifact is retained.
An authorized sandbox can disclose any value it can read, including via its permitted network access.

1. Deploy reviewed Worker code with the GitHub `production` variable `CREDENTIAL_WORKFLOW_SHA` unset; it will not issue credentials or admit credential runs.
   Keep the management binding and public key in place.
2. Release and integrity-check the runner before pinning its release tag and binary SHA-256 in the private workflow.
   Install the reviewed file as `.github/workflows/credential-runner.yml` in private ops, without changing ordinary `runner.yml`.
   Pin the binary in the workflow source, not a mutable variable, so the trusted workflow commit covers the binary digest.
3. Restrict the `credential-execution` environment to deployments from the exact `trunk` branch; do not reuse it for other workflows.
   This is an environment deployment branch policy, not branch protection; private ops `trunk` is currently unprotected.
   No per-run required reviewers are configured: the repository-admin commit grant plus JIT checks authorize manual and unattended runs.
   The real credential job checks the validated seat name against its static secret reference before any secret-bearing step; the separate identity probe references no secrets.
   For the current single-seat lane, `CREDENTIAL_SEAT_LOGIN` must match that exact mapping; the Router refuses other manual administrators and scheduled owners before selecting a seat.
   To onboard a different seat, review the private workflow's static mapping change, verify the resulting ops commit with a fresh no-seat identity probe, and update the production mapping and pin together.
4. Verify the no-seat probe on the exact merged ops `trunk` SHA with an empty credential environment before provisioning anything.
   The environment's eventual `GOLEM_CREDENTIAL_PRIVATE_KEY` is the standard padded Base64 of the matching raw 32-byte X25519 secret key retained during the management rollout.
   The Worker and ordinary workflow never get this key or the privileged job's identity token.
   After explicit activation approval, configure `CREDENTIAL_SEAT_LOGIN` and `CREDENTIAL_WORKFLOW_SHA` (the full **ops trunk commit** SHA) in the public code repository's `production` environment, then deploy through trunk CI.
   Any ops trunk movement requires a reviewed pin update; a well-formed pin alone is not readiness.
   Verify dispatch returns a run ID and the GitHub OIDC claims match the exact immutable owner-and-repository-ID subject, environment, workflow, SHA, event, request audience, run, and first attempt.
   A lost dispatch response never grants credentials to a run discovered by title.
   Reruns cannot receive credentials.
   Reconciliation uses read-only evidence for exact attempt one, requires the latest attempt to be terminal, and rechecks the latest attempt after writing the target check before releasing the reservation.
   Missing, ambiguous, or conflicting evidence keeps the seat held.
   Any test spending a seat requires separate approval.
5. Before rolling back, remove `CREDENTIAL_WORKFLOW_SHA`, deploy that configuration, and let credential reservations reach terminal state under a compatible coordinator.
   Verify previous versions refuse the versioned dispatch without falling back and never roll back queue code while credential records are active.
   Delete, replacement, or revoke governs future releases, not already issued values; revoke or rotate at the issuer if an issued value must stop working.
   Never restore grants automatically or assume deletion physically erases provider-managed backups.

## Cloudflare Free budget

Target at most 5% of each shared Free allowance across all Golems repositories on a normal day, 10% on a busy day.
Measure storage against retained capacity and per-invocation CPU separately.
Treat these as operating targets, not permission to drop work, loosen credential checks or purchase a plan.

## Release and verify

Changes reach `trunk` only through a pull request with required `ci` green on the exact head.
CI performs deployments; operators do not deploy locally.
The private ops repository's plan offers no branch protection, so its pull requests merge only through the gate below.

A runner change reaches golems through `mise run rollout -- <step>`, one step at a time, after the change itself is merged:

1. `release '<summary>'` first requires the `production` variable `CREDENTIAL_WORKFLOW_SHA` to equal ops `trunk` and the mirror in `ops/` to be byte-identical to live ops, so no release number is spent on a rollout that could not continue.
   It requires `ci` and `deploy` passed on the current `trunk` and `/health` reporting that commit.
   It creates the next annotated tag `v<n>` on exactly that commit and waits for its single release run.
   It then runs `tools/verify-release.mjs`, which ties the tag to that source and run, compares the asset's SHA-256 with GitHub's digest, the `.sha256` sidecar and `SHA256SUMS`, and requires the embedded image to assert the Mise version of the source's `agent.Dockerfile`.
   A release that fails in CI costs its number: fix `trunk`, `reset`, and release again, with the same summary if you like.
   If an interrupted release left the latest tag annotated by the tool under the configured author email with this summary, that tag is adopted wherever `trunk` moved since, once `ci` and `deploy` passed on its target, unless its release run failed or ops already pins it.
2. `pin-ops` requires the mirror in `ops/` here to be byte-identical to live ops.
   Through the contents API it commits to `pin/runner-v<n>` only the new `RUNNER_RELEASE_URL` and `RUNNER_SHA256` in `.github/workflows/runner.yml`, plus its Mise `version` when the release's image asserts a new Mise, since the image copies the host's Mise.
   It opens the pull request, waits for `ci` on its head and stops for review.
3. `merge-ops` squash-merges exactly the reviewed head through the gate, and only while ops `trunk` is still the commit the pin was made on.
   Merging starts `agent-image`.
   It then deletes `pin/runner-v<n>` if the branch still points at the merged head; it logs the outcome, and a failed deletion never stops the rollout.
4. `probe` dispatches the credential workflow's no-seat identity probe with a fresh delivery ID.
   It requires success on exactly the merged ops commit, attempt one, with `identity_probe` succeeded and `credential` skipped.
   Only then does it change the `production` variable `CREDENTIAL_WORKFLOW_SHA` from the previous ops `trunk` commit to the merged one; any other current value refuses.
   GitHub has no compare-and-set for variables, so the value is read again right before and after the write.
5. `mirror` commits live `runner.yml` to `ops/runner.yml` byte for byte, checked by equal Git blob IDs, while the other mirrored files must already be identical.
   It adds the integrity record under `evidence/` in the same commit.
   It opens the pull request, waits for `ci` and stops for review.
6. `merge-mirror` squash-merges through the gate, then requires `ci` and `deploy` passed on the merge commit and the deploy log to show `CREDENTIAL_WORKFLOW_SHA` equal to the merged ops commit and `Deployed isp-golem-xiv at` the merge commit.
   It waits for `/health` to report the merge commit and for `agent-image` on the ops commit to succeed with `golem image: built, cached` or a cache hit.
   If `trunk` moved past the merge, the step refuses; after checking what moved it, `merge-mirror --trunk <current trunk>` requires that commit to be the current `trunk` and to contain the merge, and runs the same deploy, pin line, `/health` and image checks on it instead.
7. The next golem run must log `golem image: loaded from cache`.

The gate defers to GitHub's rules and expects no particular reviewer, person or bot.
It requires an open pull request into `trunk` at exactly the recorded head, in a `CLEAN` merge state, which reflects whatever branch protection requires, and `ci` green on that head.
Ops has no branch protection, so there `CLEAN` follows from green `ci` alone.
Beyond that, no review thread may be unresolved, whoever started it, and no reviewer's latest review may request changes; commented and pending reviews decide nothing, and a dismissed one clears that reviewer's request.
More threads or reviews than one page of 100 lists refuse.
Comments, approvals and other reviews never block, and no review is required: resuming a step at a review point is the operator's decision.
A merge by hand on GitHub, squashed and with the head unchanged, is the alternative; then rerun the step.
It adopts that merge only into `trunk`, as one squash commit, with the head at merge equal to the head it recorded.
For ops the merge must sit on the commit the pin was made on, carry the pinned `runner.yml` bytes and still be ops `trunk`; for the mirror its files must still be byte-identical to live ops and `trunk` must contain it.
Every check runs before anything is recorded, so a refused adoption leaves the state as it was.
It prints and records `merged by hand at <sha>; the tool's gate was not applied`, and every later check runs unchanged.
If the tool sent its own merge request after the gate passed but never received the answer, it cannot tell that merge from one by hand and records exactly that instead.
Read every comment and thread at the review points before resuming.

`mise run rollout -- status` shows the recorded progress and the next command.
Each step re-reads GitHub and refuses on drift, such as a moved `trunk`, a changed head or a changed production pin, instead of repairing it.
What a commit changes is computed from the complete recursive trees of both commits, never from GitHub's comparison, which lists at most 300 files; a tree GitHub cannot list completely, or more `ci` check runs than one page shows, refuses.
Rerunning a step resumes it without repeating a completed write.
Progress lives in `isp-golem-xiv-rollout.json` in the clone's Git common directory (`git rev-parse --git-common-dir`), so it survives reboots and every worktree of the clone shares it.
`reset` archives it next to itself and changes nothing on GitHub.
One step runs at a time: each holds `isp-golem-xiv-rollout.json.lock` next to the state until it ends.
Every step, `reset` included, refuses while the lock exists, and says when its holder looks stale: recorded on this host by a process that no longer runs.
A step killed by a signal leaves the lock behind; once no step runs, `mise run rollout -- unlock` removes it and changes nothing else.
No step prints secrets or log contents.
`rollout release` is the normal path; `mise run release` and `mise run verify-release` stay for manual use, such as a release that is not rolled out.

If `trunk` moves while the mirror pull request awaits review, its merge state turns `BEHIND` and the gate refuses.
A rebased head is not adopted, because the reviewed head no longer matches.
Close that pull request, delete its branch, run `mise run rollout -- reset --step mirror`, then `mise run rollout -- mirror` builds the mirror on the current `trunk` without repeating earlier steps.
Ops `trunk` moving before the pin merges also refuses; that needs an owner decision, since the probe and production pin name the exact ops commit.

### Ops changes

Any other reviewed ops pull request, such as a Renovate action or Mise bump, reaches ops `trunk` only through `mise run rollout -- ops-change --pr <n>`, because ops `trunk` is the production `CREDENTIAL_WORKFLOW_SHA`.
It refuses a change to `RUNNER_RELEASE_URL`, `RUNNER_RELEASE` or `RUNNER_SHA256` in any workflow: those change only through `release`, or by hand for the credential runner.
It also refuses a change to the host Mise `version` of `runner.yml` or `credential-runner.yml`, or of any workflow that hands its installed Mise to a pinned runner, since that runner's image asserts the exact Mise it was released with; the identity probe skips the credential job, so nothing else would catch it.
Renovate's ops configuration keeps both of these Mise pins out of its pull requests.
It also refuses moving the push paths of `agent-image.yml` away from `IMAGE_PATHS` in `tools/rollout.nu`, which decides when it waits for the agent image; change both by hand.
It records the pull request only while it is open into `trunk`, its head contains ops `trunk`, production pins ops `trunk` and the mirror in `ops/` equals live ops.
It refuses deleting, renaming or changing the mode or type of a mirrored file or of `credential-runner.yml`, which the rollout reads after the merge; such a structural change needs a hand-made mirror change outside `ops-change`.
A head behind `trunk` must be brought up to date before the first run, which records that head.
It then merges exactly that head through the gate above, or adopts a merge by hand: one squash commit onto the recorded ops `trunk`, with the head's tree, that is still ops `trunk`.
It probes and pins production exactly as `probe` does.
If the change touched a mirrored file, it commits those files byte for byte to `ops/`, opens the pull request, waits for `ci` and stops for review.
Rerunning `ops-change` then merges the mirror through the same gate or adopts a merge by hand, and runs the deploy, pin line and `/health` checks of `merge-mirror`.
If the change touched no mirrored file, no `trunk` push deploys the new pin, so it reruns the latest deploy run of the current `trunk`, whose deploy job reads the production variables anew.
That attempt must log the new pin, deploy that `trunk` commit and skip nothing as superseded, and `/health` must report the commit.
GitHub reruns a run only within 30 days of it; after that, or when `trunk` moved, `ops-change --trunk <current trunk>` checks the deploy of the current `trunk` instead.
It checks `agent-image` only when the change touched `runner.yml` or `agent-image.yml`, the paths whose push starts it.
`ops-staging/credential-runner.yml` is a template rather than a mirror, so a credential workflow change opens no mirror pull request.
`ops-change` shares the state file and lock with `rollout`: neither starts while the other is in progress, and `status`, `reset`, `reset --step mirror` and `unlock` work alike.

Harness and `uv` versions live only in `runner/agent.mise.toml`; the image build reads each exact pin there and asserts the installed tool reports it.
`runner/container.cjs` sorts provider failures into fixed classes by each harness's own error fields and message text, which the image probes never produce, so review a harness bump's release notes for changed failure messages.
Renovate, configured in `.github/renovate.json5`, proposes the npm harness pins as one grouped pull request on Monday mornings and never merges it.
The organization runs the Renovate app on selected repositories; it acts here only while this repository is selected.
In the private ops repository Renovate proposes only GitHub Actions and Mise pins, as one grouped pull request on the first of each month that names `ops-change` in its body.
[`ops-staging/renovate.json`](../ops-staging/renovate.json) is the reviewed source of that repository's `renovate.json`; change it here first.

Deploy a router that understands `retry` before pinning a runner that sends it.
Rolling the router back to a version without retries drops every pending retry and seat pause: older coordinators ignore those journal fields, retire such rows and dispatch paused seats, and the affected `retrying` checks stay as they are.
A paused-seat refusal whose check was not yet completed keeps a queued `golem/<name>` check under an older coordinator, which never completes it.
An older coordinator rejects an existing `retrying` admin audit, so a row whose audit says `retrying` stays in the journal, holding a queue place, until the router rolls forward; an older admin dashboard counts such audits as malformed.
Runners that never send `retry` behave as before.
For the compact issue dashboard, deploy the compatible router before pinning the new ordinary runner.
Existing issues adopt the compact format on the normal dashboard re-render; until then the new runner writes the legacy format without destination metadata.
Older ordinary runners do not patch compact results; their checks and publication continue, and a later compatible run refreshes the issue.
Do not rotate the credential runner just to change this UI: its status-only check path does not write the issue.
Even an ordinary runner pin moves ops `trunk` and invalidates the credential lane's exact `CREDENTIAL_WORKFLOW_SHA` assumption.
Coordinate the ops merge, exact-SHA no-seat identity probe, reviewed production pin update and Worker deploy as one rollout; plan for credential admission to be unavailable until the new pin is active.
Do not broaden the OIDC subject or accept multiple hashes to bridge the change.

After changes to promised behaviour, run `mise run accept -- --slice 4`; it spends about a dozen seat runs on fresh test repositories and deletes them unless `--keep` is given.
Windows Worker suites run unchanged through WSL; setup and the explicit native diagnostic override are described in [DEVELOPMENT.md](DEVELOPMENT.md).
