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

## Usage limits

When a run hits your subscription's usage limit, your seat pauses until the provider's reset, or for an hour when the reset is unknown.
The run resumes once after the reset; runs already queued on your seat wait.
New runs on your seat are refused meanwhile with `seat paused until <UTC time>`.
If the resumed run hits the limit again, it ends `blocked`, the reply says `seat usage limit reached`, and your seat pauses again until the next reset.

## Which provider runs

Provider, harness and model are preferences.
The check reports what actually ran and why it fell back.
See [seat selection](https://github.com/isp-insoft-gmbh/isp-golem-xiv/blob/trunk/docs/SPEC.md#which-seat-and-model) for the rules and [registration](https://github.com/isp-insoft-gmbh/isp-golem-xiv/blob/trunk/docs/OPERATIONS.md#register-a-seat) to replace an expired sign-in.
