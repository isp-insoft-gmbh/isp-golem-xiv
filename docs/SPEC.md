# isp-golem-xiv

This document states what the product does and why; how it is built is left to the implementation.
Names, markers, limits, and provider ids are defined once in [contract.nuon](../contract.nuon).

## Overview

`isp-golem-xiv` runs golems for every repository of `isp-insoft-gmbh`.
A golem is one Markdown file in a repository's `.golems/` directory.
It says when it wakes up and what it does.
Golems work unattended and leave a pull request or a comment for a human to judge.
Golems never merge, approve, or request changes.

Principles:

- **GitHub Actions is the compute.** Golems run as jobs in the ops repository, with the target's toolchain from its `mise` description.
- **People pay with their own subscriptions.** Every run is charged to exactly one person's seat; seats are never shared or pooled.
- **Golems are code.** Definitions live in the repository they act on and are reviewed like any other change.
- **GitHub is the interface.** People meet golems only in pull requests, issues, and comments.
- **Everything is visible.** Every run says who triggered it, whose seat paid, and what it used.

## Non-goals

- Running agents outside GitHub Actions.
- Holding credentials anywhere but encrypted in the ops repository.
- Catch-up of missed schedules.
- Forges other than GitHub.
- API keys; only subscription sign-ins are supported.

## Architecture

```mermaid
flowchart LR
  subgraph Target["target repository"]
    Def[".golems/"]
    Out["pull request / comment"]
  end
  App["GitHub App isp-golem-xiv"]
  Router["router on Cloudflare Workers"]
  Code["isp-golem-xiv (public): code and releases"]
  subgraph Ops["isp-golem-xiv-ops (private)"]
    Runner["runner on GitHub Actions"]
    Seats["seats"]
  end
  Code -- release --> Runner
  Target -- events --> App --> Router
  Router -- schedule --> Router
  Router -- "dispatch one run" --> Runner
  Seats --> Runner
  Runner -- "as isp-golem-xiv" --> Out
```

| Part | Does |
|---|---|
| GitHub App `isp-golem-xiv` | the identity everything acts under; delivers events |
| router | decides whether and how a golem runs, dispatches it, answers people |
| runner | runs exactly one golem in one job and publishes the result |
| code repository `isp-golem-xiv` | public, MIT-licensed source of router and runner, with tests and releases |
| ops repository `isp-golem-xiv-ops` | private; runs released runners, holds the seats, and keeps every golem run's logs, because logs contain target code |
| target repository | holds `.golems/` and its toolchain description |

Decisions:

- Router and runner are written in Rust.
- The router runs on Cloudflare Workers Free and keeps only data it can rebuild from the repositories.
- The runner is a single generic workflow; everything golem-specific arrives as parameters.
- Target repositories describe their toolchain with `mise`; golems do not install tools themselves.

## The `.golems/` interface

An installed organization repository with a `.golems/` directory is enabled.
No repository allowlist, rollout topic, or activation flag is required.
`.golems/_golems.md` holds optional house rules that apply to every golem of the repository.
House rules contain only what applies to golems and not to humans, because harnesses already load the repository's own instructions.

Each `.golems/<name>.md` has frontmatter followed by the task in plain prose.
Names are 1 to 64 lowercase ASCII letters, digits, hyphens, or underscores, with the literal lowercase `.md` extension.
Discovery ignores the following exact, case-sensitive filenames before counting definitions or reading their content: `_golems.md`, `AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `README.md`, `CONTRIBUTING.md`, `CHANGELOG.md`, `CODE_OF_CONDUCT.md`, `SECURITY.md`, `LICENSE.md`, `SUPPORT.md`, and `copilot-instructions.md`.
Those files cannot be invoked as golems or fail definition validation.
Lowercase `security.md`, `readme.md`, `agents.md`, and similar valid names remain definitions; mixed-case variants such as `Security.md` remain invalid, not aliases.
Rename a former `copilot-instructions` golem and update its invocations to keep using it.
The [authoring guide](https://isp-insoft-gmbh.github.io/isp-golem-xiv/write.html) explains how to write and validate a definition.

| Field | Meaning |
|---|---|
| `triggers` | GitHub events the golem reacts to, as `<event>` or `<event>.<action>`, e.g. `issues.opened` |
| `schedule` | days on which it runs, in UTC, e.g. `daily` or `[mon, thu]`; the router picks the hour |
| `owner` | person whose seat pays when no person triggered the run; required with `triggers` or `schedule` |
| `harness` | preferred harness: `claude`, `pi`, or `codex` |
| `model`, `effort`, `provider` | preferred model settings |
| `branch` | branch the golem owns and continues across runs; default `golems/<name>` |
| `timeout` | wall-clock budget for toolchain preparation and the agent, e.g. `30m`; default `30m`, at most `5h` |
| `verify` | command that must pass before anything is published; it has its own 20-minute budget after `timeout` |
| `image` | optional, defaults to `standard`; other images are rejected |

A golem with neither `triggers` nor `schedule` runs only when a person asks for it.
A golem with invalid frontmatter is disabled and reported; the rest keep working.
The names `stop`, `seat`, and `help` are reserved and invalid as golem names.

The ops workflow selects the machine, not the repository.
Remove the old `runner` field; it never selected a machine.
The standard image provides Ubuntu 24.04, Node, Python, build tools, Mise, headless Chromium, Playwright and `agent-browser`.
It is not a copy of the GitHub-hosted runner image.
For browser tasks use `agent-browser` or Node’s `require('/opt/golem/browser/node_modules/playwright')`.
Capture screenshots in temporary storage and report observations; local files are not uploaded automatically.

A golem keeps its branch name across work cycles.
With an open PR, scheduled runs get its title and description and should continue only that change or report no change.
Updates land as commits with a PR comment, leaving the original description and human edits intact.
Closing or merging its marked PR ends the cycle; the router may retire the branch at that exact commit so the next run starts from the default branch.
The agent does not manage branch cleanup.

## Triggers

| Trigger | Starts when |
|---|---|
| mention | a person comments `@isp-golem-xiv <golem> [instructions]` on an issue or pull request |
| dashboard | a person ticks the golem's run box in the dashboard issue |
| event | a GitHub event matches the golem's `triggers` |
| schedule | the golem's day comes; once per day |

Only a comment whose first line starts with `@isp-golem-xiv` is a command; mentions further down are text.
Events caused by `isp-golem-xiv` itself never trigger golems.
Two runs of the same golem in the same repository never overlap.
A run that has to wait for another one waits; it is never dropped or cancelled.

## Seats

A seat is one person's subscription at one provider.
Seats make cost and audit attributable to a person and a provider.

### Who pays

| Run started by | Seat holder |
|---|---|
| an organization member: mention or dashboard | that person; without a seat the run is refused |
| an event caused by an organization member | that person if they have a seat, otherwise the golem's `owner` |
| a schedule, a bot, or CI | the golem's `owner` |
| anyone else | nobody; the run does not start |

Only organization members can be seat holders.
A golem's `owner` agrees to pay for its unattended runs by being named.
Runs on the same seat never overlap, because rotating sign-ins would invalidate each other.

### Which seat and model

The golem's harness, model, and provider are preferences.
Nobody needs a seat at every provider.

1. If the seat holder has a seat at the golem's provider and the golem's harness works with it, the run uses the golem's harness and model.
2. If the harness does not work with that provider, the run keeps that seat and uses `pi` with its default model.
3. Without a seat at the golem's provider, the run uses the seat holder's preferred seat, chosen on the registration page and kept as an ops repository variable.
4. The harness stays if it works with that provider; otherwise it becomes `pi`, which works with all providers.
5. The model becomes that harness's default for the provider.
6. Without any seat the run is refused with a link to register one.

A fallback always says so: what was asked for, what was used, and why.
Repositories whose teams use several providers keep instructions for all their harnesses themselves.

### Credentials

People sign in with their provider's own command-line tool and register the result on a page served by the router.
The credential is encrypted in the browser; the router stores it without ever seeing it.

| Provider | Sign-in | Behaviour |
|---|---|---|
| `anthropic` | `claude setup-token`, a token starting `sk-ant-oat01-` or `sk-ant-oat02-` | valid for a year, does not change |
| `openai-codex` | a fresh sign-in used only for golems | refreshes when the provider requires it; the run writes the new sign-in back |

- A refreshing sign-in must be separate from the one a person uses daily; otherwise one of them is logged out.
- One seat serves every harness that works with its provider; which harnesses those are is listed in `contract.nuon`.
- Each harness uses its own default model for a provider unless the golem names one.
- A sign-in that expired or was revoked must be registered again.
  Its expiry is not recorded, so the dashboard shows each seat's latest successful and blocked runs instead of warning before an expiry.
- Registering again always replaces the previous sign-in.
- People are responsible for using their accounts within their providers' terms.

## Runs

A run checks out the target, prepares its toolchain, gives the agent the house rules, the golem's task, and the triggering context, and lets it work within `timeout`.
Toolchain preparation is charged to `timeout`; the agent gets the rest.
The agent has a time budget, not a turn count or a transcript quota.
On timeout the runner can publish verified partial changes, but never substitutes intermediate assistant text for a final report.
The verifier gets a clean copy of the proposed files and the prepared toolchain, not the agent’s working directory.
New files ignored by the baseline repository, empty directories and local caches do not carry over.
The verification command must recreate any required workspace-local environment, just as on a fresh checkout.
The result is judged by what is observable, not by what the agent claims.
For ordinary writable runs, ask for a commit as you would in a local session.
The golem prepares the changes and the full commit message according to repository guidance; the trusted runner verifies and publishes them without giving the agent GitHub credentials.

| Outcome | Meaning | Visible as |
|---|---|---|
| `changed` | commits passed `verify` and were published | pull request on the golem's branch |
| `replied` | the golem answered without changing code | comment |
| `no_change` | nothing to do, with the reason | check run, dashboard |
| `incomplete` | budget used up; the next run continues on `branch` | pull request, dashboard |
| `retrying` | a transient failure or a used-up provider quota ended the run before anything was published; a fresh run follows | check run, dashboard |
| `blocked` | needs a human | label on the pull request, dashboard |
| `stopped` | a person stopped it | check run, dashboard |

A run started by a person always answers that person; `no_change` is the outcome of runs without a person to answer.

A run is retried only as a fresh run, and only when the runner itself reports a transient failure or a used-up quota after its containers were destroyed and before anything was published.
Provider errors are reduced to a fixed class, transient, quota, sign-in or other; the provider's own text never appears in a check or reply.
The runner asks for a retry after every such failure and the coordinator decides within the budgets below; a refused retry ends `blocked`, and a person's reply names a fixed reason such as `provider temporarily unavailable` or `seat usage limit reached`.
An outcome inferred after a run vanished, a stopped run and an operator's release are never retried.
The failed run ends as `retrying` with a neutral check and frees its seat at once.
The fresh run is a new request with its own `golem/<name>` check on the original run's commit, even if the default branch moved since, with the same seat, trigger and instructions.
Transient failures and quota have separate budgets, so a request makes at most four runs.
After a transient failure a request is retried at most twice, after about 5 and 20 minutes.
A used-up quota pauses that seat until the provider's reset, at most five hours because the run itself reports it, and an hour when the reset is unknown or already past; the request resumes once after the reset.
While a seat is paused, runs already queued for it wait, and new runs for it are refused at once: a person is told `seat paused until <UTC time>`, and unattended runs end `blocked` with that reason.
A resumed run keeps the transient retries it has left; if it uses up the quota again, it ends `blocked` with that reason while the seat still pauses.
A run whose time budget runs out keeps the timeout promise instead: if it left changes, it ends `incomplete` and publishes what passed `verify`, asks for no retry and pauses no seat, whatever its final provider failure, transient, a used-up quota or a rejected sign-in; the seat then pauses on its next quota stop.
Only without changes does it end in that failure, retried when transient or quota.
Each scheduled retry keeps a place in the queue: new requests are refused while queued requests and scheduled retries together reach the queue's limit, so a scheduled retry always finds room.
A run that ends while the queue is full cannot schedule its retry and ends `blocked` with that reason, like any retry beyond its budget.
A person who started the run gets no reply until the final result.
`@isp-golem-xiv stop` in the thread cancels the newest running mention there, or, if none runs, the newest waiting one, including a pending retry; an owner's cancellation in the admin queue cancels one exact pending retry.

## Human interface

Every surface answers three questions: what can I do here, whose seat pays, what happens next.

### Onboarding

1. An organization admin adds the repository to the App.
2. Installing the App or pushing never opens a starter pull request.
   A signed-in organization member with repository write access may optionally choose **Create starter PR** for a repository without `.golems/` on the admin page.
   Only that explicit request opens **Enable golems**; no subscription seat or agent run is used.
3. It adds `.golems/_golems.md` with a single line, `You are a golem working unattended in this repository.`, and `.golems/hello.md`, a golem that changes nothing and reports what it sees.
   It also adds `.golems/AGENTS.md` with a [link for coding agents editing definitions](https://isp-insoft-gmbh.github.io/isp-golem-xiv/llms.txt).
4. The description explains how house rules work, shows whether the repository has a toolchain description, and tells readers to check their seat with `@isp-golem-xiv seat`.
5. Repeated requests return the existing starter pull request, including a closed one, without duplicating or reopening it.
   Merging enables golems; closing leaves the repository alone until someone adds `.golems/`.
   Existing starter pull requests, including historical unsolicited ones with only two files, are not amended.

### Dashboard issue

When `.golems/` lands, `isp-golem-xiv` opens and pins the issue **Golems** and keeps it current.

| Section | Content |
|---|---|
| Golems | one **Run** box per golem you can start here, a short purpose, and the last result |
| Disabled | golems that cannot start here, with the reason and no run box |
| Talk to golems | the mention commands |
| Seats | in private repositories: people who registered a seat and their providers, plus seats of people who left the organization; in public repositories only how to check your own seat |

Tick a **Run** box to start that golem on your own seat.
Open **Triggers and seats** for event triggers, schedules and who pays for unattended runs.
**Last run** links to the pull request actually opened or updated, or to the target check for a blocked run, when that destination is known.
A result without a known destination is plain text; historical results are not backfilled.
Open **Last-run details** for the last ordinary runner result's paying seat, harness, model, UTC time and private log link.
Credential-backed golems appear under **Disabled** for issue-based runs; their separate workflow records status in the target check only.

### Mentions

| Comment | Does |
|---|---|
| `@isp-golem-xiv` | lists the golems available here and the seat and model each would use for you |
| `@isp-golem-xiv <golem> [instructions]` | runs the golem here |
| `@isp-golem-xiv stop` | stops the golem run started here |
| `@isp-golem-xiv seat` | shows your seats and links to registration |

### Feedback

| Moment | Signal |
|---|---|
| mention seen | 👀 reaction |
| run started | 🚀 reaction and a check run with seat, model, budget, log link, and how to stop it |
| run finished | outcome in the check run, the dashboard, and the pull request or comment |
| refused | a reply with what was refused, why, and the one step that fixes it |
| `.golems/` changed in a pull request | a check that validates the golems before merge |

### Admin dashboard

The router serves a web page for the whole organization.
Every organization member can open it after signing in with GitHub.

| Section | Content |
|---|---|
| Runs | the last 30 days: repository, golem, trigger, seat, model, outcome, duration, log link |
| Usage | runs and time per person and provider |
| Health | failure rate, blocked runs, audit coverage |
| Seats | registered seats per person with their latest successful and blocked runs, and seats of people who left the organization |
| Repositories | installed repositories, disabled golems, optional explicit starter-PR action where `.golems/` is missing |

Everything shown is derived from GitHub: runs in the ops repository with one machine-readable audit record each, seat names, the App installation, and the golem index.
The dashboard works within Workers Free limits and never shows a credential.
Log links lead to the ops repository, so only people with access to it can read logs.

An audited run detail can show private session activity for the exact bound first attempt on a current protocol v2 runner.
Only an active organization owner can request it, with a fresh GitHub role and identity check on each request.
The view shows a rolling window of the latest activity such as assistant-message occurrences, tool categories and exit reasons, not a transcript.
It also shows a bounded excerpt of a typed final report or blocked explanation when the runner successfully posted that text as an authorized target reply and completed the check.
The cache is optional evidence, not queue ownership, a publication result, or a substitute for the private Actions log.
Expired, evicted and never-recorded sessions are not available.

Operations separates run history from the current Queue; Repositories separates setup and starter PR review from incident work.
Queue is visible only to active GitHub organization owners, with a fresh role check for every read, preview and confirmation.
Queue shows waiting age, paying seat, blocking requests, and what execution evidence is known or missing.
Next candidates reflect queue order and resource availability, not a promise of dispatch.
Owners can review and cancel one exact pending request that has never been dispatched, or verify and release one already bound run with trusted terminal proof.
Confirmation rechecks the preview; a changed or unproven request is left alone.
Both actions record the actor in the authoritative queue journal and neither dispatches a run, cancels an Actions workflow, or flushes the queue.

## Security

- Only organization members can start golems by mention or dashboard; events and schedules start them only on a member's or the `owner`'s seat.
- Issue, pull request, comment, and repository content is untrusted input for the agent.
- The agent never holds a GitHub token or the App's private key; the runner publishes its results afterwards, with a token limited to the target repository.
- The runner never publishes text that contains a credential it handled.
- Golems may change only the target repository, and never its `.golems/`, workflows, or harness configuration.
- Credentials exist only encrypted in the ops repository and in the run that uses them.
- Nothing from a target repository ever reaches the public code repository.
- The router never sees a credential.

## Assumptions

- Cloudflare Workers Free is enough for the router; if not, the usage reports will show it.
- The free plan's included Actions minutes for private repositories are assumed sufficient; the admin dashboard shows usage.
- At most 100 seats fit, the limit of repository secrets in the ops repository.
- Provider terms allow an organization to hold its members' subscription sign-ins for runs they trigger; people remain responsible for their own accounts.
