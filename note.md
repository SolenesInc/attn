## What changed

Unit 4 of the waiting-decision simplification (`s-3ch7s9` / `s-m7byjw`, net **−470** product lines in `rust/**/src/**`):

- Folded `session_pull_requests` upserts and their `SESSION_PULL_REQUEST_CHANGED` bus facts into `attn_store::Store::save_session_runtime_bundle`'s single SQLite transaction, returning `SavedRuntimeBundle { found, saved, seqs }` (eliminating half-saved PR links and duplicate bus events on retry).
- Merged `attnd/monitor/src/saver.rs` and `attnd/monitor/src/home.rs::apply_view` into `attnd/monitor/src/commit.rs::commit_runtime`, which holds `binding.committed` across `save_session_runtime_bundle` (running `index.commit_snapshot` + `bus.hold(first_seq)` in `on_commit` under SQLite's write lock) and non-re-entrant `react_committed`, drops `binding.committed`, and returns `After` (`react_session_exit`, `after_attention`).
- Deleted the `Saver` + `Home` split traits, `attnd/monitor/src/catch_up.rs`, `attnd/monitor/src/home.rs`, `attnd/monitor/src/saver.rs`, `attnd/base/src/monitor/{home,saver}.rs`, `CommittedFacts` hold stash, and the `committed.saved` vs `committed.applied` split.
- Simplified `attn-session-monitor/src/saver.rs` to one `Monitor::publish()` + `publish_lock` + `SAVE_RETRY_TIMER`, dropping `publish_lock` strictly before awaiting `After`.
- Split `committed` and `snapshot` in `Index::bind` so seeded monitor starts diff their first commit against SQLite's stored row while clients immediately read `initial`.
- Preserved closed-session exit reactions (`react_session_exit`: `finish_command_terminal`, `note_launch_exited`, `release_exited_crew_binding`, `PtyExited`) when a session closes concurrently with an in-flight exit commit, without writing to SQLite.

## Verification

- Linters: `cargo clippy --locked` across touched crates (`-D warnings`), `cargo fmt --all -- --check`, `make lint-go`.
- Named Rust tests (29 passing): `attn-store` (`save_session_runtime_bundle_upserts_pull_requests_atomically_without_duplicate_facts`, `load_runtime_record_reads_a_saved_runtime_bundle_in_one_load`, `the_store_answers_as_go_does`), `attn-session-monitor` (`saving`, `restarting`, `replay`), and `attn-testworld` (12 `unapplied_verdicts` including new `a_seeded_monitor_start_persists_its_merged_runtime_row_on_first_publish`, 4 `ended_sessions` including new `a_session_closed_while_its_terminal_exit_is_committing_still_runs_exit_reactions`, `pull_request_links`, `idle_compaction`, `late_terminal_state`).
- Named Go tests (74 passing): 47 `internal/daemon` tests (P9/P12/P15/P16/P17, traps, attention escalation, state explain, idle compaction, phone push, conversation moves) and 27 `cmd/attnd` tests (P20/P24, restart/recovery, mod-ack, snooze, mail).

## Review

Reviewed by the plot Orchestrator across two rounds (Review 1 on `91ee70723c` -> fixed R1 seeded baseline, R2 closed-session exit reactions, R3 single `trace_applied` + `SavedRuntimeBundle` + `trace_snapshot` audit; Review 2 on `cd52501185` -> approved with no findings).
