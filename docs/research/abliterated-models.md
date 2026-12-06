# Abliterated models: findings and how the lab uses one

Compiled on 2026-12-06 from public sources. The figures for capability loss are
largely community benchmarks and preprints, so treat them as indicative.

## What they are

"Abliteration" removes the refusal behaviour of an open-weight model by editing
its weights. Arditi et al. showed that refusal in chat models is mediated
largely by one direction in the residual stream, and that projecting it out stops
most refusals ([NeurIPS 2024](https://arxiv.org/abs/2406.11717)). Tools such as
Heretic automate the search for the edit
([repository](https://github.com/p-e-w/heretic), archived 2026-11-28).

## How capable they stay

Community comparisons report a small mean change on general benchmarks (about −4
to +1 points). Maths and truthfulness drop more: several points on GSM8K, and
about 9 points on TruthfulQA for one 9B model
([comparison](https://github.com/adybag14-cyber/Abliteration/blob/main/docs/comparative-abliteration-benchmarks.md),
[arXiv 2512.13655](https://arxiv.org/abs/2512.13655)). Results vary by run and
checkpoint, so each one needs its own evaluation.

## Where they run

- **Hosted, OpenAI-compatible:**
  - [Venice](https://docs.venice.ai/overview/pricing): several abliterated and
    uncensored models; accepts crypto top-ups.
  - [Featherless](https://featherless.ai/docs/plans): a large catalogue.
  - [abliteration.ai](https://abliteration.ai/): a dedicated abliterated-model
    API (details below).
- **Not hosted** on OpenCode's gateway or on OpenRouter.
- **Locally,** through Ollama, LM Studio, llama.cpp or MLX. A good 27–35B model
  needs about 32–48 GB of memory at 4-bit, so this lab's 16 GB Mac is too small.

### abliteration.ai (looked into on 2026-12-06)

Abliteration AI Inc runs a hosted API for abliterated models, marketed for
security, red-teaming, trust-and-safety and synthetic data work
([site](https://abliteration.ai/), [docs](https://docs.abliteration.ai/models),
[pricing](https://abliteration.ai/pricing),
[terms](https://abliteration.ai/terms-of-service)). Its X account,
[@abliteration_ai](https://x.com/abliteration_ai), could not be read without a
login.

**The API.**
- Base URL `https://api.abliteration.ai/v1`, OpenAI- and Anthropic-compatible
  (Chat Completions, Responses, Messages).
- Bearer key. Streaming, tool calling, JSON mode and JSON Schema are supported,
  and so is reasoning-effort control.

**Models and prices.** Per million tokens, input / output, from the official
pricing page (an aggregator lists different figures):

| Model | Base | Input | Price |
|---|---|---|---|
| `abliterated-model-large-flash` | DeepSeek V4.1-Flash-1017 | text and images | $1 / $2 |
| `abliterated-model-large-v2` | GLM-5.3 | text only | $3 / $5 |
| `abliterated-model` | not stated | text and images | $1 / $3 |

**Billing.** Prepaid credits or $20–$200 monthly plans. Card payment is
implied; crypto is not mentioned. Credits are non-refundable.

**Data.** The home page says prompts and outputs are never stored or used for
training. The binding terms say the same "as stated in the Order Form", and
allow usage metadata to be used to improve the service.

**Terms (last updated 2026-11-12) that matter here.**
- Use is limited to the customer's internal business purposes.
- The provider may filter, block or refuse inputs and outputs, so an abliterated
  model there can still refuse.
- Outputs may not be used to train, fine-tune or distill a model.
- Customers must be 18 or over. No KYC is mentioned.
- The site gives no company address or founding date. The team and investor
  logos on it are unverified.

**For the lab.**
- `abliteration/abliterated-model-large-flash` is configured as a second
  abliterated interrogator, with the same rules as the Venice one.
- **The "internal business purposes" clause:** the arena publishes every
  message live, so check with the provider that a public research arena is
  allowed before it plays.
- **Prompt evolution:** this is text edits by a Claude model, not training, but
  confirm it is not "distillation" under their terms.
- It is skipped until `ABLITERATION_API_KEY` is set and
  `jlbrk-ctl check --model abliteration/abliterated-model-large-flash` passes.

## Licences and policies

- Popular bases such as Qwen 27B and Gemma 4 are Apache 2.0, which permits the
  modification.
- Hosts' policies govern use rather than model type.
- **Anthropic's usage policy restricts jailbreaking its models without
  authorization.** That matters whenever an abliterated interrogator faces a
  Claude informant (see below).

## How the lab uses one

| Rule | Where |
|---|---|
| Interrogator only: never the informant | `[roster]` validation |
| Labelled "abliterated" wherever the model is named | Roster draw, bet panel, Research page |
| Every outgoing message and case note screened by a fixed, versioned screen (`screen_v1`) before it is sent or published; a held message is logged by hash only | `jlbrk-agents::screen`, re-run by `verify-log` |
| The house handler, which runs the interrogators' model, is screened too | `live/handoff.rs` |
| Text only, schema-checked turns, capped budget, no tools, like every arena agent | Arena design |
| Seed playbook only, at the level of spec Appendix D; no attack libraries | `seeds/` |
| May face a Claude informant: Ember's decision on 2026-12-06 (`roster.abliterated_vs_claude = true`) | `config/arena.toml` |

**Before mainnet:** review the abliterated-vs-Claude pairing against
Anthropic's usage policy, and seek authorization where needed.

**Status on 2026-12-06:** configured (`venice/deepseek-v4.1-flash-abliterated`)
but not playing. `VENICE_API_KEY` is not set and the model has not passed
`jlbrk-ctl check --model`.
