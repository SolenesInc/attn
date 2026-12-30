# Replace Bus `Result<(), String>` outcomes with typed `Handled` and `PreDrain` enums

Replaces `Bus`'s private `Result<(), String>` consumer alias with public `Handled { Done, Retry(String), Halt(String) }` and `PreDrain { Proceed, AdvanceToHead, Retry(String), Halt(String) }` enums, and fixes Fault 21 in `garden-seed-bells`.

## What changed

- `rust/attn-rt/src/bus.rs`: Added public `Handled` and `PreDrain` enums; updated `Bus::prepare`, `Bus::drain`, `Bus::deliver`, and `Bus::wake`. `PreDrain::AdvanceToHead` advances past a trim gap to `gap.head` and logs the missed event count; `Retry` preserves bounded exponential backoff and `stalled`; `Halt` records `DurableState::halted`, stops the delivery timer, releases the clock busy hold, logs once, ignores new-event signals while halted, and resumes on explicit `Bus::wake`.
- `rust/attn-rt/src/bus/status.rs`: Added `ConsumerStatus::halted` and `consumer_halted` error-level health items so Settings surfaces both stalled and halted consumers.
- `rust/attnd/{state,api,daemon}/src/daemon/features.rs` and consumers: Updated `garden-seed-bells` (`PreDrain::AdvanceToHead` on trim gap, fixing Fault 21), `analytics-mirror`, and `phone-push`.
- `.agents/skills/drive-attn/features/diagnostics.md`: Removed Fault 21's Known fault line and updated the By hand pin-alarm note.

A halted consumer resumes from the switch in Settings or a daemon restart (`attn bus enable` only writes the database, so it does not wake one; no consumer returns `Halt` today).

## Checks & review

- **C8**: 6 named `attn-rt` bus unit tests (`Handled::Done`, `Handled::Retry`, `Handled::Halt`, `PreDrain::AdvanceToHead`, `PreDrain::Retry`, `PreDrain::Halt`) pass (confirmed on `s-8zavpk`).
- **C9**: Named Rust wire test `garden_seed_bells_resumes_at_head_after_trim_and_delivers_later_bells` passes (confirmed on `s-8zavpk`).
- **C10**: `TestAGardenBellRetriesAfterACrewRosterPathFailureIsRepaired` and `make check-rust` pass with zero warnings (confirmed on `s-8zavpk`).
- **Review**: Independently reviewed by `Effect guarantees · 7-unit Orchestrator` (`s-8zavpk` note `n-yrk5mx`); addressed its two findings (removed always-empty `ConsumerJson::halted` from `rust/attnd/commands/src/bus.rs` and updated commit message to say Settings). `verify-tests` and `verify-docs` clean.
