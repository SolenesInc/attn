An agent session no longer flashes a previous turn's classifier verdict (or rings a waiting doorbell early) when the next turn starts quickly and stops before its own classification finishes.

Previously, when a turn stopped and the next turn began right away, the earlier turn's classifier task could finish after the new turn had already opened and cleared the standing verdict. Because the monitor only rejected a verdict when a newer classification's verdict already stood, the earlier verdict was written back into the standing slot. When the new turn then stopped while its own reply was still being classified, the resolver saw that stale verdict and applied it instead of waiting for the new verdict.

Two other scheduling gaps reinforced the same race: classification tasks stamped their start time only after being scheduled (which could land after the next turn's working signal or turn start), and server-status harnesses like OpenCode recorded a settled stop before their spawned classifier task marked classification as pending.

Here is the race order that caused the stale verdict to win, and what happens now:

```mermaid
sequenceDiagram
    participant Agent as Agent & Terminal
    participant Monitor as Session Monitor
    participant ClsA as Classifier (Turn 1)

    Agent->>Monitor: Turn 1 stops (capture start time T1)
    Agent->>Monitor: Turn 2 starts working, opens turn at T2 (T2 > T1)
    Note over Monitor: Standing verdict cleared, turn_since = T2
    ClsA->>Monitor: Turn 1 verdict arrives (started at T1)
    Note over Monitor: T2 > T1 -> verdict dropped, judged_through kept
    Agent->>Monitor: Turn 2 stops (classifying_since = T3)
    Note over Monitor: Resolver holds awaiting_verdict until Turn 2's verdict lands
```

Now:
- The monitor refuses to store a classifier verdict when a newer turn has opened after that classification started (`turn_since > started`), while still recording what the classifier judged and leaving any newer pending classification untouched.
- Every stop path captures the classification start time before spawning the background classifier task, and skips overwriting `classifying_since` or canceling auto-settle if a newer turn has already opened.
- Server-status stops that carry a reply to classify (such as OpenCode) advance `classifying_since` atomically with the settled status and share that stop timestamp with the spawned classifier.
