## Why

`attn-app` features previously guarded stale in-flight replies with ad-hoc per-panel counters (`epoch`, `profile_switches`, `tenure`, `Host.latest`). Rapid typing in the Machines filter also sent a new full process listing request per host on every keystroke, queuing overlapping daemon requests (Fault 16).

## What changed

```mermaid
flowchart LR
    Call["Feature calls state.ask_scoped(Scope { profile, slot }, ...)"] --> Cancel["SlotKey cancels older waiting/deferred entry"]
    Cancel --> Send{"daemon.send"}
    Send -- "Ok" --> Wait["waiting[id] stores Scope"]
    Send -- "Err" --> Defer["deferred queues NotSent with Scope"]
    Wait --> Deliver["deliver_matched checks ProfileGen"]
    Defer --> Deliver
    Deliver -- "profile != current_profile_gen()" --> Drop["Drop silently (0 mutations)"]
    Deliver -- "matches" --> Run["Invoke callback"]
```

- **`native/crates/attn-app/src/requests.rs`**: Added `ProfileGen`, `SlotKey` (5 active variants: `MachineProcesses(String)`, `NotificationsList`, `NotificationsLeaving(String)`, `AutomationsList`, `AutomationsRuns(i64)`), `Scope`, `Requests::cancel_slot`, `State::ask_scoped`, `State::ask_scoped_as`, `deliver_matched`, and `deliver_direct`.
- **`native/crates/attn-app/src/lib.rs`**: Added `profile_gen: ProfileGen` to `State`, advancing on `profiles.selected` change in both main window `bind` and pop-out `take_shared_snapshot`.
- **`native/crates/attn-app/src/machines/{mod,processes}.rs`**: Replaced `Host.latest` with single-flight `in_flight`/`dirty` coalescing on `SlotKey::MachineProcesses(host)` + `ProfileGen`. Rapid edits keep at most one request in flight per host, ignore superseded replies, and issue one follow-up for the latest filter; `poll(..., None, ...)` cancels host slots. Removed the resolved Fault 16 Known fault line in `.agents/skills/drive-attn/features/machines.md`.
- **`native/crates/attn-app/src/notifications/{mod,leaving}.rs`**: Removed manual `Panel.epoch`, `Panel.profile_switches`, `Leaving.epoch`, and `leaving::answered`; migrated reads, `Act::Retry`, and `leaving::keep` onto `ask_scoped`, called `cancel_slot(&SlotKey::NotificationsList)` on close, and cleared `panel.retrying` on profile switch.
- **`native/crates/attn-app/src/automations/{mod,commands}.rs`**: Removed `Automations.tenure` and `ask_in_tenure`; migrated `list`, `read_runs`, `set_enabled`, `run` (via `ask_scoped_as` preserving its idempotency key), `commands::read`, and `commands::stop` onto `ProfileGen`/`SlotKey` scoping.
- **`native/crates/attn-app/tests/wire/{machines,automations}.rs`**: Added named regression tests for Fault 16 (C6) and `ProfileGen` drops on main and pop-out windows (C7, including verification that the pop-out tile resumes polling after the switch).

## Verification

- `RUST_MIN_STACK=8388608 cargo test --locked -p attn-app --test wire -- --exact` on 12 named tests across `machines`, `automations`, and `notifications`: 12/12 passed in 0.58s.
- `make check-native`: passed with zero warnings (`clippy-allows`, `color-policy`, `host-reads`, `test-key-labels`, `feature-drift`, `rustfmt`, `clippy`).
- Reviewed and approved by Effect guarantees · 7-unit Orchestrator on `s-1t7y9b` (`C5`, `C6`, `C7` confirmed).
