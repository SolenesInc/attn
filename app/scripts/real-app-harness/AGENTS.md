# Real-app harness

Packaged-app scenarios. Set up an instance per
[instances](../../../docs/internal/instances.md) and run commands from the
repository root.

## Running

- Serial on one display: `pnpm --dir app run real-app:serial-matrix` (a second
  run waits for the lock; on a shared Mac, run a focus-free scenario directly).
- Parallel on Linux: `pnpm --dir app run real-app:parallel-matrix -- --workers N`
  runs N serial matrices on separate Xvfb displays against `acc1`..`accN`
  (`--instance-prefix` changes the prefix; install each instance first). Output
  goes to `<artifacts>/parallel-<time>/w<k>/` and updates `<artifacts>/last-matrix.json`
  and `matrix-digest.txt`.
- Instance precedence: `ATTN_HARNESS_INSTANCE`, then `ATTN_INSTANCE`, then `dev`.
  Production requires empty `ATTN_HARNESS_INSTANCE=`, `--run-against-prod`, and
  explicit approval.
- Hunt CI flakes with
  `gh workflow run acceptance-soak.yml --ref main -f scenarios=<ids>` and
  `scripts/ci-flake-report.sh`. For Linux runs and the diagnostic runner rule,
  see [linux-runner](../../../docs/internal/linux-runner.md).
- Platform skips go in `scenarioCatalog.mjs` as `skipOn` with a reason. A
  product failure on Linux is a finding, not a skip.

## Writing scenarios

- Give a new scenario a hand weight in `scenario-durations.json` until CI runs
  it, then regenerate from CI receipts:
  `scripts/ci-flake-report.sh --format json >/dev/null && node app/scripts/real-app-harness/measure-scenario-durations.mjs`.
  Linux-skipped scenarios keep their hand weight.
- Scenarios share an instance within a shard. Leave no tile behind, stay on the
  desktop you created, and register any changed setting with
  `queueDaemonSettingRestore`.
- `profileCommand` awaits `profile_action_result`; CLI commands such as
  `terminal_move` use their CLI response contract.
- Drive the app through `createWindowDriver({ appPath, client })`
  (`NativeAppDriver` uses the automation server with no focus or pointer input).
  See [Native app](../../../docs/internal/native-app.md#automation) for target,
  wait, and `drawn` semantics, and
  [drive-attn](../../../.agents/skills/drive-attn/SKILL.md#launch) for parked
  launch rules. `scenario-native-sidebar-session.mjs` is the smallest example.
- Parked macOS windows (`ATTN_HARNESS_ALWAYS_ON_TOP` / `ATTN_HARNESS_PARK_VISIBLE_PX`)
  re-park after any move, resize, or `set_window_bounds`, so `set_window_bounds`
  sizes the window and ignores `x`. Set either variable to `0` on a dedicated
  display to leave the window unparked.
- While the screen is locked, macOS Accessibility shows no window and the window
  server shrinks newly opened windows toward screen center; read bounds from the
  app's `get_window_bounds`.
- Scenarios that need real focus or system input (such as Quick Capture's global
  shortcut) take `appPlatform.createWindowDriver` on a dedicated display.

### Agents, clocks, and verdicts

- `createScenarioRunner` mocks `claude`, `codex`, and GitHub (`scripts/mock-github.mjs`,
  custom PRs via `/__control/seed`) and arms `agentTripwire.mjs` against real
  agents and headless tasks. Script turns with `writeMockAgentFixture` in the
  session cwd; for chat sessions enable `chat_agents_enabled` (see
  `scenario-native-acp-chat.mjs`). Pass `allowRealAgents` (with a reason) to
  exempt agents, or `mockModelCalls: true` + `writeMockModelCalls` to run
  headless tasks against mocks. Hand-run scripts outside `createScenarioRunner`
  have none of these guards.
- Step daemon timers with `stepClock` instead of waiting. Pass each clock's
  `env` to the daemon or app `launchEnv` (quit the old app before stopping its
  daemon so relaunch inherits it), and stop daemons before closing clocks. A
  stepped daemon's transcript watchers poll only when its clock advances.
  - Outpost scenarios: await a fresh timer registration (such as `bridge-retry`)
    before advancing an async retry or held dial. To check a connecting notice,
    hold new requests at the fake SSH boundary. Pause an outpost with
    `ssh.pause(destination)` then `SIGSTOP`, and resume with `SIGCONT` then
    `ssh.resume(destination)`: `kill()` returns before the process stops, so an
    unpaused outpost answers the stall heartbeat within a millisecond.
  - Schedule ticks: `awaitIdle`, `advance('1m')`, `awaitIdle`, then assert.
- Take verdicts from the screen, protocol, or CLI, not the daemon DB (see
  [Testing](../../../docs/internal/testing.md#scenario)). When a scenario must
  read the DB, use `queryDaemonDb`. Resolve pane IDs from app state.
- Keep OS-specific behavior in `platform.mjs`.

## Reading results and tests

- The verdict is the last `ATTN_VERDICT ` stdout line; `summary.json` holds the
  rest. Register failure screenshots/trees via `runner.registerFailureEvidence`.
- Linux needs `xvfb-run`, `xdotool`, `xclip`, `sqlite3`, `fish`, `bash`, `zsh`,
  and `nvim`.
- `pnpm --dir app test` runs the harness's own `*.test.mjs`.
- Recordings (macOS-only): see `./scripts/pr-evidence.sh --help` (check clips
  for private data before publishing); `ATTN_HARNESS_RECORD=1` records scenario
  segments.
