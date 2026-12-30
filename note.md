# Show a chat's failed model, effort or mode pick in its own bar

Accepted model, harness, effort, and permission-mode picks now stay open as two independent picks (`model_pick`, `mode_pick`) in the chat log so a late refusal replaces that pick's own timeline notice in place, reverts `desired` to the running value, and stores `pick_failure` separately from run failures.

```mermaid
flowchart LR
  Pick["Pick accepted\n(model / harness / effort / mode)"] --> Open["Open pick in chat log\n(model_pick or mode_pick)"]
  Open -->|"Agent confirms"| Close["Close pick, keep applied"]
  Open -->|"Agent refuses (current gen)"| Refuse["Replace pick notice in place\nRevert desired\nSet Head.pick_failure"]
  Refuse --> Sync["Chat::sync_pick_failure\n-> Session.pick_failure\n(no state/turn_owed/push change)"]
  Sync --> Bar["Native composer pick-failure bar\n+ sidebar failed mark"]
  Bar -->|"Dismiss (target: pick) or newer pick"| Clear["Clear Head.pick_failure\n& Session.pick_failure"]
```

## What changed

- **Chat log & adapters (`rust/attn-harness/`, `rust/attn-chats/`)**:
  - Added independent `model_pick` and `mode_pick` state on `Head` and collapsed pick mutations into `Batch.pick: Option<PickChange>`.
  - Tagged outbound model and permission-mode RPCs with their pick generation across Claude (`streamjson`), ACP (`opencode`, `pi`, `codex`, `agy`), and `attnx`; stale refusals and legacy pre-upgrade references are ignored quietly without failing the chat or touching picks.
  - Preserved `applied.permission_mode` across spawn when staying on the same harness, kept queued words served when a failed switch stays on the old harness, and synchronized `Session.pick_failure` under `self.reported` lock against fresh `Head`.
- **Protocol, store & monitor (`internal/protocol/`, `internal/store/`, `rust/attn-store/`, `rust/attn-session-monitor/`, `rust/attnd/`)**:
  - Added `Session.pick_failure` (persisted in `session_runtime` via migration `1798647227822903_session_runtime_keeps_pick_failure.sql`) and `ChatDismissFailureMessage.target` (`"pick"` clears only `pick_failure` without touching standing run failures).
  - Broadcast `Session.pick_failure` to connected clients without altering `Session.state`, `turn_owed`, `turn_opened_at`, `state_since`, or phone push notifications.
- **Native app (`native/crates/attn-app/`)**:
  - Rendered the pick-failure bar above the chat composer alongside any run-failure card/bar and working indicator, with `Esc` dismissing the pick bar before any run-failure bar and without interrupting an active turn.
  - Marked sessions with `pick_failure` failed in the sidebar until cleared.

## Visual verification (C38)

Pick-failure bar above the chat composer in dark mode (collapsed), alongside the sidebar failed mark:

![Pick-failure bar collapsed in dark mode](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4a71ae34910f0876b05121b390370e2adbe122c3889da3662f1a3b1ef7c77cab.png)

Pick-failure bar expanded with failure details in dark mode:

![Pick-failure bar expanded in dark mode](https://land-feed.caketroll.cloud/m/SolenesInc/attn/fa7ec35954401670b4d941825f8f237649d979a5748c807bd1518d8ae2316155.png)

Pick-failure bar collapsed in light mode:

![Pick-failure bar collapsed in light mode](https://land-feed.caketroll.cloud/m/SolenesInc/attn/dc67865d4285d5da6013f888a96a3178204d2a3c7e107ed81c349a8c472ee9a7.png)

Pick-failure bar expanded with failure details in light mode:

![Pick-failure bar expanded in light mode](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7e62869bc435b49a24c7bbf6367d0d7ff64fdfa29df465c30c4799417989b476.png)

## Verification & review

- `make check-types`, `make check-migrations`, `make check-schema`, `make lint-harness`, `make check-native`, plus `cargo fmt --check` and `cargo clippy --locked --workspace --all-targets -- -D warnings` on `rust/` and `native/`.
- 52 named Rust unit/play/`testworld` tests (including all 6 `late_press_*` plays, 13 `switch::*` + 2 `chat_requests::*` `testworld` tests, and `pick_guards_reject_stale_refusals_and_close_on_convergence_or_hold`) + 4 native `wire::chat_failure::*` tests.
- Both named Go test lists on 4 cores (`400` in `./internal/daemon`, `3` in `./cmd/attnd`).
- Reviewed by dedicated Reviewer delegate (`s-a7rn3g`, approved with 0 P0/P1 findings) and independent fresh-reader `verify-harness`, `verify-tests`, and `verify-perf` audits (all 0 P0/P1 findings).
