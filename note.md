# Landing Note — `s-8py4kf`: Waiver-Collapsing Primitives

## Commits (3 atomic, individually building commits on `origin/main` `8cf7baad65`)

1. `de999f60d0` — **Add `attn_rt::realtime` and collapse real-clock I/O and process waivers**
   - Adds `rust/attn-rt/src/realtime.rs` (`io_timeout`, `io_timeout_at`, `io_sleep`, `io_sleep_until`, `io_interval`, `io_interval_at`, `poll_until`, `stopwatch`, `now`, `wall_now`, `cli_now`) and deterministic `#[tokio::test(start_paused = true)]` tests in `rust/attn-rt/tests/realtime.rs`.
   - Keeps raw `std::time::{Instant::now, SystemTime::now, SystemTime::elapsed}` and `tokio::time::*` banned in `rust/clippy.toml` with reasons updated to name `attn_rt::realtime`.
   - Collapses 111 net `#[expect(clippy::disallowed_methods)]` waivers across `rust/`.

2. `78abafab24` — **Add `EphemeralFact` and `publish_ephemeral` to collapse non-store fact waivers**
   - Adds closed enum `attnd_base::daemon::ephemeral_fact::EphemeralFact` (no open-string fact-name escape hatch) and `Daemon::publish_ephemeral` / `publish_ephemerals` with a single internal waiver in `attnd-daemon/src/bus.rs`.
   - Uses `attn_harness::runtime::{RuntimeCore, session_runtime_fact}` in `EphemeralFact::MonitorRuntimeObservation`.
   - Consolidates shared fact name constants (`BACKUP_WRITTEN`, `SEED_WAIT_VIEW_CHANGED`, `GITHUB_HOST_ADDED`, `GITHUB_HOST_REMOVED`, `RATE_LIMITED`, `GIT_OPERATION_STARTED`, `GIT_OPERATION_FINISHED`) in `attnd_base::daemon::facts` so publishers and subscribers share one definition.
   - Imports `EphemeralFact` (and `MonitorRuntimeFactKind`) via `use` at every call site.
   - Preserves byte-identical fact names, subjects, and serialized JSON payloads; keeps store-backed facts on the `publish_fact`/`publish_facts`/`publish_fact_with` outbox ban; updates `rust/clippy.toml` reasons.
   - Collapses 40 net `#[expect(clippy::disallowed_methods)]` waivers (41 non-store call sites migrated; `app_server_host.rs:369` retained as a waiver because adapters supply their own snapshot fact names).

3. `143ce0fe57` — **Add profile-safe `WsHub` helpers and collapse `ws.clients` waivers**
   - Adds `clients_of`, `trusted_clients_of`, `clients_of_profiles_or_machine_links`, `newest_trusted_client_of`, `send_each_shown_profile`, `for_each_shown_profile`, `visit_shown_profiles`, and `broadcast_home_wide` on `attnd_base::daemon::websocket::WsHub`.
   - `send_each_shown_profile` re-checks `client.selected_profile() == profile` after `build(profile.clone()).await` before calling `send`, preventing stale cross-profile delivery if a client switches profiles while an earlier or current profile's message is being built.
   - Keeps raw `WsHub::clients` and `WsHub::newest_client_matching` banned in `rust/clippy.toml` with reasons updated to name the new helpers.
   - Migrates 24 call sites preserving exact client recipients, collapsing 24 `#[expect(clippy::disallowed_methods)]` waivers (6 legitimate non-sending/fallback/snapshot-dispatcher waivers remain).

## Verification Receipts

- `make check-rust`: **ok** (`feature-drift ok`, `attnd-unit-tests ok`, `attnd-crates ok`, `saved-paths ok`, `silent-drops ok`, `rustfmt ok`, `clippy ok` with `-D warnings` and `unfulfilled_lint_expectations` denied).
- `attn-rt --test realtime` (2 named tests) and 4 targeted `scripts/testworld.sh` tests (`settings`, `outposts`, `document_profile`, `bus_trim_recovery`): all **ok**.
- Net waivers removed: **-175** (exceeding the 150 bar).
