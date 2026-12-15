# Seats and cost

One person’s subscription pays for each run; seats are not pooled.
[Register a seat](https://isp-golem-xiv.isp-insoft-gmbh.workers.dev/seats) with a fresh Anthropic or OpenAI Codex sign-in dedicated to golems.
Do not reuse your daily CLI sign-in: a refresh can log the other copy out.
API keys are not supported.

## Who pays

| Start | Paying seat |
| --- | --- |
| Your mention or **Run** box | Yours; without a seat the run is refused. |
| Event caused by an organization member | The member’s seat if available, otherwise the golem owner’s. |
| Schedule, bot or CI event | The golem owner’s. |

## Which provider runs

Provider, harness and model are preferences.
The check reports what actually ran and why it fell back.
See [seat selection](https://github.com/isp-insoft-gmbh/isp-golem-xiv/blob/trunk/docs/SPEC.md#which-seat-and-model) for the rules and [registration](https://github.com/isp-insoft-gmbh/isp-golem-xiv/blob/trunk/docs/OPERATIONS.md#register-a-seat) to replace an expired sign-in.
