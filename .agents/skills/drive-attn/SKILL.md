---
name: drive-attn
description: Drive attn's CLI, daemon and app on a non-production instance the way people and agents use them. Use to check a change to attn live before calling it done, to run a feature's checks, or to find every way into a feature (keys, palette, CLI, the prompts agents read, triggers), how it differs by context, and its traps.
---

# Drive attn

This skill is for maintainers: the agents and people changing attn. Use it to
start attn on a named instance, drive a feature through each way in, and keep
the proof. `docs/internal/instances.md` and
`app/scripts/real-app-harness/AGENTS.md` hold the detail. This file holds the
commands you need at hand.

Keep production out of every run. Never point a daemon, app, recipe, harness
or test at `~/.attn` or the production app. For a feature that needs
realistic data, copy the data out read-only. Use the `attn` on `PATH` only
for your own garden work on your stake, from your own session, as
[Evidence](#evidence) shows and `AGENTS.md` allows. Stop a process
yourself only by a PID you captured when you started it, never any other
process. The run stops its own helpers and cleans its instance, as
[Cleanup](#cleanup) describes.

## Launch

From the repository root, run `make build build-pty-host`. Pick a fresh name
(`[a-z0-9][a-z0-9-]{0,15}`), not `dev`, which is shared. Give `run.sh` the
whole recipe as one Bash script. For CLI and protocol work:

```bash
.agents/skills/drive-attn/scripts/run.sh mycheck '
  ./attn daemon ensure
  wsctl list
'
```

For the full app, run `pnpm --dir app install` once first: `bridge --launch`
imports `ws` from `app/node_modules`. On Linux, `--display` gives the run its
own Xvfb display using `xauth` and `mcookie`. When two apps share a display,
the app behind stops drawing.
Check that `bridge native_windows` lists `main`.

```bash
.agents/skills/drive-attn/scripts/run.sh mycheck --display '
  make install INSTANCE="$ATTN_INSTANCE"
  bridge --launch --wait-ready ping
  bridge native_windows
  "$(./attn instance resolve --field appDaemon)" preflight --agent claude
  drive palette
'
```

Linux needs a systemd user session and `pidwait`. For an Android emulator,
add `--emulator <avd>` after `--display` or use it alone. It needs `socat`,
user namespaces for the private scratch files and the SDK in `$ANDROID_HOME`
(default `~/Android/Sdk`). The run starts a read-only copy of the virtual
device and a private adb server. It waits for Android to finish booting and
sets `ANDROID_SERIAL` and `HANDSET` to the emulator's serial. To borrow a
running phone, omit `--emulator` and set `ANDROID_SERIAL` before `run.sh`.
The run leaves the borrowed phone and its adb server alone.

The quoted commands run in the **instance shell**, with `set -e`. For a
longer recipe, pass `'. /path/to/recipe.sh'`. The shell selects the instance,
clears inherited session and analytics variables, starts mock GitHub and
sets up a scratch `ATTN_TOOL_HOME` with `drive`, `wsctl` and `bridge`. It
selects mock agents or absent scratch paths and turns headless tasks and
keychain off. A real `claude` or `codex` still uses your own home unless
wrapped as in [features/agent-tools.md](features/agent-tools.md) and signed in
via [Sign in to real accounts](#sign-in-to-real-accounts).

Keep the run in the foreground for the lifetime of the check. While it runs,
a second shell can use the same instance and display:

```bash
. /tmp/drive-attn-mycheck.env && wsctl list
```

The prefix stops the command if the file is gone. Without it, `./attn` can
act on production. Put launches in the run itself: a process started in a
second shell belongs to that shell. Append variables for the next command
or `drive` to `$DRIVE_ENV` as [features/README.md](features/README.md) shows.
The commands below and in the map run in the instance shell.

On macOS, omit `--display` and use the [headless VM](../../../docs/internal/macos-vm.md)
for windows. `--launch` starts the app with the instance shell's environment.
The windows float above other windows, so the app parks its main window at
the edge of the screen. The
[real-app harness guide](../../../app/scripts/real-app-harness/AGENTS.md) says
how the app parks it.

Keep that parked launch on a shared Mac. Never activate or unpark the window,
set `ATTN_HARNESS_PARK_VISIBLE_PX` or `ATTN_HARNESS_ALWAYS_ON_TOP` yourself, or
send physical input. The forbidden actions include `open`, `make run`,
`activateApp`, `osascript ... activate`, `cliclick` and the driver's `menu`.
Use `bridge key` for menu shortcuts. An input failure is a bridge or harness
bug to diagnose, not permission to take focus. So is a launch that quits
because the window did not park. A scenario that requires activation or system
input needs a dedicated display. Such a scenario cannot prove a shared-Mac
recipe.

On macOS, `make run INSTANCE=<name>` opens the app through Launch Services,
which does not pass the env file's exports to the app. On a shared Mac, launch
with `bridge --launch` instead. If the daemon started without those exports
(the doctor shows a real agent's executable), or a recipe needs another
variable in the daemon's environment, do these steps in order:

1. Quit the app with `./attn instance stop-app`.
2. Stop the daemon with
   `"$(./attn instance resolve --field appDaemon)" daemon stop`.
3. Append the missing `export` line to `$DRIVE_ENV` and run `. "$DRIVE_ENV"`.
4. Launch again with `bridge --launch --wait-ready ping`.

## Sign in to real accounts

A recipe that runs a real Claude Code or agy signs the
instance's tool home in to the user's test accounts. Never copy your own
sign-in into a tool home. `ATTN_TEST_ACCOUNTS` names the command that signs a
tool home in, by the same name on every machine the recipe runs on. Set it in
your own environment: attn never sets it.

```bash
.agents/skills/drive-attn/scripts/sign-in.sh $ATTN_TOOL_HOME claude agy
```

`scripts/sign-in.sh` runs `$ATTN_TEST_ACCOUNTS install` for each provider and,
for `claude`, writes `<tool home>/bin/claude` (point `ATTN_CLAUDE_EXECUTABLE`
at it). The wrapper also hands the test account's token to runs that skip user
settings, such as background tasks and model calls. For `agy`, still run from a wrapper per **agy, OpenCode and Pi over
ACP** in [features/harnesses.md](features/harnesses.md), or `agy` reads and can
overwrite your keyring sign-in. For an outpost's tool home, use
`outpost.sh --sign-in <provider>` ([features/outposts.md](features/outposts.md)).

If `ATTN_TEST_ACCOUNTS` is unset, the script says so and exits 1. Stop the
recipe there. If the command reports that a provider has no sign-in, ask the
user to run `$ATTN_TEST_ACCOUNTS enroll <provider>`, with the command written
out. Ask the user about accounts only then. Never sign a test account out. A
recipe that drives a sign-out signs in to a provider of its own first.

Claude Code takes an Anthropic profile (`~/.config/anthropic`, found through
`ANTHROPIC_CONFIG_DIR`, `XDG_CONFIG_HOME` or `HOME`) before its own sign-in,
whatever `CLAUDE_CONFIG_DIR` says, and `claude auth logout` leaves it. Every
Claude Code a recipe runs on a scratch `CLAUDE_CONFIG_DIR` also needs a
scratch `ANTHROPIC_CONFIG_DIR`, or it runs on your own profile. The test accounts have no
Codex provider: [features/agent-tools.md](features/agent-tools.md) says what
its Codex steps use.

## Doctor

The doctor is one read-only check. With the app installed, run it through the
instance's own binary. `appDaemon` is a file inside the installed app, so the
command fails with `no such file or directory` on a daemon-only instance.

```bash
"$(./attn instance resolve --field appDaemon)" preflight --agent claude
```

The check must report `PASS` overall, with `routing.daemon instance=<name>`,
`protocol.cli_app` and `protocol.app_daemon` (the installed app, CLI and
daemon speak one protocol), `tool.mockAgent.mjs` (the daemon launches the
mock, not a real Claude) and `headless.tasks daemon headless tasks off`.
Most verbs, `seed`, `agent`, `daemon` and `preflight` among them, also print
`[attn instance=<name> ...]` on stderr. On those verbs, no banner means no
instance is selected. `./attn instance` shows the selection instead. To check
the build, run `version --json` on the same binary and compare its
`sourceFingerprint` with the output of `bash scripts/source-fingerprint.sh`
for your tree. The two must match. For the app's own build, compare
`bridge state '{"of":"build"}'` with
`bash scripts/source-fingerprint.sh --app native`. For a daemon-only instance,
run the check through `./attn`:

```bash
./attn preflight --agent claude
```

The two `protocol.` checks fail because no app is installed, so the check
prints `FAIL (2 failed, 0 warnings)` and exits 1. Everything else must pass.

## Drive

| Harness | Entrypoint | Reaches | Cannot reach |
| --- | --- | --- | --- |
| `./attn <verb>` in the instance shell | A person's own shell. Agents, for verbs that need no session | Every CLI verb, `--json` output, exit codes | The app. Verbs that act as a session, such as `seed tend`, `seed watch` and `terminal`, refuse without one |
| Mock agent | Agents | The CLI and prompts as a session in the instance sees them | Model judgment: it does only what its fixture says |
| `wsctl` | The daemon protocol | Sessions, desktops and tiles (`wsctl list`), spawning, terminal input and screens by session or terminal id, a seed page's Resume (`seed-continuation`, `seed-resume`), and any request answered by an event carrying its `request_id` (`request --json <payload> --event <event>`), and a command with no reply (`send --json <payload>`) | What the app shows |
| `bridge` | People | Keys, text and presses inside the window, the app's state and accessibility tree, screenshots | The macOS menu bar |
| Scenarios | People, as committed proof | The packaged app, through `createWindowDriver({ appPath, client })`, menus included | A quick local loop: CI runs them |

**Mock agent.** The daemon launches `mockAgent.mjs` for `claude` and `codex`.
The mock agent reads `.attn-mock-agent.json` from the session's folder at
launch. Without the file, the mock agent stays silent. Each turn matches a prompt by `includes` and runs its
actions: `attn` runs an attn verb as that session, `reply` prints text,
`capture` keeps part of the prompt for `{{name}}`. Launched as `claude`, the
mock also plays attn's Claude Code mod. A ring and the other input the daemon
hands the mod reach the mock through it, not as typing, and the mock reports
the end of each turn through the mod too, as a real Claude Code does, and not
through `attn _hook-stop`. The mock holds what arrives during a turn and
submits it as the next prompt when the turn ends, the user's words first. When
the daemon says a turn has run 5 minutes, the mock gives the user's words back,
and the daemon types them. Text typed through `wsctl input` still arrives as
typing.

```json
{"version": 1, "turns": [
  {"includes": "tend", "actions": [
    {"type": "capture", "name": "seed", "pattern": "(s-[a-z0-9]+)"},
    {"type": "attn", "args": ["seed", "tend", "{{seed}}"]}
  ]}
]}
```

```bash
wsctl add-session --cwd <dir> --agent claude --label <label> --id <session>
wsctl input --id <session> --text "tend s-xxxxxx" --enter
./attn agent peek <session>   # the agent's screen, as text
```

**bridge.** Drives the window (`tree`, `find`, `wait`, `state`, `key`, `type`,
`press`, `hover`, `drag`, `scroll`, `shot`, `run`; `--capture` for Quick
Capture). `run` bypasses keybindings: use it for setup, never as proof of a
person's way in. See `native/crates/attn-automation/src/`,
[Native app](../../../docs/internal/native-app.md#automation), and
[features/README.md](features/README.md#in-the-app).

**Scenarios.** Read the scenario and the harness guide before running one.
On a shared Mac, use a focus-free scenario directly, such as
`node app/scripts/real-app-harness/scenario-native-sidebar-session.mjs`, or the
serial matrix with `--scenario <id>`. Inspect other scenarios for activation
and physical input too. Native captures and recordings need Screen Recording
permission for the instance's app or your terminal.

## Evidence

- Take verdicts from the screen (`bridge` reads and captures), the protocol
  (`wsctl list`) or the CLI (`./attn ... --json`), never from the daemon
  database.
- Drive the real path: native input for people, the mock agent's `attn`
  action for agents, the real event for a trigger. Mocks stand in only
  where attn already meets the outside: agent binaries, GitHub, headless
  model tasks.
- Capture the action and the resulting state, not only the final screen:
  the command or input, its output and exit code, then a read of the state.
- Check side effects from a second view: read a change made in the app back
  through the CLI, and the reverse.
- Keep proof in a folder you name in your report
  (`mktemp -d /tmp/drive-attn-<feature>.XXXX`), or on your stake. From your
  own session, outside the instance shell, run
  `attn seed check report <stake> <C#> -m "<summary>" --evidence <file>`,
  which copies the file onto the stake and cites it.
- Recordings: `./scripts/pr-evidence.sh record --instance <name> --seconds 20
  --out <dir>/clip.mp4`, then `./scripts/pr-evidence.sh publish <dir>/clip.mp4`.
  Watch the clip for private data before publishing. macOS only.

## Cleanup

When the recipe finishes, fails or loses its owner, the run stops its helpers
and runs `attn instance clean` on the name it claimed. It cleans registered
outposts, mock GitHub, the tool home and the env file, not your proof folder.
Close any shell that sourced the file.

If local cleanup fails, the env file stays. For a live app, stop it with
`./attn instance stop-app` in that instance shell. To retry cleanup for this
run, use:

```bash
. /tmp/drive-attn-mycheck.env && bash .agents/skills/drive-attn/scripts/clean.sh "$ATTN_TOOL_HOME"
```

Never pass `--force` to `attn instance clean` or `attn instance stop-app`.
If cleanup still fails, report its output. Never kill by lookup or delete an
instance's data folder by hand.

## The feature map

Read `features/README.md`, which holds the driving conventions, then
`features/<id>.md` for the feature you changed. A feature with a
`features/<id>.drive` file has checks that run its ways in:

```bash
drive palette                    # every check of the feature
drive palette --only "rename"    # the checks with that text in their name
```

The checks launch nothing. A feature that people reach in the app needs the full
app of [Launch](#launch) running, and the others need the daemon. Each check
prints ✓ or ✗ with its time, and a failed one prints what it saw. The command
exits 1 when a check failed, and 2 when the checks could not run. It closes the
sessions, withers the seeds, puts back the settings and removes the folders that
it made. The checks are the first part of your proof. Then drive what your change does that no check covers, and
the steps under "By hand" that your change touches.

A feature without checks lists its ways in and a recipe in prose. Drive every
way in that the file lists before you call a change done.

When you find a way in, a trap or a test that the file lacks, fix the file in
the same change. When your change alters what a check proves, change the check.

To read the whole map as one page, with search and with keys in place of action
ids:

```bash
./scripts/blood run featuremap.main -- page /tmp/attn-map.html
```
