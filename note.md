# Fix F4: judge replies in unbound pending conversations after a daemon restart

When attn restarts while a conversation move (`/clear`, `/new`, or `/resume`) is still pending in `pending_conversations`, the rebuilt unbound candidate now receives live terminal evidence and a transcript watcher, obeying the startup recompute hold until `release_recompute`.

## What changed (+97 net runtime lines across 5 files)

- `rust/attn-session-monitor/src/conversation.rs`: `rebuild_candidates` returns `Vec<(Arc<Monitor>, TerminalID, bool)>` so `replay_pending_conversations` can seed recovered live PTY evidence before recomputing.
- `rust/attnd/monitor/src/pending_replay.rs`: for each rebuilt unbound candidate, seeds recovered evidence from its live terminal (`seed_candidate_recovered_evidence`) and starts its transcript watcher (`ensure_transcript_watcher`).
- `rust/attnd/sessions/src/recovered_evidence.rs` & `rust/attnd/api/src/interfaces/sessions.rs`: shares `recovered_next_state`, `seed_monitor_recovered_evidence`, and `recovered_harness_edge` between `resume_monitor` and `seed_candidate_recovered_evidence`; sets `turn_ever_opened` only for unbound working candidates so ordinary bound sessions keep `main`'s behavior unchanged.
- `rust/attn-session-monitor/src/transcript.rs`: tracks `bound: bool` on `TranscriptWatcher` so unbound watchers count no usage and `ensure_transcript_watcher` at bind cleanly restarts the watcher to attach `UsageTracker` once from the start of the conversation.

## Verification

- 4/4 F4 regression tests (`an_unbound_{claude,codex}_{settled_reply,mid_reply_crash}...`, failed 0/4 on main, pass 4/4 with fix).
- 2/2 S2 tests (`an_unbound_pending_approval_survives_restart`, `an_unbound_waiting_question_survives_restart_with_one_turn`), `a_working_bound_session_interrupted_while_down_comes_back_idle_after_restart` (passes on both `c68252abd2` and HEAD), and `a_codex_resume_into_a_closed_session_settles_session_start_arriving_before_bind`.
- `an_unbound_{claude,codex}_reply_written_before_restart_counts_its_tokens_once_after_bind` (10x/10x pass; verified 0/2 fail when `self.bound == bound` is removed from `TranscriptWatcher::follows`).
- `TestAReplyWrittenWhileANewConversationIsBoundCountsTowardItsSession` (20x), Unit 4 `/resume` tests (20x each), `codex_hidden_wire_test.go` `/resume` tests (6/6), 82/82 named `internal/daemon` tests, 27/27 `cmd/attnd` restart tests, `tests/replay.rs` (`replayed.json` untouched), `tests/proposing.rs`, `cargo clippy`, and `make lint-go`.
- Orchestrator review on `s-q3payh` approved product code at `9c6529a748` (unchanged in `75b5e7d400`) and confirmed `C6`.
