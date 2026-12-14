# isp-golem-xiv

A golem is a recurring coding task defined in the repository it works on.
It answers in a GitHub thread or proposes a verified change in a pull request.
You decide what to merge.

## Define the task once

`.golems/bugs.md`:

```markdown
---
verify: mise run test
---
Reproduce the reported bug with a failing test, then fix it.
If you cannot reproduce it, tell me what you tried.
```

Merge the definition into the default branch, then comment on an issue:

```text
@isp-golem-xiv bugs
The CSV export drops the last row when the list has exactly 100 entries.
```

Your mention uses [your subscription seat](https://isp-insoft-gmbh.github.io/isp-golem-xiv/seats.html).
The `golem/bugs` check reports the outcome and links to the private log.
While the golem’s PR is open, later runs continue it on the same branch.
Closing or merging the PR ends that work cycle; [branch cleanup](https://isp-insoft-gmbh.github.io/isp-golem-xiv/run.html#what-happens-to-the-branch) lets the next run reuse the name.

## Reference

- [Handbook](https://isp-insoft-gmbh.github.io/isp-golem-xiv/): enable a repository, write a golem, run it.
- [Definition format and trigger rules](SPEC.md#the-golems-interface) · [Authoring index for coding agents](https://isp-insoft-gmbh.github.io/isp-golem-xiv/llms.txt).
- [Operations](OPERATIONS.md): diagnose a blocked run or a seat problem.
- [Contributing](CONTRIBUTING.md) · [Current state](STATUS.md) · [MIT License](LICENSE).

I build and run isp-golem-xiv: [@bugabinga](https://github.com/bugabinga).
