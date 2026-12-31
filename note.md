When an agent run starts and finishes very quickly, attn now handles it on the same path as every other run. The tile may briefly show the agent as working while its reply is judged, instead of holding the working state back and replaying it later. The run still opens the user's turn, delivers waiting mail and doorbells, records the run with `user_stop` and `capture_at`, and keeps notification-started runs quiet.

Previously, the session monitor deferred every `working` transition behind a separate gate (`fast_run_pending`, `fast_run_flushing`, `flush_pending_working`) so a short run whose verdict was pending would stay `idle` until the verdict arrived and then replay `working -> settled` in memory. After synchronous recomputation landed, that gate added complexity and a special publish path (`publish_in_gate`) solely to hide a brief `working` frame.

How a `working` resolution flows through the session monitor before and after this change:

```mermaid
flowchart LR
    subgraph Before
        B1[Evidence arrives] --> B2[recompute under lock]
        B2 -->|working| B3[defer_working + fast_run_pending]
        B3 --> B4[flush_pending_working]
        B4 -->|still working| B5[apply_state + publish_in_gate]
        B4 -->|verdict arrived| B6[replay working then settled]
    end
    subgraph After
        A1[Evidence arrives] --> A2[recompute under lock]
        A2 -->|any state incl. working| A3[apply_state under lock]
        A3 --> A4[Monitor::publish]
    end
```

Because `recompute` now applies `working` directly under the monitor lock, both the input lane (`Lane::observe_phase`) and the run recorder (`RunRecorder::observe_run`) observe `working` and then the settled state in order without a synthetic replay. While a stop's classifier verdict is pending (`AwaitingVerdict`), the session stays `working` until the verdict settles it.
