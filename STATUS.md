# Status

## Fixed golem branch names (2026-12-14)

Close-event cleanup deployed from #121; trunk CI, deploy logs and `/health` matched `073dcdb`.
The Worker and Git fixtures verified cleanup, including preservation of a concurrent commit; deletion from an actual hosted PR close has not yet been observed.
The existing Toktrak documentation branch was inspected, not changed; there is no historical sweep.
See [cleanup evidence](EVIDENCE.md#2026-12-14-fixed-name-branch-cleanup).

## Cloudflare Free budget (2026-12-14)

The coordinator exhausted the shared DO write quota on Dec 11; DO duration also exceeded the busy-day target on Dec 11–13.
The projection change deployed from #117; the live Toktrak canary used seven coordinator row writes over its three-minute window.
Coordinator maintenance deployed from #118: five-minute quiet windows used 0.34–0.40 GB-s versus 7.33 before deploy, despite seven other retained requests.
The canary replied and retired; the perf run bound and retired but its host discovery was blocked by sandbox access restrictions.
[Production verification](EVIDENCE.md#2026-12-14-production-coordinator-maintenance) covers these samples, not seven complete UTC days.
See [baseline and follow-up](EVIDENCE.md#2026-12-14-cloudflare-free-baseline).

Current state for whoever continues; decisions are in [DECISIONS.md](DECISIONS.md), proofs in [EVIDENCE.md](EVIDENCE.md), history in git and [history/](history/).

## Where things stand (2026-12-07)

- **All four slices accepted**; the last full run passed 47 of 47 gates on 2026-11-23 ([EVIDENCE.md](EVIDENCE.md#acceptance)).
- **Live:** router deployed from `trunk` (check `/health`); ordinary runner v32 (Mise 2026.11.14) pinned at ops `10a27ee`; all CI and golem jobs run on Blacksmith runners.
- **Toktrak** runs Markdown-only golems on its OpenAI Codex and Anthropic seats; its bug, performance and security golems opened pull requests #164, #165 and #175, all merged.
  On v24 a Claude Code canary on the Anthropic seat passed its full lifecycle; the documentation and refactor golems have not yet run on a current runner.
- **Docs:** README, developer onboarding in [CONTRIBUTING.md](CONTRIBUTING.md), the introductory Confluence page [isp-golem-xiv: Golems für unsere GitHub-Repositories](https://isp-insoft.atlassian.net/wiki/spaces/RD/pages/2279178242) and its child [isp-golem-xiv: Einstieg für Entwickler](https://isp-insoft.atlassian.net/wiki/spaces/RD/pages/2277376047) are current; the current line coverage ratchet holds router 98.4%, runner 88.9%, xtask 46.6%.

## Agent-written commit messages (2026-12-07)

The ordinary runner takes the entire commit message from the writable harness result, with repository guidance rather than a fixed style.
[Synthetic fixture evidence](EVIDENCE.md#2026-12-07-agent-written-commit-messages) covers publication and refusals.
[Rollout evidence](EVIDENCE.md#2026-12-07-ordinary-runner-v32-rollout) covers the verified release, exact ops pin, image cache warming and deployed credential workflow binding.
No seat-backed run has verified publication or a cache load on v32.

## Compact Golems issue (2026-12-07)

The compact dashboard router deployed from [#113](https://github.com/isp-insoft-gmbh/isp-golem-xiv/pull/113).
The private ops pin for the ordinary runner is v31; trunk CI and image cache warming succeeded on the same ops commit.
An existing pinned issue adopts the layout on its next normal repository-upkeep push; the rollout does not rewrite issues proactively.
The next seat-backed run still needs to demonstrate a v31 cache load and a real dashboard result update.
The pinned issue keeps a compact run list, separates trigger and last-run details, and links only known same-repository destinations.
The real local Worker suites, Rust tests, strict Clippy and coverage passed on WSL-native Rust 1.99.1; local GFM DOM inspection passed.
Coverage measured router 98.7%, runner 89.2% and xtask 50.8%, all above the unchanged floors.
The full local CI command stopped only at advisory checking enabled against the unchanged lockfile; subsequent static checks passed separately.
See [local evidence](EVIDENCE.md#2026-12-07-compact-golems-issue-local-verification) and the [rollout order](OPERATIONS.md#release-and-verify), including the credential lane's exact ops-trunk pin.

## Repository credential profiles

Management is deployed via #109 from `31bd5ac`.
PR #110 merged at `dec0046` and the separate credential workflow pins verified runner v30.
Credential execution is enabled for the mapped nonrefreshing Anthropic seat on eligible manual and scheduled runs.
Private ops #48 installed the separate workflow, #49 exposed a subject mismatch, and #50 corrected it at `45ae46b2`.
Fresh no-seat run `47458253326` passed the exact immutable identity and Docker checks; the credential job was skipped.
Only exact `trunk` can enter the credential environment; ops `trunk` itself is not protected, and no required reviewer is configured.
[Activation deploy](https://github.com/isp-insoft-gmbh/isp-golem-xiv/actions/runs/47459314936/attempts/2) passed; `/health` matched `7ff5ebaf`, and live Worker settings matched the expected workflow pin and seat mapping without the decryption key.
The v31 ordinary pin did not change the credential workflow or its v30 pin.
The v32 ordinary pin again left the credential workflow and its v30 pin unchanged.
Fresh no-seat identity probe `47830729272` passed on ops `10a27ee` with the credential job skipped; the production Worker binds that exact ops SHA.
The GitHub production seat mapping was unchanged; the deployed Worker had the seat-mapping binding.
No live seat run or real profile release was used to verify activation or the pin update.
The public workflow template omits the private seat mapping.
See [trust boundary](DECISIONS.md#2026-12-04-repository-credential-profile-trust-boundary), [execution rollout](OPERATIONS.md#credential-execution-rollout) and [local evidence](EVIDENCE.md#2026-12-04-credential-delivery-local-verification).

## Before 1.0

Oliver decided that 1.0 is the next `v<n>` release after these land, each as its own pull request:

1. Golems follow the target's Mise: merged in #95 and released in v26.
2. Done in v25: detect child memory kills from the kernel counter, with Docker inspection as fallback.
3. `insta` snapshots and `proptest` parser and seat-name checks: merged in #96.
4. Parser tests for four scrubbed App deliveries: merged in #97 ([EVIDENCE.md](EVIDENCE.md#2026-11-26-captured-app-webhook-parser-fixtures)).
5. The [public handbook](https://isp-insoft-gmbh.github.io/isp-golem-xiv/) serves the guide, release notes, and CI report.

v26 is the 1.0 milestone release; Codex/OpenAI and Pi/OpenAI passed live fixture canaries in approved writable disposable workspaces.
Claude Code/Anthropic remains inconclusive: its check was queued with no matching run or reply observed before verified test-repository cleanup ([EVIDENCE.md](EVIDENCE.md#2026-11-26-v26-live-harness-canaries)).

## Golem authoring (2026-12-03)

New starter PRs include `.golems/AGENTS.md` pointing to the [published authoring index](https://isp-insoft-gmbh.github.io/isp-golem-xiv/llms.txt); discovery and runner validation exclude reserved documentation filenames.
Existing starter PRs are not changed; `security.md` remains a valid golem filename.
[Fixture verification](EVIDENCE.md#2026-12-03-golem-authoring-index-and-reserved-definitions) passed; Pages serves the plain-text index.
Live acceptance for the new starter set is pending approval.

## Session cache (2026-12-03)

D1 schema applied, Worker deployed, runner v29 pinned and image cached for new eligible runs.
No production session readback was exercised during rollout.
It covers bound protocol v2 Claude Code, Codex and Pi runs only; legacy read-only Claude v1 is excluded.
Run detail can include an already-published typed reply excerpt alongside activity; no additional migration is needed for the excerpt.
See [rollout order](OPERATIONS.md#roll-out-the-session-cache) and [local evidence](EVIDENCE.md#2026-12-03-private-session-cache-local-verification).

## Open gaps

- Runner v28 includes eligible blocked explanations in target checks; live behavior is not yet verified by a run.
- The admin UI separates Operations and Repositories, with an owner-only Queue, exact pending cancellation, and Verify and release for already bound runs with terminal proof and a verified check or audit.
  Queue is grouped by paying seat with exact cross-seat blocker references; Repositories separates configuration from definition health.
  The historical unbound reservation is unchanged and is not eligible for this action.
- Runner v27 records each new v2 job before checking target access; the historical blockage requires separate repair.
  The older unbound Anthropic dispatch and the queued v26 Claude request are unchanged; historical repair needs a separate decision ([EVIDENCE.md](EVIDENCE.md#2026-11-26-unbound-anthropic-dispatch)).
- No warning before a seat's sign-in expires: expiry and refresh state are not recorded anywhere the router can read.
- `golem-delivery` tags in ops grow without bound; retention is a later product decision.
- The golem frontmatter field `runner` is accepted but not honoured: every golem runs on the ops label `blacksmith-2vcpu-ubuntu-2404`.
- Organization-wide container caching on Blacksmith is a recorded open risk.
- The runner still accepts request version 1, which the router no longer sends.
