# Native app

The desktop app lives in `native/` (its own Cargo workspace on attn's
[Rune fork](rune-fork.md), pinned to `rust-toolchain.toml`).

## Builds and worktree caches

- Build output lives in the checkout's `native/target`. Do not set Cargo's
  `build-dir`: where `cargo` runs through mbx, mbx makes `native/target` a link
  into its own store and removes old builds within a disk budget, but only when
  no `build-dir` is set. Never delete another checkout's build directory while
  builds may run.
- Checkouts from before 2026-12-26 build in
  `~/.cargo/attn-native-build/<checkout path>/native`. The daemon deletes such a
  directory once its checkout is gone, after each worktree removal and each
  worktree sweep.
- Wire tests run on Rune's windowless `Runtime` using bundled fonts only, and
  act as macOS on every host unless `RUNE_PLATFORM=linux` is set. Run
  `scripts/native-wire-as-linux origin/main` to run changed wire tests acting as
  Linux, as `land` does. On a Mac it leaves the tests that need a Linux keyboard
  to CI.

## UI rules and colors

- Build views from `attn_ui::blocks` and `attn_ui::system` controls. Add missing
  controls or blocks to `attn-ui` with a gallery story and a rule test in
  `attn-ui/tests/ui/rules.rs` or `chrome_rules.rs`.
- Do not clone a `Kit` and mutate its public fields in views (Clippy cannot
  catch field mutation on a cloned `Kit`).
- Color scheme files live in `internal/colors/schemes`.

## Visual and accessibility diffs

- **State sheets** (every `attn-ui` control and block, no window or VM):
  `cargo run -p attn-ui --example state_sheets -- /tmp/sheets [prefix]`.
- **Screenshot tour & a11y diff** (`attn-app/examples/screenshot_tour.rs`,
  offscreen GPU renderer, writes `cost.tsv`, `clips.tsv`, `overlaps.tsv`, and
  `a11y/*.tsv`):

  ```sh
  scripts/native-screenshot-tour shoot /tmp/tour/base origin/main
  scripts/native-screenshot-tour shoot /tmp/tour/after
  scripts/native-screenshot-tour diff /tmp/tour/base /tmp/tour/after /tmp/tour/diff
  scripts/native-a11y-diff /tmp/tour/base /tmp/tour/after
  ```

  Use `--only '<glob>'` while iterating, `--scheme <id>` for another scheme,
  and `--window 800x600 --text 1.5 --long` for worst-case overflow checks.
  Shoot both sides of a diff on the same machine so GPU pixels match, and run
  the full tour (without `--only`) before reporting a clean diff.

## Automation

`attn-automation` serves newline-delimited JSON over loopback TCP
(`{id, token, action, payload}` → `{id, ok, result, error}`). Inspect
`native/crates/attn-automation/src/` for the full action and `state` slice
schema.

- **Targets** match by `{"key": "..."}` or `{"role": "...", "name": "..."}`
  (using roles from `tree`). Combining `key` and `name` matches only while the
  element carries that name. Pointer actions wait for the target to appear and
  stop moving, scroll it into view, and return a hit receipt.
- **Waits** (`wait`, `at_rest`, `state` with `includes` on a `terminal:<id>`
  slice or `expect` on any slice) time out after 30 s (`timeout_ms` overrides).
  Name every field you assert in `expect` so the wait is the assertion.
- **`drawn`** returns once the window has drawn the runtime's latest commit, as
  `shot` waits before it captures. A capture from outside the app shows the
  state a read saw only after it (`NativeAppDriver.screenshot` calls it). A
  covered or minimized window draws nothing, so the wait times out.
- **Hosts:**
  - Named instances (or `ATTN_AUTOMATION=1`) write `debug/ui-automation.json`
    in the app's data dir (macOS Quick Capture writes
    `debug/ui-automation-capture.json` beside it).
  - Headless for Go stack tests (`Stack.StartNativeApp`): runs in CI under
    `Native / ubuntu-24.04`, not Daemon jobs.
  - `shot` captures in-process on macOS and requires Screen Recording permission;
    without it, capture the platform window id from `native_windows`.
