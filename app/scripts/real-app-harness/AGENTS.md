# Real-app harness

Packaged-app scenarios. Set up an instance per
[instances](../../../docs/internal/instances.md) and run commands from the
repository root.

## Running

- On one display, scenarios run serially:
  `pnpm --dir app run real-app:serial-matrix`. A second run waits for the lock.
  On a shared Mac, invoke a focus-free scenario directly.
- On Linux, `pnpm --dir app run real-app:parallel-matrix -- --workers N` runs
  N serial matrices at once, each on its own Xvfb display against its own
  instance (`acc1`..`accN` by default; `--instance-prefix` changes it). Install
  each instance from the checkout first: `make install INSTANCE=acc1`, and so
  on. A run holds its instances until it ends, so a second run that needs one
  waits. Each run writes its workers' output to
  `<artifacts>/parallel-<time>/w<k>/`, so earlier runs' evidence stays. Each
  run replaces the combined `<artifacts>/last-matrix.json` and
  `matrix-digest.txt`.
- The instance comes from `ATTN_HARNESS_INSTANCE`, then `ATTN_INSTANCE`, then `dev`.
  An `--app-path` that names another instance is refused. Production needs an
  empty `ATTN_HARNESS_INSTANCE=`, `--run-against-prod`, and explicit approval.
- Install the current checkout first; a stale build fails its fingerprint check.
- `land` (via `scripts/land-gate.sh`) runs each native app scenario a landing
  adds or changes on CI's Linux before the push, through the Acceptance soak
  workflow, or on the clone's
  [landing runner](../../../docs/internal/linux-runner.md#landing-runner). When the landing also
  changes product code, it runs the scenarios listed by each feature file the
  landing changes in `.agents/skills/drive-attn/features/`.
- Hunt CI flakes with
  `gh workflow run acceptance-soak.yml --ref main -f scenarios=<ids>`.
  `scripts/ci-flake-report.sh` ranks failing tests across CI history.
- Linux VM: `pnpm --dir app real-app:linux provision`
  ([linux-runner](../../../docs/internal/linux-runner.md)). Run repeat runs,
  soaks and reproductions on `attn-linux` with `--provider ssh --target attn-linux`,
  never on the landing runner, which landings queue for.
- Platform skips go in the catalog entry as `skipOn` with a reason. A product
  failure on Linux is a finding, not a skip.

## Writing scenarios

- New scenario files get a `scenarioCatalog.mjs` entry. `scenario-durations.json`
  weighs each scenario for the shard plan. Give a new scenario a weight by hand
  until CI has run it, then regenerate the file from CI's receipts.
  `scripts/ci-flake-report.sh` downloads them into its cache, and its report
  output is not needed here:
  `scripts/ci-flake-report.sh --format json >/dev/null && node app/scripts/real-app-harness/measure-scenario-durations.mjs`.
  CI's shards run on Linux, so a scenario Linux skips keeps its hand weight.
- A scenario shares its instance with the scenarios before it in the shard, and
  which ones those are changes with the recorded durations. Leave no tile behind,
  and do not drive onto a desktop the scenario did not make. Before changing a
  setting, directly or through a key such as the sidebar's width step, queue its
  restore with `queueDaemonSettingRestore`. After each scenario the serial
  matrix puts back every stored setting the scenario changed, and fails the
  scenario when that changes a value the daemon shows.
- `profileCommand` awaits `profile_action_result`; CLI commands such as
  `terminal_move` use their CLI response contract instead.
- Drive the app like a user, through `createWindowDriver({ appPath, client })`.
  It returns a `NativeAppDriver`, whose input goes through the app's automation
  server: it takes no focus and leaves the pointer alone on both platforms. The
  driver finds, places and captures the window with the platform driver; a
  capture first waits for the automation action `drawn`, so it shows what the
  last read saw.
  Shared-Mac runs keep the parked launch and never use activation or physical
  input. See the
  [drive-attn launch rules](../../../.agents/skills/drive-attn/SKILL.md#launch).
- The harness sets `ATTN_HARNESS_ALWAYS_ON_TOP`, so the app's windows float
  above other windows. On macOS the app then parks its main window at the right
  edge of the rightmost screen, even behind a locked screen.
  `ATTN_HARNESS_PARK_VISIBLE_PX` sets how many points stay showing. The app
  parks the window again after anything moves or resizes it, a display change,
  a drag or `set_window_bounds` included. So `set_window_bounds` sizes the
  window but ignores `x`. A launch whose window does not park quits the app
  and fails. Setting either variable to 0 leaves the window where it opens, for
  a scenario on a dedicated display or a person who wants to watch the app.
- While the screen is locked, macOS Accessibility shows no app window. The
  window server lists a window opened during the lock shrunk toward the screen's
  centre. Neither gives the window's position, so read it from the app's
  `get_window_bounds`.
- Point every pointer action at a target, an element's key or its role and
  name: `driver.click`, `hover`, `drag` and `typeInto` take one, and `at` aims
  at a fraction of the box. The app waits for the element to show and stop
  moving and scrolls it into view, so a scenario never measures geometry or
  waits for an animation before acting. A press replies with a receipt, and the
  driver fails the step when the press landed elsewhere; pass
  `{ allowMiss: true }` when that is the point. Every reply comes after the app
  handled the input, so the next read sees its effect.
  Read `native/crates/attn-automation/src/` for the full action and `state`
  slice schema behind `waitFor`, `state`, `tree`, `atRest`, `pressKey`, `run`
  and the rest, and [Native app](../../../docs/internal/native-app.md#automation)
  for targeting and wait rules.
- `scenario-native-sidebar-session.mjs` is the smallest example.
- A scenario that needs real focus or system input, such as Quick Capture's
  global shortcut, takes the platform driver from `appPlatform.createWindowDriver`
  and runs on a dedicated display.

### Agents, clocks and verdicts

- Scenarios built on `createScenarioRunner` launch the mock agent for `claude`
  and `codex`. Script its turns with `writeMockAgentFixture` in the session cwd
  before launch; no fixture means a silent agent. A mock `claude` also plays
  attn's Claude Code mod, so a ring reaches it as it reaches a real Claude
  ([drive-attn](../../../.agents/skills/drive-attn/SKILL.md#drive) says what the
  mock does with it). For `sigma` they launch the
  mock Sigma server, which plays recorded timeline runs that
  `writeMockSigmaFixture` puts in the session cwd, one per submitted prompt. It
  serves under the daemon's tool home, so a Sigma scenario turns on
  `sigma_enabled` and restarts the daemon with its own short
  `ATTN_TOOL_HOME`, as `scenario-native-chat-talk.mjs` does. For
  `claude-chat` they launch `mockAcpAgent.mjs`, an ACP agent whose header
  says what it answers; a scenario turns on `chat_agents_enabled`, as
  `scenario-native-acp-chat.mjs` does. Real providers need
  `allowRealAgents` and a reason.
- In those scenarios the agent tripwire fails any real agent or headless model
  task. `allowRealAgents: ['codex']` exempts only the named agents; `true`
  exempts every agent and turns headless tasks back on. `mockModelCalls: true`
  keeps every agent mocked and turns headless tasks on, and the mock answers
  each `claude --print` task from `writeMockModelCalls` (`agentTripwire.mjs`):
  the first call whose `includes` the prompt holds, held until its `release`
  file exists.
- Those scenarios talk to the mock GitHub (`scripts/mock-github.mjs`) on
  non-production instances; production keeps the real github.com. Seed custom
  PRs through `/__control/seed`.
- Hand-run scripts outside `createScenarioRunner` have none of these guards and
  may launch real providers; read one before running it.
- Build child environments with `instanceCliEnv`, never `{ ...process.env }`.
- A scenario that waits on a daemon timer, such as an outpost's liveness
  timers or an automation schedule, steps that daemon with `stepClock` instead
  of waiting. Supply each clock's `env` through the daemon's child environment
  or the app's `launchEnv`; quit the old app before stopping its daemon so
  relaunch picks up that environment. Stop the daemons before closing their
  clocks. A stepped daemon's transcript watchers poll only when its clock
  advances.
  - Outpost scenarios advance around observed bridge states. Await a fresh
    timer registration by its name, such as `bridge-retry`, before advancing an
    asynchronous retry or a dial whose answer is deliberately held. To check
    a connecting notice, hold new requests at the fake SSH boundary and release
    them once the check is done; a paused daemon's health check rejects new
    connections.
  - Heartbeats follow the stepped clock: a daemon sends one when its clock
    passes the heartbeat interval, and answers each one it receives at once.
    Advancing the home past `bridge-stall` while the outpost is stopped
    stalls the bridge. The outpost answers that step's heartbeat when it
    continues, which clears the stall. Stop an outpost with
    `ssh.pause(destination)` and then SIGSTOP, and continue it with SIGCONT
    and then `ssh.resume(destination)`: `kill()` returns before the process
    stops, and an outpost still running answers the stall's own heartbeat
    within a millisecond.
  - Schedule ticks follow the Go wire tests: `awaitIdle`, `advance('1m')`,
    `awaitIdle`, then read the result. `awaitIdle` returns once the daemon's
    job runner has finished what the tick started.
- Take verdicts from the screen, the protocol, or the CLI, not the daemon DB;
  see [Testing](../../../docs/internal/testing.md#scenario). Read the DB, when a
  scenario must, through `queryDaemonDb`. Resolve pane ids from app state.
- Signal only PIDs from the automation manifest or spawned processes. Keep
  OS-specific behavior in `platform.mjs`.

## Reading results

- The verdict is the last `ATTN_VERDICT ` stdout line (hand-run scripts may not
  print one); `summary.json` has the rest.
- A scenario saves what the open app showed when a step failed, before cleanup
  closes it, through `runner.registerFailureEvidence`: most register
  `driver.screenshot` as `failure-native.png` and `driver.tree()` as
  `failure-tree.json`.
- Check the accessibility tree and window screenshots before diagnosing.
- Linux needs `xvfb-run`, `xdotool`, `xclip`, `sqlite3`, `fish`, `bash`, `zsh`
  and `nvim`.

## Harness tests

`pnpm --dir app test` runs the harness's own `*.test.mjs` with `node --test`.

## Recordings

Record a non-production instance and check clips for private data before publishing:

```bash
./scripts/pr-evidence.sh record --instance <name> --seconds 20 --out clip.mp4
./scripts/pr-evidence.sh publish clip.mp4
```

`ATTN_HARNESS_RECORD=1` records scenario segments. Recording is macOS-only.
