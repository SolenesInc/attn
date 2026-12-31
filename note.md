## What changed

Fixed a race in `rust/attn-network/src/codenav/manager.rs` (introduced in `690cfceb2e`, bug `d423f0a`) where `Manager::start` set `Held.state = State::Starting` before `launch` searched for the language server binary. When a second `need` (such as review warm-up) re-ran a search for a missing server, a concurrent reader could observe `State::Starting` while `locate` ran and never receive a follow-up change notification once `locate` returned `State::Missing` again.

- Added `launching: bool` to `Held` to deduplicate concurrent searches while preserving the last settled `(state, detail)` during `locate`.
- Transitioned to `State::Starting` only once the program is found (before `prepare` or when `Server::start` succeeds), and cleared `launching` under `entry.held.lock()` on every exit path before cancelling `start.settled`/`start.launched` or notifying documents.
- Added the `codenav-locating` pause point and Rust regression test `rust/attn-network/tests/codenav_missing.rs`.

## Verification

- **Reproduction before fix (Linux `ai-sandbox`, `ce75a24c62`):** With `forced-delays.diff` (from `s-m7n6dk`), `TestASetupRefusesASecondAgentWhileItLaunchesKeepsItsAgentWhenTheAppThatAskedDropsAndStartsAnotherOnceItIsIdle` timed out at 60.37s with `desktop_tile_content` stuck on `starting` while `nav status` reported `missing`.
- **Regression test before/after fix:** `cargo test --locked -p attn-network --test codenav_missing a_missing_language_server_stays_missing_while_a_second_search_runs` failed before the fix (`left: Starting, right: Missing`, 0.04s) and passed after the fix (0.20s; 10/10 in 0.04-0.05s in `verify-tests`).
- **Targeted tests & lint:**
  - `cargo clippy --locked -p attn-network --all-targets -- -D warnings` clean; `rustfmt --edition 2024 --check` clean.
  - `codenav_cancel` and 4 targeted `conversations` codenav tests passed.
  - 4 targeted Go daemon wire tests passed (`TestALanguageWithNoServerIsMissingAndTheReviewStillReads`, `TestAPrepareRunsBeforeTheServerStartsAndAgainOnlyOnceItsInputsChange`, `TestTheSetupKeyStartsAnAgentWithTheBriefAndANavCheckPassingOnlyOnADefinitionElsewhereMakesTheShownReviewReady`, `TestASetupRefusesASecondAgentWhileItLaunchesKeepsItsAgentWhenTheAppThatAskedDropsAndStartsAnotherOnceItIsIdle`).

## Pre-landing review

- `verify-tests` subagent: no findings (10/10 pass, confirmed failure on reverted bug in throwaway worktree).
- Adversarial reviewer (`finding.md`): no findings across correctness/concurrency, every surface, and extra machinery.
