# Write a golem

Give each golem one task you expect to ask for again.
Write the task in the body and leave the details of a particular run to the issue or PR comment.

For example, `.golems/export-notes.md`:

```markdown
---
harness: pi
---
Explain how the CSV export chooses its column order.
Point to the code and tests that establish the order.
Do not change files.
```

## Choose when it runs

Without `triggers` or `schedule`, a person starts the golem.
For unattended runs, name an `owner` who agrees to [pay for them](seats.md#who-pays).
Use `triggers: [issues.opened]` for an event or `schedule: [mon, thu]` for a schedule.

## If it changes code

Set `verify` to a command that checks the result without modifying the workspace.
Give each golem its own stable branch name, or keep the default `golems/<name>`.
The runner publishes verified changes; the agent does not manage [branch cleanup](run.md#what-happens-to-the-branch).

Put shared runtime instructions in `.golems/_golems.md`.
The starter’s `.golems/AGENTS.md` is for agents *writing definitions*, not for golems executing them.
The [interface specification](https://github.com/isp-insoft-gmbh/isp-golem-xiv/blob/trunk/docs/SPEC.md#the-golems-interface) lists allowed filenames, reserved names, frontmatter fields and defaults.
Check `golems/validate` before merging.
