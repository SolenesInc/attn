# Record release availability after offer notifications commit

## What changed and why
`TestAnInstallIsOfferedOnlyTheVersionsOfItsChannel` failed on Linux CI (`52835103405`) and reproduced locally on `b067298536` under 4×10 parallel load (`update_release_stack_test.go:274: on "release" the offers are ["attn 1.0.1-nightly.20270101.2 is available"], want ["attn 1.0.1 is available"]`).

`check_latest_release` in `rust/attnd/home/src/update_status.rs` wrote the discovered `version`, `url`, and `checked_at` into `home.updates.releases` before awaiting `offer_release`. When `update_channel` changed, `apply_setting_change` spawned `checkLatestOfChannel` and immediately called `announce_committed()`, triggering a concurrent `settings_updated` broadcast that carried the new `update_available_version` and `update_checked_at` before `offer_release` had resolved old offers or inserted the new one in SQLite. Concurrent release checks also had no serialization across `offer_release` and `releases` mutation.

The fix:
- Applies `offer_release` before writing `home.updates.releases` so no settings broadcast or `update_status` read advertises availability before SQLite notifications match it.
- Serializes the apply phase (`offer_release` + `releases` write) with `home.updates.release_apply` (`tokio::sync::Mutex<()>`), leaving the network `find_latest` call unlocked.
- Tracks `generation` and `line` on `Availability`, bumping `generation` on `update_channel` changes and gating `update_status` availability fields on `known.line == Some(self.update_line())` so superseded checks or pre-reset reads never publish stale channel state.

## Verification
- Pre-fix Linux repro (`b067298536`, `ai-sandbox`): 4 parallel workers × `-count=10` of `TestAnInstallIsOfferedOnlyTheVersionsOfItsChannel` failed in 1/4 workers (`update_release_stack_test.go:274`, pre-`offer_release` offers observed after `settings_updated`).
- Post-fix Linux verification (`e8895add37`, `ai-sandbox`):
  - `cd rust && cargo clippy --locked -p attnd-state -p attnd-home --all-targets -- -D warnings` (pass)
  - `cd rust && cargo fmt --check` (pass)
  - 4 parallel workers × `-count=20` (80/80 runs) of `TestAnInstallIsOfferedOnlyTheVersionsOfItsChannel` (0 failures)
- Pre-landing adversarial review (Correctness, Every surface, Extra machinery against `finding.md`): no findings.
