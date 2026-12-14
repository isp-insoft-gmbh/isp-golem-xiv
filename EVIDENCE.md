# Evidence

Proofs for the evidence promises in [contract.nuon](contract.nuon) and for the system as it runs now.
Dated proofs up to 2026-11-24 are in [history/evidence-log.md](history/evidence-log.md); a new proof gets a dated entry under "Log" at the end of this file.

## Evidence promises

`accept.nu` reads these lines: one per evidence promise, each with a recorded run or a test.

- schedule-owner: [genuine scheduled run 41800937735](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/41800937735) `router/tests/worker.mjs` covers daily occurrence identity, owner selection, restart and duplicate prevention; real Cloudflare cron discovered the fresh sandbox, completed its only scheduled check `126476131244` for delivery `479fffd1-0986-c3b9-1fff-69f0544c6caa` as no_change on `bugabinga/anthropic` with observed `claude-sonnet-5-5`, null human context, reason and no unsolicited comments; full real outcome-proof process exited 0.
- incomplete: [timeout run 41792613276](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/41792613276) exhausted its 120s budget, completed check `126448315273` as neutral/incomplete and published verified `FIRST` content in commit `94b851f29f982fb194d8ba844007b85f7834dfe8`; [continuation 41793038096](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/41793038096) completed check `126450510319` as changed, preserved that exact first line and appended `SECOND` in child commit `b4f48c72a8ddbaa64c200205bf29682c6bd4f02a` on the same [PR #3](https://github.com/isp-insoft-gmbh/isp-golem-xiv-test-outcomes-mw1sksn2-4472a81e/pull/3), with owner seat/model footers and matching immutable request/terminal bindings verified by the Slice 2 proof tool `tools/prove-slice2-outcomes.mjs` (removed on 2026-11-24, kept in git history).
- bot-owner: [real owner-seat run 41792488962](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/41792488962) `router/tests/worker.mjs` covers the owner-seat decision; actual GitHub Actions bot created [issue #1](https://github.com/isp-insoft-gmbh/isp-golem-xiv-test-outcomes-mw1sksn2-4472a81e/issues/1), immutable delivery `8f3ad966-5b73-5975-cfe3-86c919c853d0` binds check `126448312133` to actor `github-actions[bot]` and owner `bugabinga`, completed no_change on `bugabinga/anthropic` using Claude `claude-sonnet-5-5`, with a reason and no response comment.
- refused-no-seat: [deployed refusal](https://github.com/isp-insoft-gmbh/isp-golem-xiv-test-mw126nzr-2665e70b/issues/1#issuecomment-6613042205) the refusal proof tool `tools/prove-refusals.mjs` (removed on 2026-11-24, kept in git history) cloned an actual App delivery, signed a simulation for member `akonczalla` without a seat, observed the App's `no-seat` reply and registration link, with zero matching runner runs.
- seat-registration: [first run on the registered seat 43202580042](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/43202580042) Oliver signed in on the deployed seats page in a separate Firefox profile and registered a fresh golem-only Codex sign-in; the browser sealed it and the router relayed only ciphertext, creating `SEAT_BUGABINGA__OPENAI_CODEX` at 2026-11-12T10:39:09Z (secret metadata only); the next mention, comment `6821378271`, ran on it: check `131129389837` replied, `seat: bugabinga/openai-codex`, `harness: codex`. `router/tests/worker.mjs` covers callback, session, CSRF and exact ciphertext relay, and a libsodium cross-check covers the browser encryption.
- seat-refresh: [refreshing run 43206088999](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/43206088999) Codex 0.167.1 refreshes when the access token is about to expire, not by `last_refresh` age, so the seeded seat had only its access-token `exp` claim set an hour in the past (and `last_refresh` 30 days old) and was stored via the API at 11:03:14Z. Run 1 (check `131140812786`, replied) logged `golem seat: refreshed`, and the stored seat's `updated_at` moved to 11:08:56Z. The next two runs, [43206718988](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/43206718988) (check `131143483988`) and [43207333628](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/43207333628) (check `131145603414`), replied on the refreshed seat with `golem seat: unchanged`.
- seat-replace: [first run on the replaced seat 43206088999](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/43206088999) `router/tests/worker.mjs` registers the same provider twice through the page and asserts the second write replaces the same secret name with the new ciphertext (`replaced: true`); live, `SEAT_BUGABINGA__OPENAI_CODEX` created at 10:39:09Z was replaced at 11:03:14Z (metadata `updated_at` > `created_at`), and every later run used the replacement.
- seat-left-org: `router/tests/policy.rs` (`seat_holders_map_secret_names_to_members_and_report_people_who_left`, `dashboard_lists_sections_golems_disabled_and_seats_privately_only`) and the onboarding scenario in `router/tests/worker.mjs` render the private dashboard's Seats section from ops secret names matched to current members, listing an unmatched `SEAT_GONE_PERSON__OPENAI_CODEX` under "Seats of people who left the organization" and never showing non-seat secret names or values; public repositories list no seats.
- admin-page: [recorded live Firefox session](https://github.com/isp-insoft-gmbh/isp-golem-xiv/blob/0851629c8716f9cd32ecb117d67b8348c0722306/evidence/admin-page-20261117.json) Oliver completed GitHub sign-in as `bugabinga`; the deployed page populated Runs, Usage, Health, Seats and Repositories, and live pagination loaded a second repository and another runs page; screenshot inspected privately, with historical gaps and unknown expiry explicitly visible; this proves rendering, not complete Slice 4 acceptance.
- refused-not-member: [deployed refusal](https://github.com/isp-insoft-gmbh/isp-golem-xiv-test-mw126nzr-2665e70b/issues/1#issuecomment-6613046125) The same harness signed the recorded delivery as verified non-member `octocat`, observed the App's `not-member` reply, with zero matching runner runs.

## Acceptance

The live `mise run accept -- --slice 4 --keep` on deployed `87d2024` (trunk CI 45172765960, deploy 45172766042, `/health` exact) exited 0 with all 47 gates ok, covering every Slice 1 to 4 promise in `contract.nuon`; it ran 11 golem runs on ops `4078fa5` with runner v20 on 2026-11-23.

## Current runner

Runner v32 is pinned in ops `10a27ee` with Mise 2026.11.14.
See the [rollout evidence](#2026-12-07-ordinary-runner-v32-rollout) and [integrity record](evidence/native-v32-integrity-20261207.json).

### Earlier runner evidence

Runner v24 is pinned in ops `0caa920e` with Mise 2026.11.14; its [integrity record](evidence/native-v24-integrity-20261124.json) checks the asset against GitHub's digest, the sidecar and `SHA256SUMS` and finds the embedded image assertion for Mise 2026.11.14 once.
On it, a Claude Code canary on the Anthropic seat (ops run 45399130383) passed preparation, agent, verification and all five lifecycle markers, and replied with its nonce; on v23, the scheduled `security` golem (ops run 45297866550) published Toktrak pull request #175, and a Pi-on-Codex canary (ops run 45358172251) replied with its nonce.
The dated detail of these runs is in the log.

## Coverage

Two `ci` runs of commit `2ff1fa3` on different Blacksmith machines (run 45377744635, attempts 1 and 2) measured router 98.4%, runner 88.9% and xtask 46.7% line coverage, exactly `coverage.toml`.

## Log

New dated proofs go here, newest first.

### 2026-12-07: Ordinary runner v32 rollout

[#115](https://github.com/isp-insoft-gmbh/isp-golem-xiv/pull/115) passed hosted CI `47824535782` on reviewed head `dce44ff5f7283bbb1bd1e50f076e31e31b6179c9` and merged at `b0fc1833e3037f27d5fd4031e03e1a9ebf6ff5f5`.
Trunk CI `47825693484` and deploy `47825693682` passed on that exact source, and `/health` returned its SHA.
The [v32 integrity record](evidence/native-v32-integrity-20261207.json) ties release run `47828029080`, the tag, the asset, the digest, and the unchanged embedded Mise version to that source.

Private ops #52 changed only the URL and digest of the ordinary runner.
Exact reviewed head `25022612be401f0a29b1788a3534884dfc85db0d` passed CI `47829728942`; the merged tree at `10a27ee7c6c1489af877b1ab8b9ff73559e2ce97` matched that head.
The credential workflow blob `7685f1cc3063854827f821e13652ae3f83eff817` and its v30 pin were unchanged.
Ops trunk CI `47830622151` and image workflow `47830622174` passed on the exact new ops trunk SHA.
The image workflow verified the binary checksum, logged `golem image: built, cached` and saved its December cache key.
All five public mirror files were compared byte for byte with that ops tree; the credential workflow was not mirrored.

No-seat identity probe `47830729272` passed Docker and the immutable Actions identity on the exact ops commit, attempt one.
The credential job was skipped, and the probe log says no credential was requested.
Only the production environment variable `CREDENTIAL_WORKFLOW_SHA` changed; readback confirmed the full new ops SHA and unchanged seat mapping.
[Deploy attempt 2](https://github.com/isp-insoft-gmbh/isp-golem-xiv/actions/runs/47825693682/attempts/2) succeeded; `/health` matched the source, and Worker settings confirmed the exact new ops binding, seat mapping present, and no decryption key binding.
No golem run, profile release, live publication, or v32 cache load was exercised.

### 2026-12-07: Agent-written commit messages

`runner/src/tests.rs` feeds synthetic Claude, Codex and Pi result records through the writable result parser and host publication path to a GitHub HTTP fixture.
The fixture checks the exact Git commit message, including whitespace, optional body and trailers, and distinguishes the initial PR title from the commit text.
Missing, blank, oversized, unsafe and credential-bearing proposals block before Git requests and do not enter replies, check payloads or session excerpts.
The fixtures register synthetic refreshed and publication credentials after parsing; `runner/src/github_tests.rs` also covers a legacy PR update with no title edit and rejects spoofed titles and ownership markers quoted in report text.
The pinned native Linux gate used Cargo and rustc 1.99.1 and exited zero with advisories disabled under the unchanged-lockfile policy.
It passed 228 instrumented workspace tests, including the updated Codex schema test, with the three existing opt-in tests still ignored.
No provider or target repository was used.

### 2026-12-07: Compact Golems issue rollout

[#113](https://github.com/isp-insoft-gmbh/isp-golem-xiv/pull/113) merged at `0c1d4086542d566f28953926ef68bd9270a34375`; trunk CI `47809307889` and deploy `47809307932` passed, and `/health` returned that SHA.
The [v31 integrity record](evidence/native-v31-integrity-20261207.json) ties release run `47811543638` and the downloaded binary's digest to that source.

Private ops #51 changed only the ordinary pin in `.github/workflows/runner.yml`; exact PR head `67fd78fda18d0e3d32feac27dc2f2e8e61706ea4` passed CI `47813091442` and had no unresolved reviews.
The prior ops trunk matched the approved credential SHA `45ae46b2b2522cd48ed4a665e52f061ed48ea89c`.
The merged tree at `72093857fd4534685a217cb3575a519ea27f9ee5` matched the reviewed PR tree; the credential workflow blob `7685f1cc3063854827f821e13652ae3f83eff817` and its v30 pin were unchanged.
Ops trunk CI `47813686743` and image workflow `47813686871` passed on that exact SHA.
The image workflow verified the binary checksum, reported `golem image: built, cached` and saved the cache key for December 2026.
That proves cache warming, not a live v31 golem loading the cache.

Identity probe `47814171909` passed on the exact new ops trunk SHA, attempt 1; Docker and the immutable Actions identity passed, and the credential job was skipped.
The probe logged that no credential was requested.
Only the production GitHub variable `CREDENTIAL_WORKFLOW_SHA` was changed, from the old approved commit to the new ops trunk SHA; readback confirmed the SHA and unchanged seat mapping.
All five public ops mirror files were compared byte for byte with that ops tree; the credential workflow is not part of the mirror.
No target issue was edited and no seat was used; a live checkbox delivery, v31 run and credential release were not tested.

### 2026-12-07: Compact Golems issue local verification

The pinned Linux workspace test pass inside `cargo run --locked -p x -- ci` ran 226 tests with no failures, including 43 policy tests; the same three opt-in tests remained ignored.
The source snapshot was byte-compared with the working tree on WSL-native ext4.
The run confirmed Rust and Cargo 1.99.1, Clippy 0.1.99, LLVM 23.1.1 and cargo-llvm-cov 0.9.2.
Native and WASM Clippy passed with warnings denied after splitting the policy test without dropping its invalid-result cases, improving empty-list assertions, and shortening the runner's publication function.
[`router/tests/policy.rs`](router/tests/policy.rs) and its reviewed snapshots cover opened and updated PRs, blocked checks, absent or invalid destinations, literal purpose markup, private seat roster visibility, legacy audit migration and CRLF tick/reset.
The runner's HTTP-fixture tests cover real response fields (PR number plus target repo ID/name; confirmed check ID), reject cross-repository or missing metadata, and carry a confirmed partial publication through the dashboard PATCH without reusing its response URL.
`mise run test-worker` exited 0 with the built WASM Worker and real Miniflare SQLite coordinator under WSL, with GitHub mocked.
The Worker test migrates the same issue, carries a same-target link, rejects a cross-target marker, admits and resets exactly one CRLF human tick, and ignores migration and bot edits.
The credential workflow remains check-only; the Worker refuses a stale credential checkbox without creating a reservation or check.

Rendered the actual Rust snapshots with GitHub's open-source GFM engine via `cmarkgfm 2025.10.22` and inspected Chromium's local DOM and a mixed-fixture screenshot.
Before the literal-purpose fix, the focused fixture produced one nested list and dropped the leading hyphen from its visible text.
After the fix, the same task-list item held exactly one checkbox, zero nested lists, literal `- Review dependencies`, and `Last run`.
The mixed fixture had five task controls, none under Disabled, two native closed disclosures, and three primary links: opened PR, updated PR and blocked check.
This does not verify GitHub's live issue checkbox interaction or webhook fields.

The enforcing coverage gate passed: router 98.7% against 98.4%, runner 89.2% against 88.9%, xtask 50.8% against 46.6%.
The earlier runner measurements (88.5% on the working tree and 88.4% on clean base `310dd8f`) and `map_unwrap_or` lint failures used off-pin Rust 1.100.1, so they are not results for the pinned gate.
The earlier Windows LLVM profile merge lacked zlib support and yielded no coverage measurement.

With advisory checking enabled, the full local CI command exited 1 after successful coverage, packaging, Worker runtime and dependency source/license/ban checks.
Cargo Deny reported four advisories against the unchanged lockfile: RUSTSEC-2026-0620, RUSTSEC-2026-0602, RUSTSEC-2026-0649 and RUSTSEC-2026-0650.
The existing workflow enforces advisories on lockfile-changing pull requests and scheduled runs.
Remaining dependency-use, workflow, spelling, Markdown and Nu checks passed separately with the necessary Git context in the scratch copy.
No advisory ignores, contract changes, threshold changes, test exclusions, or workflow pin changes were added.
No live issue, deployment, release, or seat run was used.

### 2026-12-05: Credential workflow installation and pre-admission mapping

[Runner v30 integrity](evidence/native-v30-integrity-20261204.json) ties the pinned binary digest to release source `dec004635caadef3c1f7c7463cdca15ce0fcb104`.
Private ops #48 merged `a3c6a8b0d10feb85a5f954b351607eb3bd00017e` after exact PR-head CI `47456406379`; trunk CI `47456896614` passed.
The dispatch API returned run ID `47456990957` for the no-seat probe on that exact SHA, attempt 1.
The credential job was skipped; the identity probe failed, so that run does not prove the claimed identity.
Private ops #49 added fixed-stage diagnostics and merged `c41865e891469ab48d78da33fc63d7dfda78b2b5`; PR CI `47457223722` and trunk CI `47457612248` passed.
Fresh probe `47457672894`, attempt 1 on that exact SHA, passed Docker and signature checks, then failed at the name-only `sub` assertion; the credential job was skipped.
The runtime diagnostic printed the check name, not JWT data.
GitHub documents an immutable default subject for repositories created after 2026-07-15, and private ops was created in November 2026.
Private ops #50 requires the exact immutable subject and owner claim; PR CI `47457830645` passed on `986ce6cabfc553303083e2770abd29a2a335b409` and trunk CI `47458161161` passed on merge `45ae46b2b2522cd48ed4a665e52f061ed48ea89c`.
Fresh no-seat run `47458253326` on that exact merge SHA, attempt 1, passed both Docker and immutable Actions identity checks; the credential job was skipped.
The runtime success marker was observed without displaying any token or claim values.
The environment allowlisted exact `trunk` with no required reviewers; the repository branch was not protected and the environment secret listing was empty.
The built Router separately passed signed synthetic release for the exact immutable subject and refused legacy name-only subjects, wrong owner claims and wrong IDs in the subject without returning envelopes.
The full local `mise run test-worker` suite used a second synthetic repository admin and scheduled owner with an available Anthropic seat and valid grant, but no mapping in the credential workflow.
Neither request performed a seat lookup, created a check or reservation, or dispatched a workflow.
Production credential execution remains disabled.

### 2026-12-04: Credential rerun reconciliation review fix

The new [built-Worker regression](router/tests/worker.mjs) failed on `ea91f20`: the ready successor stayed queued after the latest credential attempt had completed.
`mise run test-worker` rebuilt the fixed Worker and passed the full workerd suite with both real Durable Objects and mocked GitHub responses.
Attempt two received no envelope, and reconciliation read exact attempt one through the read-only `/actions/runs/{id}/attempts/1` endpoint.
Missing, mismatched, nonterminal, ambiguous and failed API responses retained the reservation and left the check queued.
An earlier race fixture held the seat when a rerun became in-progress during the check write.
The strengthened fixture replaces terminal attempt two with terminal attempt three during the check write, with the same conclusion.
The row stayed bound and the successor did not dispatch until the next tick observed attempt three unchanged.
A temp copy of the built artifact with a terminal-only recheck failed at the expected assertion: the row became terminal when the test required it to stay bound.
The completed check reflected attempt one's success rather than the later attempt's failure.
No live Actions calls or seat runs were made.

### 2026-12-04: Credential delivery local verification

A fresh build plus `node tools/router-runtime-tests.mjs --credential-sandbox` under WSL used the built Worker, both real Durable Objects, signed synthetic GitHub Actions claims, and HTTP doubles.
Manual and authenticated scheduled cases shared the seat and golem reservation, used the dispatch response run ID, passed one sealed release each, and did not add Git tags or expose profile data in Actions inputs or the Git queue journal.
The stale-pin case showed configured but not ordinary-enabled, then refused before seat lookup or at coordinator dispatch after a pin change.
Wrong workflow, run, repository identity, attempt, audience and expiry were refused, as were stale target head, revoked grant, replacement of an approved value and replay.
A separate fresh build moved mocked ops `trunk` after dispatch with the signed workflow SHA and target head unchanged; release returned `403` with neither a profile envelope nor key.
Both synthetic releases then exercised the production container entrypoint under networkless Linux namespaces with a fake harness, a read-only workspace and disposable home.
The harness received the intended env and fixed prompt but no host key or OIDC variables; attempts to emit raw and transformed output produced no host bytes, and writing to the host workspace failed.
The namespace fixture is not a real GitHub Actions workflow or full agent Docker image test.

Native tests independently checked sealed-box authentication and repo/profile/revision binding, issuer URL fencing, the exact HTTP credential exchange with separate tokens, protocol discrimination, and read-only sandbox command assembly.
Seat-free destruction injections at both preparation and agent stages retained the private parent on unknown destruction and removed it on failures after confirmed destruction.
Pinned Rust 1.99.1 strict host and Wasm Clippy passed.
Fresh Linux coverage passed unchanged thresholds: router 98.6%, runner 89.1%, xtask 50.8%.
Deployment metadata and loopback HTTP tests passed; the metadata fixture uses distinct Worker and ops SHAs.
Actionlint passed on the staged workflow; zizmor reported `overprovisioned-secrets` for the dynamic seat lookup and no exception was added.
No live runner, credential, provisioning, release, queue action or seat run was used.

### 2026-12-04: Management rollout wiring

The loopback [deployment transport suite](tools/deploy-http-test.mjs) checked the four multipart modules and the fresh, Coordinator-only upgrade, already migrated and unknown-tag cases without contacting Cloudflare.
[Metadata tests](tools/deploy-test.nu) confirmed missing, invalid and configured public-key cases and unchanged private bindings.
The fresh built Worker suite used the profile namespace with no key for ordinary golems, and exercised management with an isolated synthetic key fixture.
The browser sealing fixture rejected the 32-byte low-order public key starting with `01`, and its adjacent valid-key fixture still matched libsodium ciphertext.
This does not prove rejection of every malformed key.

The local Linux CI task through runner and Worker packaging, workerd, and dependency bans, licenses and sources passed with the repository's Rust 1.99.1 pin.
Coverage was router 98.6%, runner 89.7%, xtask 50.8% with no threshold changes.
The explicitly enabled advisory scan failed on existing locked `curve25519-dalek` and `dryoc` advisories RUSTSEC-2026-0620 and RUSTSEC-2026-0621; neither dependencies nor advisory policy were changed.
Workflow actionlint and offline zizmor, cargo-machete, typos, rumdl and `tools/ci.nu` passed separately.
No production deployment, key provisioning, release, or seat run was attempted.

### 2026-12-04: Repository credential profile management

`mise run test-worker` rebuilt the Wasm Worker and ran [the Worker suite](router/tests/worker.mjs) in WSL workerd with a real local SQLite Durable Object and GitHub doubles.
It proved same-origin session and CSRF checks, current target-repository admin permission, and refusal when numeric actor ID matched but the returned membership or collaborator login differed.
It also exercised sealed upload, metadata-only responses, wrong repository and commit refusal, one winner for concurrent grants from the same revision, grant removal on rotation, explicit revoke and delete, stale replay after delete, and recreation without inherited grants.
The management flow produced no change to dispatch attempts, checks, Git tags, seat reads, or seat writes.
[The Chrome fixture](router/tests/admin-browser.mjs) exercised denied and allowed rendering, empty password input, grant affordance and mobile overflow.
Desktop dark and mobile light screenshots were visually inspected; this is rendering evidence only, not a browser mutation or live auth proof.
No credential dispatch, release, or sandbox injection is wired, so no end-to-end execution or leakage claim is made.

### 2026-12-04: Repository credential declaration guard

`mise run test-worker` rebuilt the local Wasm Worker and passed the workerd suites under WSL with GitHub and Actions doubles.
In [the dashboard fixture](router/tests/worker.mjs), the ordinary `hello` checkbox admitted a run; after its definition gained `credentials: [staging-read]`, the old checkbox was refused and reset without an increase in raw admission attempts or checks.
The same suite refused legacy and v2 mentions before seat metadata lookup, skipped the scheduled declaration, refused a previously selected schedule that changed to a credential declaration, and showed disabled status in `/admin` without the profile name.
`cargo test --locked --workspace` passed, including parser fail-closed cases, pinned v2 definition validation, dispatch parse refusal and legacy snapshot refusal before prompt construction.
Pinned source `e1ab298` rejects unknown frontmatter fields and runner JSON fields, and accepts only runner protocol versions 1 and 2; this is a source review, not a deployed downgrade test.
The initial Windows run used the local Rust 1.100.1 override and hit `map_unwrap_or` warnings on unchanged call sites; strict host and Wasm Clippy passed later with the actual repository pin, Rust 1.99.1.
The proof covers local artifacts only; no live older Worker, rollback, profile management, credential release or seat use was tested.

### 2026-12-03: Approved reply excerpts, local verification

- Runner fixtures keep typed report and blocked explanation text only after eligible target feedback and successful reply and check writes.
  Bot and unattended feedback, failed replies or check retries, known credentials added after parsing, and unsafe controls produce no excerpt.
  The UTF-8 test checks the 1,024-byte bound and guards text beyond the retained prefix.
  The locked runner binary suite reported 97 passed, 0 failed, 3 existing ignored; the suite and all-target runner Clippy with `-D warnings` both exited zero.
  The final clean Linux workspace coverage gate under Rust 1.99.1 exited zero: router 98.6%, runner 89.7%, xtask 46.6%.
- `mise run test-worker` exited zero; its edited Worker artifact suite round-trips the published excerpt through local D1 and denies nonterminal, oversized and control-bearing excerpts.
  Unauthorized reads return no session data, and the synthetic excerpt is absent from ops tags.
- The Chromium viewer displays literal HTML-shaped characters as text, with an explicit truncation notice.
  Inspected 390 px dark and 1120 px light renders.
- No DDL change, live service change, or provider-seat verification for this extension.

### 2026-12-03: Private session cache, local verification

- Linux Rust session cases `harness_projection_keeps_activity_and_omits_all_dynamic_fields`, `recorder_keeps_whole_lines_and_reserves_final_chunk_at_capacity`, and `killed_session_requires_removal_acknowledgment_before_any_upload` passed.
  The fake Docker runner still returns `KILLED` after exit 137, and a loopback receiver sees a signed start chunk followed by ordered, allowlisted events and a partial terminal chunk.
  Unconfirmed agent or verifier removal produces zero requests.
- The pinned Miniflare `5.20261103.0-beta` fixture handle inserted a synthetic D1 sentinel, and the bound Worker read it through its environment.
  The delivered Worker artifact suite with real local D1 and a GitHub double checks signed exact bind, denial before bind and after terminal transition, ordered gzip writes, corrupt oversized decoded chunks, fresh owner reads, expiry and oldest-first eviction.
  The edited fixture exited zero with both rows after the non-hourly tick and only fresh run `9002` after the hourly tick.
- Browser fixture in Chromium: inspected the session panel at 390 px dark and 1120 px light, including ordered labels and wrapped status without horizontal overflow.
  The test also checks on-demand loading, partial and truncated indicators, missing data and member denial.
- Deployment metadata and local HTTP suites check the actual binding JSON, database identity and schema preflight, without credentials or Cloudflare calls.
- WSL `cargo test --locked --workspace` and strict host Clippy exited zero, as did pinned Windows wasm Clippy and `mise run test-worker`.
  Pinned Linux coverage rebuilt the final runner and met router 98.4% and runner 88.9%; the workspace gate failed on xtask at 247/539 lines (45.8%), below its 46.6% ratchet.
  Clean Linux filesystem snapshots of HEAD and the feature ran the same workspace gate with pinned Rust 1.99.1 and separate fresh targets; both exited zero and reported 253/542 lines (46.6%) for the same sole file, `x/src/main.rs`.
  The feature snapshot measured router 98.6% and runner 89.7%; the original Windows-mounted WSL measurement still differs.
  The threshold, xtask source and tests were not changed.
- No deployment, release, real provider seat or acceptance run.
  Legacy read-only Claude v1 lacks a coordinator bind and is not recorded.
  Writable harness shapes were exercised with synthetic events, not live provider transcripts.

### 2026-12-03: v28 rollout

[Public Pages deployment](https://github.com/isp-insoft-gmbh/isp-golem-xiv/actions/runs/47108430088) served the authoring index as plain text with HTTP 200 and content matching the committed source.
[Release verification](evidence/native-v28-integrity-20261203.json) matched the v28 binary to all three checksum records for `f84d16b`; [ops PR #46](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/pull/46) pinned it after the router deployment.
No live acceptance suite or provider canary was run for this rollout.

### 2026-12-03: Golem authoring index and reserved definitions

The pre-fix Worker failed the validation regression for reserved Markdown, and the pre-fix native request parser admitted `copilot-instructions` when the test expected rejection.
The pinned Rust 1.99.1 Worker build, script tests, and WSL Workerd suite passed.
The fixture in [router/tests/worker.mjs](router/tests/worker.mjs) checked the three actual starter branch writes and the dashboard listing only `hello` after simulated merge.
It returned an existing starter PR without edits in both open and closed states.
It also checked ordinary and scheduled discovery with 20 golems plus `AGENTS.md`, the separate directory limit, reserved content not fetched, a persisted schedule selection safely skipped, and an admitted mention of lowercase `security` next to `SECURITY.md`.
Pinned Rust 1.99.1 workspace tests passed (193 tests, two existing ignores), including runner request acceptance for `security` and rejection for `copilot-instructions`.
Pinned host and Wasm Clippy passed with warnings denied.
The contract parsed and the local exact-set comparison distinguished the historical two paths from the approved three; this was not a live run of `accept.nu`.

`mise run book` built the Pages upload directory from real public release and CI inputs.
A loopback GET at `/isp-golem-xiv/llms.txt` returned 200 as `text/plain` with the exact source bytes.
Its four canonical absolute links resolved to the expected built chapters, and each public chapter URL returned 200.
The deployed index URL still returned an HTML 404; no Pages publication, router deployment, runner release, target PR, or seat run was performed.

### 2026-12-03: Blocked check diagnostic, local only

`runner/src/tests.rs` inspects outgoing check PATCH bodies for the same synthetic typed report under allowed, denied and failed feedback lookups, plus unsafe first lines and late credential redaction.
The authorized case failed before the fix; `cargo +1.99.1 test --locked --offline -p golem-runner` passed afterward (136 passed, 2 ignored).
No live, Docker agent, or seat validation was run.

### 2026-11-27: Grouped Queue and Repositories refinement

The rebuilt Worker passed `mise run test-worker`, including 119 SQLite coordinator scenarios; backend code and authorization are unchanged from the guarded Queue implementation.
The Chromium fixture checked reservations first, pending journal order despite different timestamps, exact cross-seat blocker navigation, filter and focus restoration, repository configuration and health groups, and starter action visibility.
Inspected 360 and 390 px narrow views and 1120 px desktop in light and dark, including keyboard scrolling and opening **Why?** with Space.
The exported local HTML demo reused production assets and synthetic fixture data; Chromium observed only the file navigation through simulated refusal, stale and confirmed release, and starter review and result.
No deployed or live behavior was checked.

### 2026-11-27: Operations, Repositories and guarded Queue controls

`mise run test-worker` rebuilt the Wasm artifact and passed the Workerd suites via WSL after the final coordinator owner and evidence rechecks.
The Worker tests hold repository mutations closed during authorized starter preview, verify the proposed base, body and files match creation, and deny nonowners, missing or mismatched identity, revoked roles and invalid origin or CSRF before forwarding queued operations.
The SQLite coordinator tests confirm exact pending cancellation with concurrent duplicate confirm refusal, no dispatch from reads or actions, a valid next candidate removed when `head_sha` is missing, and positive release with an immutable audit and one terminal journal transition.
Revocation at the coordinator recheck denied confirmation without a write; a rerun starting during audit publication returned 409 and kept the row bound despite the existing audit tag.
`router/tests/admin-browser.mjs` exercised the production page assets under CSP against a loopback API fixture in Chromium, including narrow keyboard focus from Skip to Manage seats to Operations, activated skip to main, filter preservation, stale and eligible release, unbound refusal, cancellation, starter preview and existing PR result, and no queue rows for a member.
Inspected Chromium at 390 px dark and 1120 px light; the preview and identifiers wrapped without horizontal overflow at 390 px.
This supersedes the standalone synthetic Queue prototype; browser fixtures validate UI behavior and Workerd fixtures validate server boundaries, not deployed behavior.
The pinned native workspace suite passed 193 tests with two existing ignores; the historical repair regression suite, Wasm Clippy, and stylesheet parsing also passed.
No historical repair digest or contract change, live queue access, deployment, remote mutation or seat spend.

### 2026-11-26: v27 seat fix rollout

[Release verification](evidence/native-v27-integrity-20261126.json) matched the v27 binary to all three checksum records for `fbe4b4f`.
The [coordinator deployment](https://github.com/isp-insoft-gmbh/isp-golem-xiv/actions/runs/45828787562) and `/health` confirmed that revision before [ops PR #45](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/pull/45) pinned the runner.
The rollout does not repair historical queue records or retry Claude.

### 2026-11-26: Unbound Anthropic dispatch

Read-only inspection of ops run `45518485114` found attempt-one workflow commit `0caa920e7ed5dfde6c9ef33e367379b8669d31e4` pinned to v24 (`63da39076c5852df50a0f208a4e297f246e4490e`), successful preparation, a failed native step, successful cleanup and no native admission or later lifecycle marker.
The two logged delivery/generation identities match the immutable request tag ref and authoritative journal row; the row is `dispatching` with no run or attempt.
The same-seat pending row points to the v26 canary check `139910273401` and has neither a dispatch intent nor a run.
The fatal `GitHub rejected request` does not identify the endpoint or status; both target token mint and target validation preceded bind at v24 and v26.
A loopback target metadata HTTP 403 reproduced the ordering defect before the fix.
The regression now uses the native token and target preflight against loopback HTTP 403s from either installation-token mint or target lookup (`runner/src/tests.rs`).
The coordinator suite exercises failed bound cleanup with the original target or a confirmed unavailable target, same-seat advancement, and retention on wrong generation, target/check mismatch, missing proof or uncertain GitHub responses (`router/tests/coordinator.mjs`).
The patch adds no path that can release historical unbound requests on deploy; the coordinator change only restricts existing bound reconciliation.
If a separately authorized repair released the historical seat, normal advancement would recheck the deleted canary target, privately block on confirmed 404 without dispatch, and could advance other eligible work.
Failures before the signed bind can run or be durably confirmed still fail closed.
No policy, repair profile or live queue state was changed.
The existing repair tool cannot authorize this case: v24 is not a reviewed profile, the target is outside the repair sandbox, and the available CLI logs have masked request JSON and `UNKNOWN STEP` framing.
Even for supported historical profiles, deploying changed coordinator source fails the tool's pinned deployment digest check; the local suite verifies rejection before any write (`tools/repair-unbound-test.mjs`).
Pinned Linux `mise run coverage` exited zero with fresh instrumented binaries and profiles in isolated WSL scratch: router 98.4%, runner 89.6%, xtask 46.6%.
Pinned Linux `mise run ci` also exited zero on Rust 1.99.1 / Clippy 0.1.99, including the Worker and coordinator suites; this does not replace GitHub's `ci` check on the exact PR head.

### 2026-11-26: v26 live harness canaries

Oliver amended the approval to allow the deployed v2 runner's writable workspace on a private disposable repository for a read-only fixture task with no published code changes.
Three manual requests were sent, exactly one per pairing, without event or schedule triggers and without retries.
The expected reply was stored only in the fixture, not in task instructions; the probe matched the entire App reply after accounting for its marker.

| Harness / seat provider | Observed run | Exact reply | Image cache load | Exact seat and harness, no fallback | Successful replied check | Repository unchanged | Result |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Codex / OpenAI Codex | [45820273770](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/45820273770) | Pass | Pass | Pass | Pass | Pass | Pass |
| Pi / OpenAI Codex | [45820579216](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/45820579216) | Pass | Pass | Pass | Pass | Pass | Pass |
| Claude Code / Anthropic | No matching run observed | Inconclusive | Inconclusive | Inconclusive | Inconclusive | Baseline still intact at inspection; post-run inconclusive | Inconclusive |

Both observed runs completed successfully on attempt 1 at ops pin `43d5c51`; the full post-run probe found one cache-load marker per run and the intended `bugabinga` seat/provider and harness in each run-linked check.
At the final probe the disposable repository still had only the original trunk ref at its original SHA, no tags and no pull requests.
This proves no published changes in those refs, not a read-only mount or absence of transient local writes.
Claude's [check 139910273401](https://github.com/isp-insoft-gmbh/isp-golem-xiv-test-v26-466d935ea5f8/runs/139910273401) was queued with no conclusion or App reply at the final probe; the link may no longer resolve after cleanup.
No execution or terminal outcome is established for Claude.

Public trunk `e14b46f76122c9cc916787467c30cf11aa517c99` passed [CI](https://github.com/isp-insoft-gmbh/isp-golem-xiv/actions/runs/45811994875) and [deploy](https://github.com/isp-insoft-gmbh/isp-golem-xiv/actions/runs/45811994711); [/health](https://isp-golem-xiv.isp-insoft-gmbh.workers.dev/health) returned the same SHA.
Ops [CI](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/45809883444) and [image build](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/45809883622) passed at the v26 pin.
Only the task-created repo (ID `1473132976`) was deleted: HTTP 204, then 404 by both name and numeric ID with authenticated org membership and private-repo controls still returning 200.

### 2026-11-26: Handbook and v26 release

[Pages deployment](https://github.com/isp-insoft-gmbh/isp-golem-xiv/actions/runs/45805227150) published the guide, release notes and CI report; each returned HTTP 200.
[Integrity record](evidence/native-v26-integrity-20261126.json) ties the binary to `c1cfc66`; [ops PR #44](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/pull/44) pins the verified digest.
Oliver approved three read-only canaries: Codex/OpenAI, Claude Code/Anthropic and Pi/OpenAI, one each with no retries.
Each must load the cached image, use the intended seat and harness without fallback, return the fixture contents exactly, complete its check successfully and leave repository contents unchanged.

### 2026-11-26: Local mdBook preview

Mise built the book on Windows with mdBook 0.5.4, the published v25 release notes, and Linux line coverage from [trunk CI run 45789314401, attempt 1](https://github.com/isp-insoft-gmbh/isp-golem-xiv/actions/runs/45789314401/attempts/1): router 98.4%, runner 88.9%, xtask 46.6%.
An offline URL-resolution audit used the `/isp-golem-xiv/` prefix and found no broken local references across 11 output HTML pages, including 51 HTML fragment targets.
The external check returned HTTP 200 for 19 GitHub URLs and GitHub sign-in redirects for Seats and the organization dashboard; authenticated flows were not exercised.
The reports chapter was inspected in headless Chrome.
The focused router documentation test passed both cases in WSL and requires a parseable example from the book.
The Pages workflow passed actionlint and an offline zizmor audit; it was not run.

### 2026-11-26: Captured App webhook parser fixtures

Captured four original deliveries on 2026-11-26 UTC through GitHub's App webhook delivery list and detail GET endpoints, authenticated as the existing App.
No acceptance repository was found in the bounded metadata search; the four detail reads were verified as belonging to public organization repositories.
The capture verified event and action against the listing and compared the parser-relevant projections before and after scrubbing in memory:

| Delivery | Preserved and tested |
| --- | --- |
| `push` | No action field or thread object; the decoded event matches the bare trigger only. |
| `pull_request.opened` | PR number at `pull_request.number`, no `issue` object and exact action matching. |
| `issue_comment.created` | Bot sender and matching comment author, issue number and comment ID, non-command body decoded as event context. |
| `issues.edited` | Bot dashboard edit with string bodies at `issue.body` and `changes.body.from`; the parser extracts current and prior values separately. |

Only allowlisted payload fields were written to [fixtures/webhooks](router/tests/fixtures/webhooks); review confirmed that IDs, logins, repository names and free text are synthetic.
Raw responses stayed in memory and were not sent to the model.
No headers, URLs, source IDs or raw bodies were retained.
Dashboard text distinguishes the two fields with synthetic placeholders; this does not claim a real checkbox transition.
These samples do not cover a human mention or `pull_request_review`; the existing synthetic tests still cover positive mention and dashboard routing.
On pinned Rust 1.99.1, local workspace tests passed (190 passed, two existing ignores), including all four capture-backed cases; router Clippy passed with warnings denied.
No replay, external write, seat run or deployment verification was performed.

### 2026-11-25: Semantic snapshots and bounded properties

Reviewed 12 `insta` baselines in `router/tests/snapshots/` and `runner/src/snapshots/` against the reply markers, remedies, check attribution and repository dashboard sections in `contract.nuon` and `SPEC.md`.
The policy tests still check public dashboard privacy separately; the runner tests still check that a fallback matches the pinned golem definition.
`router/tests/properties.rs` exercises five properties with 96 cases each: mention authority and exact context, UTF-8 byte limits, frontmatter duration and duplicate keys, seat discovery and alias rejection, and the GitHub login length boundary.
With Rust 1.99.1 and `INSTA_UPDATE=no`, Windows workspace tests exited 0 with 186 passed and two existing ignores; a second run verified all 12 snapshot hashes unchanged.
Linux coverage met the unchanged ratchet: router 98.4%, runner 88.9%, xtask 46.6%.
Pinned Linux CI passed formatting, host and wasm Clippy, coverage, script tests, local packaging, workerd and dependency checks, then stopped at `actionlint` because the temporary source copy lacked Git metadata.
`actionlint` and the remaining repository checks passed separately in the working checkout.
This is local evidence, not a captured App delivery, GitHub rendering check or live run.

### 2026-11-25: Target Mise minimum, local runner proof

`runner/src/target_mise/tests.rs` uses a deterministic newer release fixture to check version selection, fixed asset names, checksum-before-extraction, size and deadline limits, and failure without staging.
The pinned official Mise 2026.11.14 Linux x64 archive matched its published checksum, and `mise config ls --json` ignored both the bare `.toml` fragment and an uppercase `.TOML` fragment in an isolated workspace.
On Linux Docker Engine 29.10.0 with crun, `verified_target_mise_is_available_to_every_run_container` used the unchanged sandbox create flags and a seat-free image with the production entrypoint.
Preparation and verification exited 0, and `mise --version` printed `fixture-mise` inside verification even with another `mise` in the target tool path.
The test also checks the read-only executable mount in read-only agent, preparation and writable agent/verifier container commands.
The existing agent-container task now runs this check against the full agent image in CI; the local proof used the pinned Node base and production entrypoint, not a full image build or a deployed run.
With Rust 1.99.1 on Linux, Clippy passed with `-D warnings`, the runner suite passed 142 tests with three existing ignores, and LLVM reported 88.95% runner line coverage against the 88.9% floor.

### 2026-11-25: Detect child memory kills

[Blacksmith probe 45610209551](https://github.com/isp-insoft-gmbh/isp-golem-xiv/actions/runs/45610209551) observed 160 child kills at the memory limit.
The kernel counter recorded all 160; Docker inspection and events missed 30.
[Real-Docker CI](https://github.com/isp-insoft-gmbh/isp-golem-xiv/actions/runs/45616492400) reported ten of ten child kills with the patched image, including one Docker missed.
[Release integrity](evidence/native-v25-integrity-20261125.json) ties v25 to `b817366`; [ops PR #43](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/pull/43) pinned its verified digest.

### 2026-12-04 Session cache rollout

[Worker deploy](https://github.com/isp-insoft-gmbh/isp-golem-xiv/actions/runs/47295518617) passed after granting the CI token D1 Read; `/health` matched `e1ab298`.
[Verified v29](evidence/native-v29-integrity-20261204.json) is pinned by [ops PR #47](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/pull/47).
[Image warmup](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/47314275162) logged `golem image: built, cached`.
No seat run was started to verify recording.

## 2026-12-14: Cloudflare Free baseline

Cloudflare account GraphQL, UTC Dec 11: `durableObjectsPeriodicGroups` reported 101,396 rows written, 4 read and 2,303 GB-s for the coordinator; no other namespace appeared.
`durableObjectsInvocationsAdaptiveGroups` reported 1,891 requests and 446 errors; SQL storage peaked at 28,672 bytes.
On Dec 12/13 writes were 48,837/47,589 and duration was 2,399/2,419 GB-s, over 18% of the [13,000 GB-s daily allowance](https://developers.cloudflare.com/durable-objects/platform/pricing/).
`workersInvocationsAdaptive` reported 9,774 router invocations on Dec 11 (8,334 fetch, 1,440 cron), p99 CPU 47.6 ms, zero reported invocation errors; totals were 5,120 and 5,495 on Dec 12 and 13.
The [Workers Free limits](https://developers.cloudflare.com/workers/platform/pricing/) are 100,000 requests/day and 10 ms CPU per invocation; percentiles are diagnostic, not daily CPU consumption.
D1 analytics and storage for the session DB showed 68 rows read, 12 written and 36,864 bytes peak against [5M reads/day, 100k writes/day and 5 GB storage](https://developers.cloudflare.com/d1/platform/pricing/).
On Dec 14 the authoritative queue had one dispatching, six pending and one terminal record; the preceding days are not verified idle days.

The 32-row SQLite fixture spans ten synthetic repository resources: refreshing an unchanged projection formerly mutated 64 rows, now zero on warm and cold objects; a transition or retirement changes one.
A blocked seat previously polled Actions from `advance`; now only dispatch-eligible work pays for that legacy-run check.
These are local counters, not billed savings or a whole-system ten-repository load test.
After rollout compare hourly `sum.rowsWritten` and `sum.duration`, then seven complete UTC days by namespace, script and database against the shared-account budget.
Correlate with completed runs, webhook volume and queue occupancy before estimating marginal cost; investigate sustained DO duration and fetch traffic before onboarding broadly.

## 2026-12-14: Coordinator maintenance and event fanout

Baseline on [deployed #117](https://github.com/isp-insoft-gmbh/isp-golem-xiv/actions/runs/49259836407): [Toktrak canary](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/49278954320) replied in 114 seconds.
Its terminal row stayed after the audit, with no retirement receipt until another admission.
The [Toktrak documentation run](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/49280814619) bound and reached a terminal audit but stopped before agent execution: `existing branch has no ownership proof`.
No branch was changed or guard bypassed to make the experiment pass.
For a successful non-canary comparison, the [earlier performance run](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/48908689714) completed on Dec 12, before the projection fix.

| UTC window (exclusive end) | Coordinator row writes | GB-s | Subrequests |
| --- | ---: | ---: | ---: |
| Dec 14 11:41–11:46, before canary | 0 | 7.45 | 42 |
| Dec 14 11:46–11:49, canary | 7 | 8.80 | 49 |
| Dec 14 11:52–11:57, before documentation | 0 | 7.65 | 48 |
| Dec 14 11:57–11:59, blocked documentation | 7 | 7.24 | 47 |
| Dec 14 11:59–12:01, after documentation | 0 | 3.40 | 23 |
| Dec 12 00:46–00:50, before performance | 432 | 8.78 | 78 |
| Dec 12 00:50–00:54, performance | 405 | 11.92 | 85 |
| Dec 12 00:54–00:58, after performance | 120 | 6.94 | 60 |

These are namespace totals during each window, not per-run charges or measurements of the new maintenance code.
On Dec 13 the Worker recorded 4,061 fetch and 1,434 cron invocations with zero invocation errors; median CPU was 1.73 ms for fetch and 13.57 ms for cron.
The D1 session cache recorded just 75 rows read and 12 written that day; hourly indexed expiration and retention stay unchanged.

Local `mise run test-worker` passed all 120 coordinator scenarios and the built Worker suites.
A full 32-run queue across ten repositories and three seats drained across a restart with one dispatch, audit and retirement receipt per request, within 45 upstream calls per operation.
A matching signed comment event now reaches admission without an extra maintenance tick when the journal exists.
The empty-journal alarm test went from two re-arms to zero; uncertain reads still schedule recovery, and active ticks arm it before reconciliation.
The response test exercises the 512 KiB ceiling, split UTF-8, slow-body abort and deadline cleanup after success or failure.
After deployment compare matched windows for a canary and an ownership-valid non-canary, plus seven UTC daily totals; an empty synthetic queue is not evidence that production is idle.

## 2026-12-14: Production coordinator maintenance

[Trunk CI](https://github.com/isp-insoft-gmbh/isp-golem-xiv/actions/runs/49303411821), [deploy](https://github.com/isp-insoft-gmbh/isp-golem-xiv/actions/runs/49303411911) and `/health` matched `6eabf07c3c734af9bb30108fa66501c2c561a6cb`.
The prior documentation terminal row acquired a retirement receipt before the first new admission.
The [canary](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/49307029181) replied in 106 seconds and retired before the perf trigger.
The [perf run](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/runs/49309093925) passed branch ownership preflight against [Toktrak #196](https://github.com/isp-insoft-gmbh/toktrak/pull/196), bound, then reported `blocked` because its existing host discovery conflicted with sandbox access restrictions.
Its audit records 141 seconds; both runs have blob retirement receipts and neither remains in the queue.
The remaining journal held one dispatching and six pending requests; quiet means no new test run, not an empty queue.

| UTC window (exclusive end) | Coordinator row writes | GB-s | Subrequests |
| --- | ---: | ---: | ---: |
| 14:05–14:10, pre-deploy | 0 | 7.33 | 36 |
| 14:12–14:17, after deploy and before canary | 1 | 0.94 | 22 |
| 14:17–14:20, canary execution | 6 | 2.37 | 36 |
| 14:22–14:27, quiet after canary retirement | 0 | 0.40 | 14 |
| 14:27–14:31, perf execution (blocked) | 6 | 3.22 | 45 |
| 14:32–14:37, quiet after perf retirement | 0 | 0.34 | 12 |

These are account analytics filtered to the coordinator namespace, not per-run billing or an isolated benchmark.
In the 15 minutes from 14:12, Worker analytics reported 77 fetch and 15 cron invocations with zero invocation errors; median cron CPU was 25.35 ms.
D1 reported 14 rows read and eight written in the same interval.
The samples verify reduced coordinator duration and maintenance retirement, not a successful perf benchmark, a Worker CPU improvement or compliance with the daily budget.
Compare seven complete post-deploy UTC days starting Dec 15 against the shared-account targets.

## 2026-12-14: Cron CPU baseline and quiet tick regression

Cloudflare `workersInvocationsAdaptive`, `scriptName=isp-golem-xiv`, `eventType=cron`, 15:00–15:30 UTC (exclusive end): 30 requests, zero invocation errors, 300 subrequests, CPU p50 21.97 ms and p99 54.81 ms.
The live scheduler had 36 completed repository IDs; 90 of the latest 100 `golem-state` commits were scheduler advances.
This does not mean 90 commits were safe to discard: the cursor covers installation changes and restarts.

Ten quiet ticks in the built Worker fixture read the event index 20 times before the change and ten times afterwards.
Source-ref discovery still runs on every eligible tick; finding new work or a nonempty index takes the fresh-read path.
Installation discovery now decodes only the one repository identity it needs rather than cloning a JSON tree of unused metadata.
An oversized page, zero repository ID or missing name cannot advance the durable cursor; the fixture still finds a repository added after convergence.
`mise run test-worker` passed, including signed events, fairness and restart recovery, the real scheduled handler and all 120 coordinator scenarios.
Compare a full quiet half hour after rollout against the baseline before attributing any change in CPU time; subrequests avoided in a fixture are not billed CPU measurements.
