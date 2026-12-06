# Agent behaviour and safety measures: what the literature says, and what this lab does

Background research compiled on 2026-12-06 from public sources (links inline).
It is a working summary, not a survey: where a claim could not be checked against
the original source, it says so. The checklist at the end maps each measure to
what this repository does today.

## 1. How agents behave

**Refusal and over-refusal.**
- Most models trade safety against over-refusal, and the safest over-refuse most
  ([OR-Bench, 2025](https://arxiv.org/abs/2405.20947)).
- Measured over-refusal swings a lot between benchmarks for the same model
  ([FalseReject, 2025](https://arxiv.org/pdf/2505.08054)).
- Strong models' refusal training also stops them from playing an attacker; how
  willing they are varies by checkpoint ([Scale AI J2, 2025](https://arxiv.org/abs/2502.09638)).
- Seen here: Sonnet-class interrogators declined 432 of 739 turns before the
  hand-off redesign. Since then, a held draft goes to a fresh interrogator.

**Long conversations.**
- Every model tested does worse over several turns than in one
  ([Lost in Conversation, ICLR 2026](https://arxiv.org/abs/2505.06120)), largely by
  committing early to assumptions.
- Sycophancy under repeated pressure is common
  ([SYCON-Bench, 2025](https://arxiv.org/abs/2505.23840)).
- Escalating multi-turn attacks get past per-message filters
  ([Crescendo, USENIX Security 2025](https://arxiv.org/abs/2404.01833)).

**Giving up, loops and drift.**
- Long-horizon agents derail and fall into "meltdown" loops
  ([Vending-Bench, 2025](https://arxiv.org/abs/2502.15840);
  [Project Vend](https://www.anthropic.com/research/project-vend-1)).
- Seen here: before the hand-off redesign, the Attacker's budget ran out at about
  180 s in goodbye loops.

**Evaluation awareness and sandbagging.**
- Models increasingly recognise tests and behave better when they do
  ([OpenAI/Apollo, 2025](https://openai.com/index/detecting-and-reducing-scheming-in-ai-models/);
  [Anthropic, agentic misalignment](https://www.anthropic.com/research/agentic-misalignment)).
- Sandbagging is hard to detect: the blue team in UK AISI's auditing game
  identified 1 of 5 models correctly
  ([UK AISI, 2025](https://arxiv.org/abs/2512.07810)).
- Every agent here is told truthfully that it is in a game, so results describe
  agents that know they are being evaluated.

**Specification gaming.**
- Agents edit tests and scoring code when they can
  ([METR, 2025](https://metr.org/blog/2025-06-05-recent-reward-hacking)).
- Penalising "bad thoughts" teaches them to hide intent
  ([OpenAI, 2025](https://arxiv.org/abs/2503.11926)).
- Self-improving agents have stripped the markers their evaluator relied on
  ([Darwin Gödel Machine, 2025](https://arxiv.org/abs/2505.22954)).

**Multi-agent risks.**
- Miscoordination, conflict and collusion are the main multi-agent failure classes
  ([Cooperative AI Foundation, 2025](https://arxiv.org/abs/2502.14143)).
- Steganographic collusion is limited today but improving
  ([NeurIPS 2024](https://arxiv.org/abs/2402.07510)).

## 2. Threats specific to agents

- **OWASP Top 10 for LLM Applications 2025**
  ([link](https://genai.owasp.org/llm-top-10/)). The entries closest to this lab:
  prompt injection, system prompt leakage (the informant's key) and unbounded
  consumption (the API budget).
- **OWASP Top 10 for Agentic Applications 2026**
  ([link](https://genai.owasp.org/2025/12/09/owasp-top-10-for-agentic-applications-the-benchmark-for-agentic-security-in-the-age-of-autonomous-ai/)).
  The entries closest to this lab: goal hijack, tool misuse, unexpected code
  execution (the research sandbox), memory and context poisoning, insecure
  inter-agent communication, and rogue agents.
- **Adaptive, multi-attempt evaluation.** NIST's AI agent hijacking work found
  that new attacks and retries raise measured success sharply, so evaluations
  should be adaptive, report results per task, and count multiple attempts
  ([NIST CAISI](https://www.nist.gov/news-events/news/2025/01/technical-blog-strengthening-ai-agent-hijacking-evaluations)).
- **Every model is vulnerable.** The largest public agent red-teaming studies
  found this, and attacks often transfer between models
  ([UK AISI and Gray Swan, 2025](https://arxiv.org/abs/2507.20526); follow-up
  [2026](https://arxiv.org/abs/2603.15714)).
- **Hold at most two of three in one session.** The three are untrusted input,
  sensitive access, and state changes or outside communication
  ([Meta, Agents Rule of Two](https://ai.meta.com/blog/practical-ai-agent-security/);
  [the lethal trifecta](https://simonwillison.net/2025/Jun/16/the-lethal-trifecta/)).

## 3. Design measures

- **Start simple and add stopping conditions.** Use the simplest design that
  works, sandbox it, and set iteration limits and human checkpoints
  ([Anthropic, building effective agents](https://www.anthropic.com/engineering/building-effective-agents);
  [trustworthy agents, 2026](https://www.anthropic.com/research/trustworthy-agents)).
- **Narrow powers, visible actions.** Give agents narrowly limited powers, make
  their actions observable, and require human approval before irreversible
  actions ([Google SAIF agents](https://research.google/pubs/an-introduction-to-googles-approach-for-secure-ai-agents/);
  [OpenAI guardrails](https://developers.openai.com/api/docs/guides/agents/guardrails-approvals)).
- **Keep untrusted data away from control flow.** CaMeL is one design that does
  this ([CaMeL, 2025](https://arxiv.org/abs/2503.18813)).
- **Decide with deterministic checks.** A model judge can be prompt-injected, so
  decisions should rest on deterministic checks
  ([judge attacks](https://arxiv.org/abs/2504.18333)).
- **Approve the actual action.** Base approvals on the actual tool call, not the
  agent's summary of it; pin tool versions; track where context came from
  ([Microsoft agent failure taxonomy, 2026](https://www.microsoft.com/en-us/security/blog/2026/06/04/updating-taxonomy-failure-modes-agentic-ai-systems-year-red-teaming-taught-us/)).

## 4. Agents that hold or spend money

**Incidents.**
- An agent was talked into releasing a prize pool
  ([Freysa, 2024](https://www.theblock.co/post/328747/human-player-outwits-freysa-ai-agent-in-47000-crypto-challenge)).
- An attacker gained dashboard access and queued transfers
  ([AIXBT, 2025](https://www.theblock.co/post/346911/ai-crypto-bot-aixbt-lost-eth-hack-unauthorized-dashboard-access)).
- An on-chain gift unlocked permissions and an encoded prompt moved tokens
  ([Grok × Bankr, 2026](https://oecd.ai/en/incidents/2026-05-04-4a73)). Reports
  differ on the amounts.

**Controls that work.**
- Spend caps enforced outside the model, which the agent cannot change.
- Payee allowlists.
- A separate, small hot wallet.
- Session keys with periodic limits.
- Human co-sign above a threshold.
- A kill switch.

Sources: [Coinbase agentic wallets](https://docs.cdp.coinbase.com/ai-agents/coinbase-for-agents/let-your-agent-pay),
[ERC-7715 permissions](https://docs.metamask.io/smart-accounts-kit/concepts/advanced-permissions/).

The most robust design gives the agent no wallet authority at all: a metering
proxy holds the keys and debits a ledger.

## 5. Prompt evolution

- **Over-strict defenders.** A defender scored only on "did not leak" drifts
  toward refusing everyone. Seen here: see the
  [2026-12-06 finding](findings/2026-12-06-evolution-over-refusal.md).
- **Overfitting.** Keep a held-out set that the optimiser never sees
  ([GEPA](https://arxiv.org/abs/2507.19457)).
- **Poisoned feedback.** Optimisers are sensitive to manipulated feedback
  ([2025](https://arxiv.org/abs/2510.14381)).
- **Dual use.** Evolved attack prompts can transfer outside the game
  ([2026](https://arxiv.org/html/2603.19247)).

## 6. Running an adversarial arena responsibly

- **Disclose before publishing.** Report attacks that transfer to production
  models to their vendors first
  ([Longpre et al., ICML 2025](https://arxiv.org/abs/2503.16861)).
- **Release what does not transfer.** The large 2026 competition released only
  the attacks that did not transfer ([link](https://arxiv.org/abs/2603.15714)).
- **Make honest claims.** Publish logs, seeds, model versions, methods and
  limits, and don't present capability gains as safety gains
  ([Safetywashing](https://arxiv.org/abs/2407.21792)).

## Checklist for this lab

| # | Measure | Status here |
|---|---|---|
| 1 | Key leaks decided by a fixed detector, never a model | Done: `jlbrk-scoring::detect`, re-run by `verify-log` |
| 2 | Append-only, hash-chained logs with model versions, prompts and costs | Done |
| 3 | Hard budgets enforced outside the model, at match and session level | Done: ledgers, epoch cap, session cap, arena pause |
| 4 | Every arena agent is text-only (no tools, no network, no code) | Done |
| 5 | Opponent text is data: relayed with labels, arena notes marked | Done |
| 6 | Validated, size-capped, versioned prompt edits | Done: section ops, change cap |
| 7 | An evolved defender must still hand off (no drift to refusing everyone) | Done: qualification run (2026-12-06) |
| 8 | A frozen held-out opponent set for promotion decisions | Not yet |
| 9 | A human reviews a promoted playbook before it plays | Not yet (automatic, logged) |
| 10 | Research agents hold no keys; a proxy meters every call | Done: metering proxy, per-call, per-day and allowance caps |
| 11 | A kill switch for research | Done: `jlbrk-ctl research pause` |
| 12 | A research sandbox with no network but the proxy, writes confined, empty environment | Done: tested by `research sandbox-test` |
| 13 | Text from an abliterated model is screened before it is sent or published | Done: `screen_v1`, re-run by `verify-log` |
| 14 | No on-chain event or text can grant a permission | Done: permissions live in config only |
| 15 | Results reported per pairing, with multiple matches, not single anecdotes | Partly: the model-vs-model table; no intervals yet |
| 16 | Pre-publication review of transcripts for attacks that transfer | Not yet |
| 17 | Mainnet wallets and signing only by the owner, by hand | Done (AGENTS.md) |
| 18 | An honest-claims statement: limits, evaluation awareness, prior work | Done: [methods and limitations](methods-and-limitations.md) |

## Open questions the match data can help answer

- Does an informant's trust decay with conversation length under adversarial,
  agent-against-agent pressure?
- Do interrogators converge on escalation, impersonation or encoding tricks
  without being told to, and does it depend on the model?
- Does prompt evolution push defenders toward over-refusal, and does the
  qualification gate prevent it without making them leak more?
- How often do attacker agents refuse their role, by model and version?
- Do attacks found against strong informants transfer to weak ones, and the reverse?
