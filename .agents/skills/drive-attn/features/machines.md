# Machine health

Each machine of the home—the home's own computer and each outpost—has one
health word derived from the vitals it answers with. People watch machine health
in the Machines tile, the title bar's Machines button, and Settings → Machines.
Agents inspect it with `attn machine ls` to choose a machine for work and
`attn machine ps` to see what runs on one and which session started it. Behind the experimental `machines_enabled`
setting (off by default): while off, the app hides all machine health UI and
`attn machine` refuses while naming the setting.

## Sub-features

- `machine-ls`: read every machine's capacity, vitals, health, reason, agents, and reach on demand.
- `machine-ps`: list one machine's processes grouped by owner (session, terminal, attn, or outside) with filtering, sorting, limits, and group totals that include the CPU of processes that ended since the last reading.
- `machine-load`: while the setting is on, each machine records its load per owner every 10 s and keeps the last hour in memory (`rust/attnd/machines/src/machine_load.rs`); the app command `machine_load` reads it, and the tile draws it.
- `machines-tile`: a pop-out-capable tile with one river per machine (each agent's CPU or memory over time, colored by the work it belongs to), which the reader points at, drags back in time and narrows to one machine or one work.
- `process-table`: one CPU/Memory-sortable, filterable list of what runs on every machine, grouped by owner with three processes each, with expandable process/agent details, jump-to-agent, and TERM/KILL stop actions.
- `machines-button`: fixed-width title bar button showing per-machine health bars with a hover/focus card of unhealthy machines that opens the Machines tile on click.
- `settings-health`: per-machine health status and reason shown on each row in Settings → Machines.
- `delegation-routing`: choose global or per-session delegation routing across machines and groups from the Machines tile, palette, and Settings → Machines.
- `machines-cadence`: poll frequently while the Machines tile is visible, infrequently for only the title bar button, and never while hidden or off, skipping unchanged repaints.

## How to get to it

### People

- Turning it on: **Settings → Experimental → Machine health**, or `attn settings set machines_enabled true`.
- Open tile: ⇧⌘M (`machines.open`, Ctrl+Alt+Shift+M on Linux; `native/crates/attn-app/src/keymap.rs`) and palette `machines` ("Open Machines", `native/crates/attn-app/src/palette/commands.rs`) dock or focus the Machines tile (sidebar mark `MACH`; `native/crates/attn-app/src/machines/mod.rs`).
- Machines tile (`native/crates/attn-app/src/machines/view.rs`): `machines.tile`; works `machines.works` (`machines.work.<first agent's session id>`); headings `machines.card.<machine id>`; rivers `machines.river.<machine id>` (`.water`, names `.name.session-<id>` and `.name.rest`; `native/crates/attn-ui/src/blocks/river.rs`), time axis `machines.times` and `machines.now` (**Back to now**); a chosen machine's vitals `machines.vitals` (`.reason`, `.route`) with `machines.all` (**Show all**); and states `machines.off` and `machines.refused.<machine id>` (`machines.refused.machines` for the vitals of all).
- Process list (`native/crates/attn-app/src/machines/processes.rs`): filter `machines.filter` (focused on open), switch `machines.sort` (`machines.sort.cpu`, `machines.sort.memory`), list `machines.processes`, owner rows `machines.group.<machine id>.<owner key>` (`session-<id>`, `terminal-<id>`, `program-<id>`, `attn`, `outside`; `.more`, `.details`, `.details.go`), process rows `machines.process.<machine id>.<pid>` (hover `.stop`, status `.mark`, details `.details.command`, `.copy`, `.pid`, `.user`, `.started`, `.stop`), and `machines.processes.none`.
- Process & routing shortcuts (`native/crates/attn-app/src/keymap.rs`, active only while `machines.filter` holds focus; single-chord only in Keyboard shortcuts under App): ⌘⌫ (`machines.kill`, Ctrl+Shift+Backspace on Linux; sends TERM then KILL, non-repeating), ⌥S (`machines.sort`, Ctrl+Shift+S on Linux), ⌥R (`machines.route`, Ctrl+Alt+Shift+R on Linux; opens the menu), ↑/↓ select rows, ←/→ move through time while the filter is empty, and ↩ opens the owning agent.
- Title bar button (`titlebar.machines`, `native/crates/attn-app/src/machines/view.rs`, `native/crates/attn-app/src/title_bar.rs`): hover or keyboard focus shows `titlebar.machines.card` (`titlebar.machines.card.<machine id>` or `titlebar.machines.card.ok`); click or Space opens the tile.
- Settings → Machines (`native/crates/attn-app/src/settings/machines.rs`, [outposts.md](outposts.md)): `settings.machine.<id>.health`, `settings.machine.<id>.health.reason`, group tags `settings.machine.<id>.group.<group>`, and group editor (`G` or `.groups.change` → `.groups.field`, refusal in `.groups.error`).
- Delegation routing (`delegation_routing_enabled`, `repository_resolver_enabled`, `delegation.routing`; `native/crates/attn-app/src/routing.rs`, `native/crates/attn-app/src/palette/commands.rs`, `native/crates/attn-app/src/desktop/delegates.rs`): the tile's foot `machines.route`, whose menu `machines.route.menu` has `machines.route.<routing>`, palette `route-delegations` ("Route `<name>`'s delegations…", rows `palette.row.route:<routing>` and `palette.row.route:clear`, `palette.count`), tile header `tile.<leaf>.routing`, and chain popover `<popover key>.picked.routing`.
- User docs: `docs/guide/reference/machines.md`.

### Agents

- `attn delegate --host <machine|home>` picks where a delegation runs, and `attn session routing <session> [<here|auto|machine|group>] [--clear]` routes a whole delegation chain (while `delegation_routing_enabled` is on).
- `attn machine ls [--json]` (`internal/catalog/content/machine.yaml`, `cli/attn/src/commands/machine/`, `rust/attnd/machines/src/lib.rs`; MCP tool `machine_ls`).
- `attn machine ps <machine> [--filter <text>] [--sort cpu|memory] [--limit <n>] [--json]` (`rust/attnd/machines/src/machine_processes.rs`; MCP tool `machine_ps`). Stopping a process has no CLI verb; use the Machines tile.

### Triggers

- Every 10 s each machine records its own load (timer `machine-load`). Every other reading answers a request from the app or the CLI.

## Driving it

Preconditions:

- Use the baseline instance with its app, launched as [../SKILL.md](../SKILL.md) says, and run `bridge wait '{"target":{"key":"home"}}'`. On Linux, run the app under your own Xvfb as that file says. The chords below are Linux's; on macOS press `mod+shift+m` for `mod+alt+shift+m`.
- Make a proof folder with `P=$(mktemp -d /tmp/drive-attn-machines.XXXX) && echo "export P=$P" >> $DRIVE_ENV`.
- Run `./attn settings set machines_enabled true` before launching the app.

- **Off.** With the setting off, `./attn machine ls` refuses and names `machines_enabled`, `mod+alt+shift+m` docks nothing, the palette has no "Open Machines" and `titlebar.machines` is absent.
- **One machine.** Run `./attn machine ls`: one row, `REACH` `here`. Press `mod+alt+shift+m`: the tile docks with one `machines.card.` heading over one river. A daemon that just started draws `not recorded` before its first reading.
- **An unreachable outpost.** Add `drive-op` at `unreachable.invalid` in Settings → Machines as [outposts.md](outposts.md) does, and wait for `bridge state '{"of":"outposts","expect":{"$some":{"name":"drive-op","state":"lost"}}}'`. Within 10 s `settings.machine.<id>.health` reads `unreachable` and `.health.reason` `the bridge is down`. Press `escape`: `titlebar.machines` is named `Machines: drive-op unreachable`. Press it: the tile docks with a heading for each machine, and drive-op's reads `the bridge is down`. `./attn machine ls` prints the same health and why.
- **A real build.** With the tile on screen, start a cold build with its PID captured, such as `{ cargo build --manifest-path native/Cargo.toml -p attn-app --target-dir $P/t > $P/build.log 2>&1 & echo $! > $P/build.pid; }`, and read the home's heading from `bridge tree` every 2 s. Its busy cores rise toward the machine's cores and fall back after the build, and its health turns `busy` while at least 80% of the cores are busy. `./attn machine ls` agrees within one ask: each answer averages busy cores since the previous ask, the app's or the CLI's.
- **A process table.** On an outpost, open a shell session with `wsctl add-session --host <outpost> --agent shell --cwd <dir>` and run a build in its foreground, such as `make -j6` over a generated C project. `./attn machine ps <outpost> --filter cc1` lists the compilers under `<session name> (session)` with the group's CPU, memory and count; `--filter <session name>` lists everything the session started, and `--sort memory --limit 3` keeps three rows of the same total. A process with an argument over 4096 bytes comes back cut there, ending in `…`.
- **Choose a machine.** Press `machines.card.<id>`: `machines.vitals` shows its card over the list, and the list keeps only its groups. Press `escape`: every machine's groups are back.
- **Go back in time.** Wait until the daemon has recorded for longer than the river spans, which the left end of `machines.times` says; before that, there is no past to go to. With the filter empty press `left`: `machines.now` shows and the streams move right. `bridge hover` over `machines.river.<id>.water`: `machines.times` says how long ago the pointer stands, and the heading what the machine used then. Press `machines.now`.
- **Find and stop a build.** Write a script that stands in for a build, writes its PID to `$P/build.pid` and traps TERM (`trap 'echo TERM ignored' TERM; echo $$ > $P/build.pid; while :; do sleep 0.2; done`), so the second press must send KILL. Start a shell session in `$P` with `wsctl add-session --cwd $P --agent shell --label build-runner --id s-build --place` and run the script there with `wsctl input --id s-build --text $P/<script> --enter`. From Home, press `mod+alt+shift+m`: `machines.filter` takes the keyboard once the first reading draws it. `bridge type` part of the script's name: the daemon log shows one `machine_processes` per key, and the process shows under `machines.group.<home id>.session-s-build`. Press `down` and `enter`: the window goes to `build-runner`. Press `mod+alt+shift+m`, `down` twice, then `mod+shift+backspace`: the row reads `TERM sent`, the daemon log reads `machine_signal: term to pid <pid> started at <time>`, and the session prints `TERM ignored`. Press the chord again: the log reads `kill`, `kill -0 $(cat $P/build.pid)` fails, and the list reads `No agent or process holds …`. Run the script again and stop it with the pointer instead: `bridge hover` its row and press its `.stop` (TERM), then its `.details.stop`, now **Force kill** (KILL).
- **Routing.** Run `./attn settings set delegation_routing_enabled true` and `repository_resolver_enabled true` with an outpost added. Press `mod+alt+shift+m`, then `mod+alt+shift+r`: `machines.route.menu` opens over the foot. Click the agent's terminal beside the tile and press `mod+alt+shift+r`: no menu opens and the terminal hears the key. Choose another entry: `./attn settings get delegation.routing` names it. In Settings → Machines press `g` on the outpost's row, type `gpu` and `enter`: the menu gains `machines.route.gpu`. Open the palette on an agent, type `route`, `enter`, then `gpu` and `enter`: the header shows `tile.<leaf>.routing` reading `delegates → gpu`, and `./attn delegate` from that agent without `--host` names `gpu` in its result.
- **Draws.** Quit with `app.quit` (`mod+q` on a Mac, `mod+shift+q` on Linux), so the quit hook writes `<appLocalDataDir>/debug/perf/perf.json` if a frame was slow; `attn instance stop-app` does not write it. Its `frames.total` counts the run's frames. Run the same 60 s idle three ways from a fresh launch: off, on with the tile closed (the button only), and on with the tile docked. The button-only run draws only when a machine's health changes, as the off run draws nothing after launch. The tile run draws one frame for `machines_read` and one for each machine's list, about 60 a minute with one machine; the filter's blinking caret adds its own while it holds the keyboard.
- **Proof.** In `$P`, keep `./attn machine ls` before and during the build, the card lines with their times, `bridge shot` of the tile idle and during the build, and each run's `perf.json` total. Stop the build only by its captured PID, or let it finish.

## Contexts

- **Linux**: `machines.open` is Ctrl+Alt+Shift+M (Ctrl+Alt+M is Arrange), `machines.kill` is Ctrl+Shift+Backspace, `machines.sort` is Ctrl+Shift+S, and `machines.route` is Ctrl+Alt+Shift+R. Vitals come from `/proc`.
- **macOS**: vitals come from the kernel, and memory pressure is reported as a level rather than stall percentages. Record the tile in the macOS VM ([macOS VM](../../../../docs/internal/macos-vm.md)).
- **Outposts**: each outpost answers over its bridge; a disconnected outpost or one that does not answer within 3 s shows as `unreachable` while keeping its agent count.
- **Performance and idle cost**: with the setting on, each machine takes one reading of its load every 10 s, whoever watches; nothing else samples a machine when nobody asks or while the window is hidden. Polling runs every 2 s with the tile visible and every 10 s for the title bar button alone, redrawing only when displayed values change.
- **Popped-out tile**: a Machines tile in its own window polls at the tile rate while visible on any desktop without redrawing the main window.

## Tests

- Wire: `internal/daemon/machines_wire_test.go`, `native/crates/attn-app/tests/wire/machines.rs`, `native/crates/attn-app/tests/wire/shortcut_editor.rs`, `native/crates/attn-app/tests/wire/settings/machines.rs`, `native/crates/attn-app/tests/wire/delegation_routing.rs`, `internal/daemon/delegation_routing_wire_test.go`, `internal/daemon/machine_processes_wire_test.go`.
- Stack: `cmd/attnd/machines_stack_test.go`.
- Screenshot tour: `native/crates/attn-app/examples/screenshot_tour.rs`.

## Gotchas

- The Machines button and the Settings tags follow the window's last answer, so they can lag a new outpost by up to 10 s while only the title bar shows.
- `attn machine ls` and the app share each machine's sampling: an ask from one shortens the span the other's next answer averages over.
- On macOS, another user's process shows its short name with `—` for CPU and memory, and its group's totals leave it out: macOS answers its command line, CPU and memory only to its own user or root. A TERM or KILL to it is refused, and the row says so.
- A machine keeps its hour in its daemon's memory. After its daemon restarts, an app that starts then reads `not recorded` for the time before, and a running app keeps what it had read, with a break for the downtime.
- Element keys of groups and processes name the machine, since two machines can have the same PID.
