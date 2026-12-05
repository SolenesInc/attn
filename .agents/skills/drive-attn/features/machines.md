# Machine health

Each machine of the home, the home's own computer and each outpost, with one
health word the home derives from the vitals the machine answers with. People
watch it in the Machines tile, the title bar's Machines button and Settings → Machines.
Agents read it with `attn machine ls` to pick a machine for work, and
`attn machine ps` to see what runs on one and which session started it. Nothing
samples a machine while nobody asks. Behind the experimental
`machines_enabled`, off by default: while it is off the app shows none of it
and `attn machine` refuses and names the setting.

## Sub-features

- `machine-ls`: every machine's capacity, vitals, health, why, agents and reach, read at once when asked.
- `machine-ps`: one machine's processes grouped by owner (the session or terminal whose shell they descend from, attn, or "not started by attn"), with each group's totals; the machine filters, sorts and limits. The routed `machine_signal` sends TERM or KILL by pid and start time; no CLI command sends one.
- `machines-tile`: a row per machine (health, busy cores and free memory as meters and numbers, agents), the chosen machine's row unfolding why, a busy-cores sparkline since the tile showed, up to a minute, free disk, agents working, reach and system. A home with one machine shows its row unfolded. The tile pops out into its own window like any tile.
- `process-table`: under the machines, the chosen machine's processes grouped by owner, with each group's totals and `+ N more`. An agent's group shows its harness logo in its state's ink, its role and its delegator, read from the app's session facts. The filter takes every keystroke and asks the machine again (`machine_processes` with the whole filter, sort and limit 50); an answer older than the latest ask is dropped. ↑↓ or a click choose a row, which unfolds: a process's whole command (selectable, with Copy), PID, user, age, Stop and Go to; an agent group's harness, state, role, delegator, seed, folder and branch. ↩ goes to the owning agent. The kill chord, Stop, and the stop icon a process row shows under the pointer send TERM, then KILL, by pid and start time (`machine_signal`). The sort chord and the CPU/Memory switch flip the sort. The rows keep their order while the pointer is on the list or a row is chosen; a new sort or filter reorders them. A refused signal shows the machine's words on the row. A process the machine cannot read shows `—`.
- `machines-button`: a title bar panel button beside the garden whose icon draws a bar per machine in the tile's order (at most five, the worst kept), dim for `ok` and in its health's ink otherwise; it never changes width. Hover or keyboard focus shows a card listing the machines that are not `ok`, worst first; the press opens the tile.
- `settings-health`: each Settings → Machines row shows its machine's health and why.
- `machines-cadence`: the window asks every 2 s while a Machines tile is on screen, every 10 s while only the title bar is, and never while hidden or off. An answer that changes nothing on screen draws nothing.

## How to get to it

### People

- ⇧⌘M (`machines.open`, Ctrl+Alt+Shift+M on Linux, where Ctrl+Alt+M arranges tiles; `native/crates/attn-app/src/keymap.rs`) and the palette's `machines` ("Open Machines", `native/crates/attn-app/src/palette/commands.rs`) dock a Machines tile on the right of the current desktop, or go to the one it has (`open` in `native/crates/attn-app/src/machines/mod.rs`). The sidebar lists it as Machines with the `MACH` mark.
- In the tile (`native/crates/attn-app/src/machines/view.rs`): `machines.cards` lists the machines; `machines.card.<machine id>` is a row named `<name>, <health>`, holding `.health` while not `ok` and `.reason` while it has no vitals; pressing it chooses the machine. `machines.vitals` unfolds under the chosen row, the worst machine's until one is chosen, with `machines.vitals.reason` and the sparkline `machines.vitals.cpu`. `machines.off` says how to turn the feature on, `machines.refused` shows why the home gave no reading, and `machines.waiting` reads "Asking the home…" before the first answer.
- In the process table (`native/crates/attn-app/src/machines/processes.rs`, drawn in `view.rs`): `machines.filter` is the field and holds the keyboard after the chord opens the tile; `machines.sort` is the switch, its segments `machines.sort.cpu` and `machines.sort.memory` (`checked` when chosen); `machines.processes` is the list, `machines.group.<owner key>` a group's row (`session-<id>`, `terminal-<id>`, `attn`, `outside`), `machines.process.<pid>` a process's row with its hover control `.stop`, and `machines.process.<pid>.mark` what a signalled row says in place of its command (`Stopping <program> · TERM sent`, `Killing <program> · KILL sent`, or the refusal). A chosen row's `<row key>.details` holds, for a process, `.command`, `.copy`, `.pid`, `.user`, `.started`, `.stop` and `.go`, and for an agent's group `.seed`, `.folder` and `.go`. `machines.processes.foot` counts the processes and names the CPU window, `machines.processes.waiting` reads `Asking <machine> for its processes…`, and `machines.processes.refused` shows why the machine gave no table.
- `machines.kill` (⌘⌫, Ctrl+Shift+Backspace on Linux) and `machines.sort` (⌥S, Ctrl+Shift+S on Linux) in `native/crates/attn-app/src/keymap.rs` act only while `machines.filter` holds the keyboard. Fields and web pages keep both keys (⌘⌫ deletes to the line's start, ⌥S types a letter), so the filter runs them from its own key handler; elsewhere the key goes on to the terminal. A held chord does not repeat, so a held ⌘⌫ never escalates to KILL. Neither takes a two-key chord, since a field never starts one: their rows in the shortcut editor offer no "Record a chord", and a saved one is ignored for the default. ↑↓ scroll the chosen row into view. Both are in Keyboard shortcuts under App.
- The title bar's Machines button, `titlebar.machines` (drawn in `native/crates/attn-app/src/machines/view.rs`, placed by `title_panels` in `native/crates/attn-app/src/title_bar.rs`), named `Machines: <name> <health>, …` for each machine that is not `ok`, worst first, `Machines: all ok`, or `Machines` before the first answer. Hovering it or giving it the keyboard (Tab, with full keyboard access on macOS) shows `titlebar.machines.card`, a row `titlebar.machines.card.<machine id>` per machine that is not `ok`, or `titlebar.machines.card.ok`. Space or a click opens the tile.
- Settings → Machines (`native/crates/attn-app/src/settings/machines.rs`, as [outposts.md](outposts.md) drives it): `settings.machine.<id>.health` and `settings.machine.<id>.health.reason` on each row the answer names.
- Turning it on: Settings → Experimental → Machine health, or `attn settings set machines_enabled true`.
- User docs: `docs/guide/reference/machines.md`.

### Agents

- `attn machine ls [--json]` (`internal/catalog/content/machine.yaml`, `cli/attn/src/commands/machine/`, handler `internal/daemon/machines.go`), and the tool `machine_ls` when `agent_tools_enabled` is on. The home asks every machine with `machine_vitals` (`internal/daemon/machines_machine.go`, `internal/machinevitals`) and derives health in `internal/machinehealth`.
- The app asks with the protocol command `machines_read`, the same reading `machine ls` prints.
- `attn machine ps <machine> [--filter <text>] [--sort cpu|memory] [--limit <n>] [--json]` (handler `internal/daemon/machine_processes.go`, readers in `internal/machinevitals/processes*.go`), and the tool `machine_ps`. It sends the routed `machine_processes`; `machine_signal` has no CLI command, and the tile is its only way in (D12).

### Triggers

- None. Every reading answers an ask from the app or the CLI.

## Driving it

The unreachable outpost, the real build, choosing a machine and the draws ran live on Linux under Xvfb at `fb3d207fc`, and the tile with a guest load was recorded in the macOS VM, before the tile's machines became rows. Off and One machine, the unfolded rows, the stop icon and the held order come from the wire tests and the screenshot tour and have not run live.

Preconditions:

- Use the baseline instance with its app, launched as [../SKILL.md](../SKILL.md) says, and run `bridge wait '{"target":{"key":"home"}}'`. On Linux, run the app under your own Xvfb as that file says. The chords below are Linux's; on macOS press `mod+shift+m` for `mod+alt+shift+m`.
- Make a proof folder with `P=$(mktemp -d /tmp/drive-attn-machines.XXXX) && echo "export P=$P" >> $DRIVE_ENV`.
- Run `./attn settings set machines_enabled true` before launching the app.

- **Off.** With the setting off, `./attn machine ls` refuses and names `machines_enabled`, `mod+alt+shift+m` docks nothing, the palette has no "Open Machines" and `titlebar.machines` is absent.
- **One machine.** Run `./attn machine ls`: one row, `REACH` `here`. Press `mod+alt+shift+m`: the tile docks with one `machines.card.` row, and `machines.vitals` unfolds under it.
- **An unreachable outpost.** Add `drive-op` at `unreachable.invalid` in Settings → Machines as [outposts.md](outposts.md) does, and wait for `bridge state '{"of":"outposts","expect":{"$some":{"name":"drive-op","state":"lost"}}}'`. Within 10 s `settings.machine.<id>.health` reads `unreachable` and `.health.reason` `the bridge is down`. Press `escape`: `titlebar.machines` is named `Machines: drive-op unreachable`. Press it: the tile docks with a row for each machine, and `machines.card.<drive-op id>.reason` reads `the bridge is down`. `./attn machine ls` prints the same health and why.
- **A real build.** With the tile on screen, start a cold build with its PID captured, such as `{ cargo build --manifest-path native/Cargo.toml -p attn-app --target-dir $P/t > $P/build.log 2>&1 & echo $! > $P/build.pid; }`, and read the home's row from `bridge tree` every 2 s. Its busy cores rise toward the machine's cores and fall back after the build, and its health turns `busy` while at least 80% of the cores are busy. `./attn machine ls` agrees within one ask: each answer averages busy cores since the previous ask, the app's or the CLI's.
- **A process table.** On an outpost, open a shell session with `wsctl add-session --host <outpost> --agent shell --cwd <dir>` and run a build in its foreground, such as `make -j6` over a generated C project. `./attn machine ps <outpost> --filter cc1` lists the compilers under `<session name> (session)` with the group's CPU, memory and count; `--filter <session name>` lists everything the session started, and `--sort memory --limit 3` keeps three rows of the same total. A process with an argument over 4096 bytes comes back cut there, ending in `…`.
- **Choose a machine.** Press `machines.card.<id>`: its row is picked, `machines.vitals` unfolds under it, and the table asks it at once.
- **Find and stop a build.** Write a script that stands in for a build, writes its PID to `$P/build.pid` and traps TERM (`trap 'echo TERM ignored' TERM; echo $$ > $P/build.pid; while :; do sleep 0.2; done`), so the second press must send KILL. Start a shell session in `$P` with `wsctl add-session --cwd $P --agent shell --label build-runner --id s-build --place` and run the script there with `wsctl input --id s-build --text $P/<script> --enter`. From Home, press `mod+alt+shift+m`: `machines.filter` takes the keyboard once the first reading draws it. `bridge type` part of the script's name: the daemon log shows one `machine_processes` per key, and the process shows under `machines.group.session-s-build`. Press `down` and `enter`: the window goes to `build-runner`. Press `mod+alt+shift+m`, `down` twice, then `mod+shift+backspace`: the row reads `TERM sent`, the daemon log reads `machine_signal: term to pid <pid> started at <time>`, and the session prints `TERM ignored`. Press the chord again: the log reads `kill`, `kill -0 $(cat $P/build.pid)` fails, and the table reads `No process holds …`. Run the script again and stop it with the pointer instead: `bridge hover` its row and press `machines.process.<pid>.stop` (TERM), then `machines.process.<pid>.details.stop`, now **Force kill** (KILL).
- **Draws.** Quit with `mod+shift+q`, so the quit hook writes `<appLocalDataDir>/debug/perf/perf.json`; `attn instance stop-app` does not write it. Its `frames.total` counts the run's frames. Run the same 60 s idle three ways from a fresh launch: off, on with the tile closed (the button only), and on with the tile docked. The button-only run draws only when a machine's health changes, as the off run draws nothing after launch. The tile run draws one frame per changed answer, about 30 a minute.
- **Proof.** In `$P`, keep `./attn machine ls` before and during the build, the card lines with their times, `bridge shot` of the tile idle and during the build, and each run's `perf.json` total. Stop the build only by its captured PID, or let it finish.

## Contexts

- **Linux**: `mod+alt+m` is Arrange, so the tile's chord adds Shift. A machine reads `/proc` for its vitals.
- **macOS**: the vitals come from the kernel, and memory pressure is a level, not stall percentages. Record the tile in the macOS VM ([macOS VM](../../../../docs/internal/macos-vm.md)); `scripts/vm drive` takes the same keys, and `macvm exec` runs a guest load with its PIDs captured.
- **Outposts**: each outpost answers for itself over its bridge; one that is not connected, or does not answer within 3 s, is `unreachable` and keeps its agent count.
- **Performance and idle cost**: nothing samples a machine while nobody asks, and a hidden window asks nothing. While the tile shows, the window draws once per answer that changed; with only the Machines button, it draws only when a machine's name or health changes.
- **Popped-out tile**: a Machines tile in its own window asks at the tile's rate while that window shows, whichever desktop is current. Its answers reach it through the main window, which draws nothing for them.

## Tests

- Wire: `native/crates/attn-app/tests/wire/machines.rs` (machine rows and the unfolded vitals, unreachable, one machine, the button's label, its card on hover and on keyboard focus, a health change that moves nothing in the title bar, the chord, off, cadence, a covered window, a popped-out tile, the draws, and the process table: a request per keystroke, a stale answer dropped, TERM then KILL, a refused signal, the chord outside the tile, ↩ to the agent, `—` for an unreadable process, the rows of the machine before dropped on a switch while reconnecting, the CPU/Memory switch, a picked process's command, PID, user and Copy, Stop then Force kill, the stop icon on hover, an agent group's role, delegator and details, and the order held under the pointer and the pick but not across a new sort), the editor offering no two-key chord for the tile's chords in `native/crates/attn-app/tests/wire/shortcut_editor.rs`, and the health tags in `native/crates/attn-app/tests/wire/settings/machines.rs`.
- Wire: `internal/daemon/machine_processes_wire_test.go` (a shell's process under its session, the owner filter and the limit, a signal refused for another start time and sent for the listed one, and both refusals while off).
- Stack: `cmd/attnd/machines_stack_test.go` for `attn machine ls` and `attn machine ps` on an outpost.
- Screenshot tour: the `machines-typical`, `machines-unreachable`, `machines-single`, `machines-narrow`, `machines-processes`, `machines-processes-agent`, `machines-button-*` (all ok, one, two, three and six machines, and the card) and `settings-machines-health` scenes in `native/crates/attn-app/examples/screenshot_tour.rs`.

## Gotchas

- The Machines button and the Settings tags follow the window's last answer, so they can lag a new outpost by up to 10 s while only the title bar shows.
- `attn machine ls` and the app share each machine's sampling: an ask from one shortens the span the other's next answer averages over.
- On macOS, another user's process shows its short name with `—` for CPU and memory, and its group's totals leave it out: macOS answers its command line, CPU and memory only to its own user or root. A TERM or KILL to it is refused, and the row says so.
- Working but wrong: a sparkline's history is colored by the machine's health now, so a machine that just became `ok` shows its busy minute in green.
- A sparkline starts afresh each time the tile shows: while only the Machines button shows, the window keeps no history, since its answers come five times less often.
