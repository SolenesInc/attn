Session runtime state now travels as one shared record from SQLite through the session monitor into the daemon and event bus, instead of being translated across three separate structs and twelve startup queries.

Previously, starting a session monitor ran twelve SQLite queries to assemble launch state, copied that state through a separate monitor view, translated the view back into a store record on every save, and built a third snapshot struct for event-bus facts. The monitor also kept Go-bridge wire wrappers (`{"V":...}`, `{"Entries":...}`) and dead `server_completion` plumbing that no harness ever emitted.

Now:
- One shared core holds the compact session execution, turn, auto-settle, and branch fields (`RuntimeCore` in `attn-harness`). Event-bus facts carry it directly, falling back cleanly to live state when reading pre-upgrade `bus_events` rows.
- One shared record embeds that core beside the heavier session fields (`RuntimeRecord`), keeping maps, exit text, and background tasks behind `Arc`. The monitor's live `View` embeds `RuntimeRecord` directly with live-only fields and cost totals beside it, so saving a view no longer deep-copies maps or exit screens.
- One SQLite query (`Store::load_runtime_record`) loads a session's open metadata and runtime columns together, keeping the cost checkpoint beside the record, while ownership checks (`copied_session`, `runs_here`) use a cheap home-id check that avoids decoding cost or exit data.
- One helper (`Daemon::stored_runtime_view`) builds a stored view for non-live sessions, always sourcing pull-request links from `session_pull_requests` so forgotten links do not come back.

How runtime state moves through the daemon before and after this change:

```mermaid
flowchart LR
  subgraph Before
    DB1["SQLite (12 queries)"] --> L1[Launch]
    L1 --> V1[View]
    V1 -->|"runtime_of (deep copy)"| S1[SessionRuntimeState]
    V1 -->|"RuntimeSnapshot::of"| B1[RuntimeSnapshot in bus_events]
    DB1 -->|"stored_monitor_view"| V1
  end
  subgraph After
    DB2["SQLite (1 query: load_runtime_record)"] --> R2["RuntimeRecord + Checkpoint"]
    R2 --> V2["View { record: RuntimeRecord, live fields, cost totals }"]
    V2 -->|"Arc clone"| DB2
    V2 -->|"record.core"| B2[RuntimeCore in bus_events]
  end
```

Persisted SQLite JSON column shapes (`pull_requests`, `file_reports`, `background`, `pending_conversations`) stay unchanged for compatibility with existing databases. This is Unit 1 of the waiting-state simplification (seed `s-5d93dw`, plot `s-3ch7s9`); later units build persisted `StandingVerdict` and unified commit handling on top of `RuntimeRecord`.
