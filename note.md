## Summary

Fail ACP agent startup (`FailureKind::NotStarted`, `"The agent did not start."`) when an agent starts in a permission mode wider than the chat's chosen mode (or open-pick fallback mode) and refuses or does not offer the switch, ending the agent before any prompt, steer, compaction, or beside question is sent.

- **Mode ordering (`rust/attn-adapters/src/chatdef.rs`)**: Added `Definition::chat_mode_for` (picking the most careful matching chat mode for shared agent modes like Codex `workspace-write`) and `Definition::wider_permission_mode`, covered by a table test across all 6 built-in definitions (`chat_mode_wider_ordering_across_builtin_definitions`).
- **ACP startup wider-mode guard (`rust/attn-chats/src/acp/handler.rs`)**: Tracked `awaiting_start_mode` on `AgentState` (`skip_serializing_if = "is_default"`, zero golden play diffs). Startup refusals, unoffered modes, silent no-op `Ok` responses staying wider, exits before mode convergence, and open picks (`B5`, `B6`, Codex `Accept edits -> Auto -> YOLO` while agent starts in `Auto`) route through `fail_mode_start` (`leave_unasked` + `fail_start` with `FailureKind::NotStarted` + `st.stop()`), closing any open pick via a final `ConfirmMode { mode: "", final_step: true }` while keeping the person's last chosen mode and switch notice intact, returning the person's unread words to the composer, and adding no `pick_failure` or extra info notice.
- **Mode pick & running-agent rules (`rust/attn-chats/src/chat/permission.rs`, `rust/attn-harness/src/chatlog.rs`, `rust/attn-harness/src/chatlog/session/writer.rs`)**: Cleared `start_refusal` on `Harness::permission_mode` so picking a matching wider mode unblocks subsequent starts. Updated closed-pick wider refusal on already-running agents (Claude two-step restore, `B4`) to adopt the last confirmed mode with `ModeFailed` without holding or returning open-turn steers.

## Verification

- **HEAD (`2c2fedacfb`, `taskset -c 0-3`)**:
  - 13/13 new play tests pass 3/3 (~3.8s/run) covering OpenCode refused/unoffered, Codex refused, `B1a`/`B1b` beside notes, `B2` pre/post-restart `Voice::Attn`, `B3` `/compact`, `B4` Claude closed-pick two-step restore with open turn & steer, `B5` cancel-back during startup, `B6` idle/mid-start narrower picks (`R1a`, `R1c`, `R1d`), Codex open-pick-to-YOLO in `Auto`, C2 (Agy `default`, OpenCode without mode option, Codex `workspace-write` under `auto`), and C3 (YOLO/Auto recovery, resend without pick, waiting `attn` message non-retry).
  - 16/16 related existing plays pass (5 golden ACP recorded plays, `acp_failed_compact_with_own_fix_stands_as_newest_failure`, 10 `late_press` mode plays).
  - `attn-adapters` `facts` (2/2), `attn-harness` `chatlog::pick_guards` (1/1), `cargo fmt --check`, `cargo clippy --locked -p attn-adapters -p attn-harness -p attn-chats --tests -- -D warnings`, and `make lint-harness` all pass.
- **Paired base reproduction (`origin/main` `c0192ad578`)**: 9/9 C1/B1–B6/B4 plays fail on base; 3/3 C2 plays pass on base.

## Review

Reviewed by Reviewer (`s-aq3f3c`, session `30da27f6-5e59-4b86-a5fb-9b03b7c5ab15`) and Orchestrator (`Chat error handling`, session `9849c31a-2158-4732-83f2-3256eca013fe`). Earlier hold-based design findings `B1`–`B5` led to the `NotStarted` redesign (`n-wpmfct`); follow-up finding `B6` (idle/mid-start narrower pick from wider mode) was fixed and simplified per `n-xe32n5`; Reviewer approved `c0192ad578..2c2fedacfb` with 0 open P0/P1 findings and confirmed C1, C2, and C3 on `s-pc68hr`.
