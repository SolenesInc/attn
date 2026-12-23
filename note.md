# Analytics know what an attnx chat's model calls cost

With `analytics.enabled` on, each model call of an attnx chat is now one `agent_model_call` record in the `run` stream: model, attempt, outcome, time, time to the first piece, tokens and price. It holds no text. The `run` record of a chat has no tokens, so these records are where they show.

```json
{"stream":"run","name":"agent_model_call","subject":"h:6f18e462f54d","at":"2026-12-23T02:01:25.366Z",
 "props":{"harness":"attnx","model":"openai/gpt-6.2-sol","attempt":1,"outcome":"answered","duration_ms":4,"first_token_ms":4,
  "tokens":{"input":21000,"output":10,"cache_read":0,"cache_write":0},"usd":0.0421}}
```

`Events.ModelCalled` is new in the harness contract. Only attnx sends it, because no other harness tells attn about single calls. The user approved it and three glossary lines.

## Costs that were wrong

- **A long run of a Codex or attnx chat cost double.** attn priced the run's total as one request, so many small calls that read more than 272,000 tokens together got OpenAI's long-context price. Such a run now costs what its calls cost. A single call that really reads more than 272,000 tokens is priced at the normal rate in a chat's total. The model call record prices it right.
- **Cache writes of attnx had no price**, so its cost was marked incomplete.
- **GPT-6.2 Sol, GPT-6.3 Astra, Claude Opus 5.6 and Claude Sonnet 5.6 had no price.** Claude Haiku 5.5 still has none: its price depends on each prompt's length.

![The header of an attnx chat now shows a price](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2e8b62c210b955d9d23adf87cdb804f208260949c54095eec5db23aa1c259b12.png)

The picture and the record are from a test instance with a scripted ChatGPT.
