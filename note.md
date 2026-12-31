# Replace async session resolver with synchronous recompute, single deadline_timer, and inline fast-run gate

Part of plot `s-3ch7s9` (Unit 3, seed `s-d2aaxs`). Deletes `attn-session-monitor/src/{resolver,dwell,unseen_run,judged_replies,reactions}.rs`, `sessionstate::standing_observations`, `SESSION_RESOLVER_PASS`, `Step::{ResolveDueMonitors,RunSessionResolver}`, and `StateView.resolve` (`-47` net product lines under `rust/**/src/**`).

## Architecture: before vs. after

Every evidence mutation, verdict, compaction end, PTY exit, plugin disconnect, and non-resolved `apply_state` now resolves synchronously under `monitor.lock()` and publishes once after dropping the lock, backed by a single per-monitor `deadline_timer`.

```mermaid
flowchart LR
  subgraph Before["Before (async resolver + 2 timers + 5 modules)"]
    E1["Evidence / verdict / apply_state"] --> RS["resolve_soon()"]
    RS --> Q["Wake timer + Step::ResolveDueMonitors"]
    Q --> R1["resolver.rs (async pass)"]
    R1 --> D1["dwell.rs (2nd timer)"]
    R1 --> U1["unseen_run.rs"]
    R1 --> J1["judged_replies.rs"]
    R1 --> P1["publish() -> reactions.rs -> resolve_soon()"]
  end
  subgraph After["After (sync recompute + 1 deadline_timer)"]
    E2["Merged atomic evidence / verdict / apply_state"] --> RC["Locked::recompute(now) under monitor.lock()"]
    RC --> DT["Single deadline_timer (next_change or dwell_for)"]
    DT --> RC
    RC --> FR["Inline fast_run_pending / flush_pending_working"]
    FR --> P2["Monitor::publish() outside lock"]
  end
```

## Key invariants preserved

- **Merged multi-evidence callers**: `record_pty`, `restart`, `begin_with_reviewer`, `recover_live`, `record_stop` (`StopBackground`), `observe_prompt_submitted`, and `record_link_compaction(false)` apply all evidence for one event under a single lock and run one `recompute`, eliminating spurious intermediate frames and redundant saves (`replayed.json`: `+40 / -233`).
- **Superseded verdicts**: `sessionstate::superseded_by_busy` is the single predicate shared across `sessionstate.rs`, `view.rs::standing_verdict_at` (used by `snapshot()` and `recompute`'s dirty check), and `conversation.rs::conversation_progress`, keeping idle-compaction verdicts in memory without persisting superseded verdicts.
- **Held verdicts across restart**: `conclude_classification` advances `judged_through` alongside `standing_verdict (turn_applied: false)`; `recompute` persists both while held so restart skips re-judging (P17) and opens the turn once when the hold clears (P18).
- **Zero idle work**: `deadline_timer` is armed only when `next_change` or `dwell_for` returns a future instant, deduplicated on `(at, name)`, and dropped on `stop()` / `Registry::close()`.
