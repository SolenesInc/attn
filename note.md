When a chat is too long for its model and a requested compaction fails, the "too long" failure now stays standing with its original details and Compact button, and any messages waiting behind it stay held instead of running into the full chat.

When `attnx` reports an `unavailable` provider failure, attn now classifies it as `overloaded` instead of `unknown`, so the chat explains that the provider is unavailable and offers switching models.

### How a requested compaction ends now

Before this change, a failed `/compact` on Claude Code wrote a failing run end that overwrote `context_full` with a generic error card, and starting `/compact` cleared the post-failure hold so waiting messages immediately ran into the still-full chat.

Now every chat protocol (Claude stream-json, `attnx`, ACP, and silent-run timeouts) follows one rule for a requested compaction:

```mermaid
flowchart TD
    A["Requested /compact ends"] --> B{"Succeeded?"}
    B -- "Yes (COMPACTED on request)" --> C["Release waiting messages\nClear standing context_full"]
    B -- "No" --> D["Log COMPACTION_FAILED notice\nKeep waiting messages held"]
    D --> E{"Failure has its own fix?\n(signed_out, key_refused, no_credit,\nrate_limited, overloaded,\nmodel_not_offered, not_started)"}
    E -- "Yes" --> F["Keep failing End\nNew failure stands with its fix button"]
    E -- "No" --> G["End run as ANSWERED (no End card)\nPrior failure stays standing"]
```

A batch that contains both a compaction boundary and a failing run applies the failure last so waiting messages stay held. Automatic and idle compactions never release messages waiting behind a failure, and any `/compact` that was already queued before a failure stays held behind the failure while a `/compact` asked afterward runs.
