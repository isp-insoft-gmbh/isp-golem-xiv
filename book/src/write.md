# Write a golem

Put frontmatter at the top of `.golems/<name>.md` and write the task below it in plain prose.
State what to inspect, what to change, and what to report if the task is blocked.
Keep instructions shared by all golems in `.golems/_golems.md`, but leave general repository instructions where the harness already finds them.
The starter's `.golems/AGENTS.md` points coding agents that edit definitions to the [authoring index](llms.txt).

## Choose a filename

Use a name of 1 to 64 lowercase ASCII letters, digits, hyphens, or underscores, followed by literal lowercase `.md`.
Do not use the command names `stop`, `seat`, or `help`.

These exact, case-sensitive filenames are not definitions and are skipped by discovery and validation:

- `_golems.md`
- `AGENTS.md`, `CLAUDE.md`, `GEMINI.md`
- `README.md`, `CONTRIBUTING.md`, `CHANGELOG.md`, `CODE_OF_CONDUCT.md`, `SECURITY.md`, `LICENSE.md`, `SUPPORT.md`
- `copilot-instructions.md`

Lowercase `security.md`, `readme.md`, `agents.md`, and names such as `security-notes.md` are still eligible definitions.
`Security.md` is an invalid definition name, not an alias for `SECURITY.md` or `security.md`; `.MD` files are not candidates.
If you previously ran a golem named `copilot-instructions`, rename its definition and update any invocations before relying on it again.
Nothing is renamed automatically.

For example, `.golems/export-notes.md` answers a question without proposing a change:

```markdown
---
harness: pi
timeout: 10m
---
Find where the CSV export chooses its column order and explain how it works.
Point to the relevant code and tests.
Do not change files.
```

## Choose when it runs

Without `triggers` or `schedule`, the golem waits for a person to start it.
Set `triggers` to a list of GitHub events or event actions, such as `issues.opened`.
Set `schedule` to `daily` or a list of weekdays, such as `[mon, thu]`.
Schedules use UTC, the router picks the hour, and missed runs are not made up.
Either field requires an `owner` who agrees to [pay for unattended runs](seats.md#who-pays).
Events caused by the App itself do not trigger golems.

## Choose how it runs

| Field | Meaning |
| --- | --- |
| `harness`, `provider`, `model`, `effort` | Preferences; [seat selection](seats.md#which-provider-runs) can change the harness or model. |
| `timeout` | Run budget; defaults to `30m`, with a maximum of `5h`. |
| `branch` | Branch a golem owns and resumes; defaults to `golems/<name>`. |
| `verify` | Command that must pass before changes are published; set it for any golem that should open a pull request. |
| `runner` | Accepted but does not select a runner. |

Choose a verification command that checks the result without changing the workspace.
Ask the golem to commit normally; it prepares the message with the repository's skills and rules, and the runner handles publication.
Put any golem-specific commit guidance in the golem's task or house rules; the runner does not add a prefix or trailers.
Golems cannot publish changes to their own definitions, workflows, or harness configuration.
See the [interface specification](https://github.com/isp-insoft-gmbh/isp-golem-xiv/blob/trunk/SPEC.md#the-golems-interface) for the full field list.
