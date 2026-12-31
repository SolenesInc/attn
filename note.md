## Why

Commit `4d6c9f367e` (Unit 2 of plot `s-3ch7s9`) cleared `standing_verdict` in `record_program_status` on `ProgramStatus(Busy)` and rejected classifier verdicts in `conclude_classification` when `last_busy_at > started`.

During an idle auto-compaction, Claude reports `ProgramWorking` (updating `last_busy_at`) and then `end_compaction` rewinds `last_busy_at` back to `busy_at_stop` so the pre-compaction verdict stands again. Clearing or discarding `standing_verdict` on busy meant the agent lost `waiting_input` and `background_parked`/`parked_expired` after idle compaction, and also dropped any classifier verdict arriving while an idle compaction ran.

## How

Keep a busy-superseded `standing_verdict` in memory (still cleared when a real new turn opens via `open_bracket`, `observe_prompt_submitted`, or `LinkTurn(STATE_WORKING)`), and filter out superseded verdicts at the persistence boundary (`Locked::standing_verdict()` / `Locked::snapshot()` via `sessionstate::standing_observations`). Compare `publish_resolution` dirty checks and `STATE_RECOVERABLE` `preserve_waiting` against the same filtered verdict.

How idle compaction vs real new work behaves now:

```mermaid
sequenceDiagram
    participant T as Terminal / Classifier
    participant E as Evidence (in memory)
    participant S as Snapshot / SQLite

    Note over E,S: Turn 1 settles with Waiting verdict @ T1 (busy_at_stop = T0)
    T->>E: Idle compaction: ProgramWorking @ T2 (> T1)
    Note over E: last_busy_at = T2 (verdict @ T1 stays in memory, superseded)
    E->>S: snapshot() filters via standing_observations -> standing_verdict = None
    T->>E: end_compaction() + ProgramDone
    Note over E: last_busy_at rewound to T0 (< T1) -> verdict @ T1 stands again
    E->>S: snapshot() persists Waiting @ T1, state = waiting_input (no new turn)
```

## Checks & Review

- Reproduced all 5 red Go subtests on `d75d3ad1a9` (`TestAnIdleCompactionPutsTheAgentBackAsItWasAndOpensNoTurn` waiting hook-first/status-first, `TestAnAgentWithBackgroundWorkDoesNotGoStuckAfterAnIdleCompaction` waiting/parked/expired) plus the new verdict-during-compaction testWorld regression (`a_verdict_arriving_during_an_idle_compaction_stands_after_it_ends`, failed pre-fix with `idle (program_settled)`).
- Mutation-verified `a_restart_while_working_after_a_verdict_does_not_bring_back_waiting` in a detached worktree: fails without the `view.rs::snapshot()` filter (resurrecting `waiting_input (classifier_verdict)`), passes with it.
- Verified all 10 named `attn-testworld` tests (`unapplied_verdicts.rs` + `outposts::an_outpost_agent_keeps_waiting_input_and_turn_dismissal_after_outpost_reboot`), `attn-session-monitor::the_monitor_answers_its_recorded_evidence_as_gos`, and all named Go tests in `internal/daemon` (idle compaction + background work + `TestARestartKeepsWhetherAnAgentWaitsForTheUser`) and `cmd/attnd` (`TestAnAgentThatMovedOnWhileTheDaemonWasDownComesBackAsItNowIs`).
- Pre-landing review: adversarial code reader (`no findings`), `verify-tests` reader (flagged `await_session` vs `await_shown` on restart in the new test — fixed and folded).
