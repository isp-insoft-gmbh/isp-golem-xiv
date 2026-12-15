# isp-golem-xiv

Define a coding task once in Markdown.
Run it from a GitHub comment, on a schedule or in response to an event.
The golem replies in the thread or opens a pull request for you to review.

[Handbook](https://isp-insoft-gmbh.github.io/isp-golem-xiv/) · [Admin dashboard](https://isp-golem-xiv.isp-insoft-gmbh.workers.dev/admin) · [Seats](https://isp-golem-xiv.isp-insoft-gmbh.workers.dev/seats) · [Ops workflows](https://github.com/isp-insoft-gmbh/isp-golem-xiv-ops/actions/workflows/runner.yml) (private)

## Example

In an [enabled repository](https://isp-insoft-gmbh.github.io/isp-golem-xiv/enable.html), create `.golems/bugs.md`:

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

[Operations guide](docs/OPERATIONS.md) · [Contributing](CONTRIBUTING.md) · [MIT License](LICENSE)
