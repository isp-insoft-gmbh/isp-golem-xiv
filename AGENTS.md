# Agents

Read [CONTRIBUTING.md](CONTRIBUTING.md) for local checks and the pull request workflow.
Consult [development](docs/DEVELOPMENT.md), [behavior](docs/SPEC.md) or [operations](docs/OPERATIONS.md) as needed.

- Policy goes to Oliver: limits, security and trust boundaries, promises in `contract.nuon`, test skips, advisory ignores, and every run that spends a seat outside `accept.nu`.
- Commit as `git -c user.name="isp-golem-xiv agent" commit …`, so your changes to the judge stay distinguishable from Oliver's.
- Changes reach `trunk` only through pull requests with a green `ci` check on the exact head; read every review and thread, then merge your own with `--match-head-commit`.
- Merged is not deployed, and deployed is not working: check trunk CI, the deploy and `/health`, and prove behavior with run logs before saying it works.
- A runner change reaches golems only through `mise run rollout`, in the steps [OPERATIONS.md](docs/OPERATIONS.md#release-and-verify) describes; at its review points read every comment, review and thread from any person or bot; its gate requires no particular reviewer and refuses unresolved threads and requests for changes, and a merge by hand that skips that gate is Oliver's call.
- Every other private ops pull request merges only through `mise run rollout -- ops-change --pr <n>`, since ops `trunk` is the production credential pin; the same review rules apply.
- After changing promised behavior, ask Oliver before `mise run accept -- --slice 4`, which spends about a dozen seat runs.
- Secrets are in `~/.secrets/isp-golem-xiv/`, described in its `README.md`; copy them into GitHub or Cloudflare secrets, never print or commit them.

Keep documentation close to what it describes.
Explain non-obvious constraints in code comments.
Do not maintain status reports, decision journals, evidence logs or agent handoff documents.
Use Git history, pull requests and CI results instead.
