---
name: drive-attn
description: Drive attn's CLI, daemon and app on a non-production instance the way people and agents use them. Use to check a change to attn live before calling it done, or to find every way into a feature (keys, palette, CLI, the prompts agents read, triggers) with its driving recipe, contexts and tests.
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
process. `attn instance clean` stops everything else an instance runs, and you
end every run with `attn instance clean`, as [Cleanup](#cleanup) says.

## Launch

Run from the repository root:

```bash
make build build-pty-host                               # ./attn and its shared PTY host from this checkout
.agents/skills/drive-attn/scripts/write-env.sh <name>   # writes /tmp/drive-attn-<name>.env
. /tmp/drive-attn-<name>.env && pnpm --dir app run real-app:mock-github ensure
```

Run every command after `write-env.sh` in the instance shell: start the
command with `. /tmp/drive-attn-<name>.env &&`. Agents' command tools start a
fresh shell for each command (Claude Code keeps only the working directory,
and Codex starts a new process), so a selection, variable or function from one
command is gone by the next. Without the prefix, `./attn` acts on production
as your own session, `wsctl` and `bridge` are undefined, and the mock GitHub
reaches the `dev` instance. If the file is missing, the command stops. The
file ends with a guard that fails unless `ATTN_INSTANCE` is `<name>`. In a
shell that keeps its state, such as a person's terminal, source the file once
in a terminal of its own instead, so your own `attn` keeps pointing at the
attn you run inside. Code blocks here show the prefix. Inline commands, here
and in the feature map, are written without it.

Pick a name of your own (`[a-z0-9][a-z0-9-]{0,15}`), not `dev`, because `dev`
is shared with other work and installs the enabled workflow skill into your
harness homes. Keep a list of every name you start. Clean each name as
[Cleanup](#cleanup) says, including when you abandon the run.

Sourcing the env file runs `attn instance-env <name>`, which selects the
instance and clears inherited routing. Sourcing also changes the directory to
this checkout. The file's `unset` line drops the identity of the session you
run in, so the instance does not mistake your shell for one of its terminals.
The `unset` line also drops an inherited `ATTN_ANALYTICS_INGEST_URL`, so
analytics uploads go nowhere. With the exports in the file, the daemon
launches the mock agent for `claude` and `codex` and the mock ACP agent for
`claude-chat`, finds no `codex-chat`, `agy`, `opencode` or `pi` of the
machine's, so it never runs one on your own sign-in, refuses headless model
tasks, keeps secrets such as `brout.secrets` in its database instead of your
keychain, and talks to the mock GitHub. `ATTN_TOOL_HOME` gives the instance a
scratch harness home. The daemon looks for Claude Code's, Codex's and Sigma's
homes under it, so a mock conversation that a fixture makes resumable and a
Sigma session's server stay there and not in your `~/.claude`, `~/.codex` or
`~/.sigma`. A real `claude` or `codex` uses your own home unless a wrapper
points it at the tool home, as [features/agent-tools.md](features/agent-tools.md)
does, and signs it in as [Sign in to real accounts](#sign-in-to-real-accounts)
says. `ATTN_SCRATCH_TOOL_HOME` gives each outpost the instance adds a scratch
tool home of its own, as [features/outposts.md](features/outposts.md) says.
The file also defines
`wsctl`, `bridge` and `DRIVE_ENV`. `DRIVE_ENV` holds the path of the file
itself, which recipes append their variables to
([features/README.md](features/README.md)). Running `write-env.sh` again
starts the file over.

On a Linux host, run `pnpm --dir app install` once first, because `bridge` and `wsctl` import `ws` from `app/node_modules` and `bridge` fails with `ERR_MODULE_NOT_FOUND` without it. The app needs an X display. Start your own X server with a PID you capture, `{ Xvfb :97 -noreset -screen 0 2560x1440x24 & echo $! > /tmp/xvfb-<name>.pid; }`, and append `export DISPLAY=:97` to the env file, so the app survives between commands. On a host with a live Wayland session, append `unset WAYLAND_DISPLAY XDG_SESSION_TYPE HYPRLAND_INSTANCE_SIGNATURE` as well. Without it, `bridge --launch` opens the app on the person's own screen and prints `Window placement failed: Linux input driver found no mapped app window`. Check `bridge native_windows` lists `main` before you drive. Stop the X server at the end with the captured PID. A command that reaches the app can also run inside one `xvfb-run -a -s '-noreset -screen 0 2560x1440x24' bash -c '…'` instead, as the feature files say.

Daemon only, for CLI and protocol work:

```bash
. /tmp/drive-attn-<name>.env && ./attn daemon ensure   # {"status": "started"}, "already_running" or "restarted"
```

Full app. `make install` starts the instance's daemon with the instance
shell's environment:

```bash
. /tmp/drive-attn-<name>.env && make install INSTANCE=<name>
. /tmp/drive-attn-<name>.env && bridge --launch --wait-ready ping   # {"frontendReady": true, "pong": true}
```

`--launch` starts the app with the instance shell's environment. On macOS the
app's windows float above other windows, so the app parks its main window at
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
3. Append the missing `export` line to the env file.
4. Launch again with `bridge --launch --wait-ready ping`.

## Sign in to real accounts

A recipe that runs a real Claude Code, or Sigma on ChatGPT or agy, signs the
instance's tool home in to the user's test accounts. Never copy your own
sign-in into a tool home. `ATTN_TEST_ACCOUNTS` names the command that signs a
tool home in, by the same name on every machine the recipe runs on. Set it in
your own environment: attn never sets it.

```bash
. /tmp/drive-attn-<name>.env && .agents/skills/drive-attn/scripts/sign-in.sh $ATTN_TOOL_HOME claude openai agy
```

The script runs `$ATTN_TEST_ACCOUNTS install <provider> <tool home>` for each
provider you name. Then, by provider:

- `claude`: it writes `<tool home>/bin/claude`, which runs the real `claude`
  with `CLAUDE_CONFIG_DIR=<tool home>/.claude` and
  `ANTHROPIC_CONFIG_DIR=<tool home>/.config/anthropic`. Point
  `ATTN_CLAUDE_EXECUTABLE` at it.
- `openai`: `install` has already given Sigma's `openai` provider a
  `credential_command` in `<tool home>/.sigma/config.toml`.
- `agy`: it adds Sigma's `[providers.agy]` to that file, which runs agy the
  way the `install agy` output requires. `HOME` is the tool home and
  `DBUS_SESSION_BUS_ADDRESS` names a socket that does not exist.
  `XDG_CONFIG_HOME` is `<tool home>/.config`, the folder agy uses when the
  variable is unset, so a value Sigma inherits never reaches agy. Without this
  entry, agy signs in with your own sign-in from the keyring, and can
  overwrite it.

For an outpost's tool home, `outpost.sh --sign-in <provider>` runs the same
script on the outpost ([features/outposts.md](features/outposts.md)).

If `ATTN_TEST_ACCOUNTS` is unset, the script says so and exits 1. Stop the
recipe there. If the command reports that a provider has no sign-in, ask the
user to run `$ATTN_TEST_ACCOUNTS enroll <provider>`, with the command written
out. Ask the user about accounts only then. Never sign a test account out. A
recipe that drives a sign-out signs in to a provider of its own first, as
**Sigma, accounts** in [features/harnesses.md](features/harnesses.md) does.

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
. /tmp/drive-attn-<name>.env && "$(./attn instance resolve --field appDaemon)" preflight --agent claude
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
. /tmp/drive-attn-<name>.env && ./attn preflight --agent claude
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
. /tmp/drive-attn-<name>.env && wsctl add-session --cwd <dir> --agent claude --label <label> --id <session>
. /tmp/drive-attn-<name>.env && wsctl input --id <session> --text "tend s-xxxxxx" --enter
. /tmp/drive-attn-<name>.env && ./attn agent peek <session>   # the agent's screen, as text
```

**bridge.** Reads: `tree` for the accessibility tree, `find` and
`wait '{"target":{"key":"..."}}'` for one element, and `state '{"of":"..."}'`
for a slice of the store or the window, such as `sessions`, `desktops`,
`settings` or `terminal:<runtime id>`. Input: `key '{"chord":"mod+shift+k"}'`,
`type '{"text":"...","target":{...}}'`, `press`, `hover`, `drag` and `scroll`
on a target. Capture: `shot '{"path":"<file>"}'`. `run '{"name":"<action id>"}'`
dispatches an action without its key: use it to set up, never as proof of a
person's way in. Read `native/crates/attn-automation/src/` for every action and
payload, and [Native app](../../../docs/internal/native-app.md#automation) for
targeting and wait rules. `bridge --capture` drives the Quick Capture panel,
which serves its own actions.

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
  own session, in a command without the instance shell's prefix, run
  `attn seed check report <stake> <C#> -m "<summary>" --evidence <file>`,
  which copies the file onto the stake and cites it.
- Recordings: `./scripts/pr-evidence.sh record --instance <name> --seconds 20
  --out <dir>/clip.mp4`, then `./scripts/pr-evidence.sh publish <dir>/clip.mp4`.
  Watch the clip for private data before publishing. macOS only.

## Cleanup

Every run ends here, finished or abandoned, before you report, hand off or
move on. For each instance you started:

```bash
.agents/skills/drive-attn/scripts/clean.sh <name>
```

The script sources the env file, reads the instance's outposts from its
daemon and runs `./attn instance clean <name>`. Then, over ssh, it runs
`attn instance clean <name>` on each outpost, which removes the outpost's data
folder with its tool home, and removes the instance's install there
(`~/.local/share/attn-outpost-instances/<name>`). It names an outpost it could
not clean, with the commands to run there, and goes on. Then it stops the
instance's mock GitHub, removes the scratch tool home (`$ATTN_TOOL_HOME`), and
removes the env file. The script stops at the first other command that fails
and keeps the env file, so you can run the script again.
Close a terminal that sourced the env file.

`clean` quits the app, stops the daemon, reaps the daemon's workers, shared
PTY hosts and plugin drivers, and removes the app, the data folder and the
instance's notebook folder, `~/attn-notebook-<name>`, with whatever the run
wrote to the notebook or attached to seeds.
`clean` refuses the default (production) instance. Never pass `--force` to
`clean`. If `clean` reports a live app, run `./attn instance stop-app` in the
instance shell and run `clean.sh` again. If `clean` reports anything else it
could not stop, leave the process alone and bring `clean`'s output to the
user. Never stop that process by a PID you looked up or by its name, and never
delete a data folder by hand.

Keep proof in your own folder or on your stake, which cleaning leaves alone.

## The feature map

Read `features/README.md`, which holds the driving conventions, then
`features/<id>.md` for the feature you changed. Each feature file lists the
feature's ways in, a recipe that drives the ways in, the contexts that apply
to the feature, and where the feature's tests live. Drive every way in that
the file lists before you call a change done. When you find a way in, a trap
or a test that the file lacks, fix the file in the same change.
