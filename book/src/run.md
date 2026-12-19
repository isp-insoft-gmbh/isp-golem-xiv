# Run and troubleshoot

Comment on an issue or pull request with the command on the first line:

```text
@isp-golem-xiv export-notes
Which columns are included when I export an empty list?
```

A bare `@isp-golem-xiv` lists the repository’s golems.
A mention or a **Run** box in the pinned **Golems** issue uses [your seat](seats.md#who-pays).
Runs that need the same seat or the same golem wait rather than overlap.

## Follow a run

Eyes mean the App saw your mention; a rocket means it dispatched the run.
Read the `golem/<name>` check for the outcome.
If it says `blocked`, read the `reason:` line before retrying.
If it says `incomplete`, review any verified work already published.
If it says `retrying`, the provider was temporarily unavailable or the paying seat hit its usage limit before anything was published.
A fresh run with its own check follows on the same commit, and the **Golems** issue says when, in UTC.
A mention gets its reply only from that final run.
If the retries run out, the check ends `blocked` and the reply says `provider temporarily unavailable` or `seat usage limit reached`.
A run that runs out of time ends `incomplete` and publishes its verified work, even if at the end the provider was temporarily unavailable, out of usage, or rejected the seat's sign-in.
Only if it left no changes does it end in that failure instead: retried, its seat paused, or `blocked` for a rejected sign-in.
To stop a run, comment `@isp-golem-xiv stop` in its thread; acknowledgement is not confirmation that it has ended.

## What happens to the branch

One golem keeps one branch name, not one branch per run.
Leave its PR open to continue the same work.
**Closing or merging the PR can delete its branch.**
After cleanup, the next run starts from the default branch and can reuse the name.

If the branch tip moved after closure, Golems leaves it alone.
An old branch with no matching open golem PR can therefore block a run: inspect the closed PR and the branch before deleting anything.
Do not reopen or start a PR on the unchanged branch while cleanup is running.
See [cleanup rules](https://github.com/isp-insoft-gmbh/isp-golem-xiv/blob/trunk/docs/OPERATIONS.md#run-observe-stop) and [blocked-run reasons](https://github.com/isp-insoft-gmbh/isp-golem-xiv/blob/trunk/docs/OPERATIONS.md#diagnose-a-refusal-or-blocked-run).
