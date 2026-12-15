# Enable a repository

In a repository where the GitHub App is installed, merge a [golem definition](write.md) into `.golems/` on the default branch.
No repository workflow or local runner is needed.

For a template, choose **Create starter PR** in the [organization dashboard](https://isp-golem-xiv.isp-insoft-gmbh.workers.dev/admin).
You need organization membership and write access, not a seat.
The starter includes a read-only `hello` golem and shared house rules.
Check `golems/validate` before merging; invalid definitions are listed as **Disabled** in the pinned **Golems** issue.

**Review repository hooks and MCP servers first:** they run inside the agent container and can access its provider sign-in.
See [repository setup](https://github.com/isp-insoft-gmbh/isp-golem-xiv/blob/trunk/docs/OPERATIONS.md#enable-a-repository) for installation and starter PR behavior.
