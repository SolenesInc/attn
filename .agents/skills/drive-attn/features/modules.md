# Modules

A module is a folder of Luau scripts and a `module.toml` that changes what attn
shows: each screen it declares draws in a place, the sidebar or a tile, over
attn's own data kept as keyed lists. People pick a sidebar screen and open
screens in tiles; agents write, check, apply and undo modules with `attn
module`. The built-in Sessions module lists the profile's agents in the order
attn's own sidebar uses. Behind the experimental `modules_enabled` setting (off by default):
while off, `attn module` refuses naming the setting, the daemon sends the app
no module, the app shows attn's own sidebar, and a `module` tile is refused.

## Sub-features

- `module-commands`: `attn module ls|show|new|edit|apply|undo|restore|remove`, each script checked by `attn-module-check` before the app receives it. A new version of a screen keeps each list's cursor and scroll when it declares the list over the same path and `ui.list` key.
- `module-guide`: `attn module guide` teaches agents to write or change a module; `attn module guide types` gives the Luau types of what a screen reads (`internal/modules/attn.d.luau`, and `Session` reflected from `protocol.Session`). Agents find it from the attn map's module row.
- `sidebar-place`: the per-profile setting `sidebar.screen` (`<module>/<screen>`, empty for attn's own) puts a `sidebar` screen in place of attn's sidebar.
- `tile-place`: a `module` tile (params `{"module","screen"}`) shows a `tile` or `sidebar` screen on a desktop.
- `kept-lists`: `kept.list(path, {order, row, head?})` keeps a list in its order function's order, placed a 4 ms slice a turn whether shown or not; `ui.list` shows it, or only the `sections` it names, with each section's `head` before its first item in the same scroll; `list:sections()` names the sections that hold an item; rows are built only while shown, and items are read-only. Fed lists: `attn.sessions`, `attn.placements`, `attn.desktops`, `attn.machines`, `attn.asks`, `attn.settings`, `attn.seeds` (the seeds the profile's sessions tend) and `attn.beds` (every bed of the profile). A row's `read.since(at)` and `read.clock(at)` (local time, as attn's own sidebar writes a wake time) draw it again when the minute turns.
- `screen-commands`: `attn.run(command, args)` from a press or key runs `open`, `settle`, `snooze` (`until`: RFC 3339 or 30m, 1h, 2h, 4h, 8h, tomorrow, saturday, monday; none opens the snooze menu) or `unsnooze`, and answers `{outcome = "ok"|"refused"|"unknown", reason?}`.
- `agent-steps`: with the attention queue flow on, next and previous agent follow the sidebar screen's first list while it fills the sidebar place, shown or hidden; with it off they step desktops, as without modules.

## How to get to it

### People

- Turning it on: **Settings → Experimental → Modules**, or `attn settings set modules_enabled true`.
- Sidebar: palette "Show Sessions in the sidebar" and "Show attn's own sidebar" (`module-sidebar-<module>/<screen>`, `native/crates/attn-app/src/palette/commands.rs`), or `attn settings set sidebar.screen sessions/sessions`. The screen draws under `module.sidebar` (`native/crates/attn-app/src/module/mod.rs`).
- Tile: palette "Show Sessions in a tile" (`module-tile-<module>/<screen>`, `Action::ShowModuleScreen`), on any desktop, Home included; the tile's mark is `MOD`.
- Sessions screen (`internal/modules/builtin/sessions/sessions.luau`): head `waiting-head` ("N waiting") beside toggle `more-toggle` ("N more agents"), the outcome line `said`, and list `agents`: owed turns, then, with the toggle open, settled and snoozed agents, each row named "Open <agent>". Row buttons show on hover: "Unsnooze <agent>" on a snoozed row, and "Settle <agent>" and "Snooze <agent>" with the attention queue flow on. ↑/↓ walk the list and ↩ opens the agent.
- Next and previous agent: `session.next` and `session.prev` (⌘↓ and ⌘↑), with the attention queue flow on.

### Agents

- `attn module ...` (`internal/catalog/content/module.yaml`; MCP tools `module_*`). The attn map's row "Change the sidebar or another module" (MCP instructions and the CLI launch map, both behind `modules_enabled`) points to `module guide`.

### Triggers

- None. A change to attn's data reaches each screen as a keyed change the next frame.

## Driving it

Preconditions:

- The baseline instance, with a copy of real data for comparing with attn's own sidebar, and the app in the macOS VM ([macOS VM](../../../../docs/internal/macos-vm.md)) for anything you look at.
- Run `./attn settings set modules_enabled true` and `./attn settings set queue_mode_enabled true` before launching the app.

- **Off.** With `modules_enabled` off, `./attn module ls` refuses naming the setting and `./attn settings set sidebar.screen sessions/sessions` leaves attn's own sidebar (`sidebar.queue`) on screen.
- **Sidebar.** Open the palette, type `sessions sidebar`, `enter`: `module.sidebar` replaces `sidebar.queue` and lists the same agents in the same order. `bridge shot` both sidebars for the comparison.
- **Order follows a change.** `./attn turn open` from a mock agent: its row moves into `waiting` and the head counts it. `mod+down` from Home opens the head's agent; again opens the next in the list's order.
- **Commands.** Hover a waiting row and press "Settle <agent>": the daemon log shows `settle_turn` and `said` reads "Settled <agent>". "Snooze <agent>" opens the snooze menu; "For an hour" sends `snooze_turn`. Open `more-toggle` and press "Unsnooze <agent>": `said` reads "Unsnoozed <agent>".
- **An agent changes the sidebar.** Ask a fresh agent in the instance, in one sentence, for a change to the sidebar, such as grouping by seed bed. It reads `attn module guide`, runs `attn module edit sessions`, edits the screen and `attn module apply sessions`: the sidebar redraws with the cursor and scroll where they were. `attn module undo sessions` brings the previous version back.
- **Tile.** Palette "Show Sessions in a tile": a `MOD` tile docks right with the same list; running the palette again goes to it.
- **Idle.** Record frames for 60 s with the sidebar idle; nothing draws after the first frame, and an owed turn's age redraws once a minute.

## Contexts

- **Profiles**: `sidebar.screen` is per profile, and the app's kept data holds only the selected profile's sessions; a switch removes them all and feeds the new profile's.
- **Outposts**: an agent on an unreachable machine stays in its band, dimmed, without buttons, and next agent skips it.
- **Performance and idle cost**: placing runs at most 4 ms a turn, shown or not; rows build only while shown; nothing runs while no data changes. Receipts: `cargo run -p attn-tile --release --example measure` (`native/crates/attn-tile/src/timing`).

## Tests

- Wire: `native/crates/attn-app/tests/wire/modules.rs` (includes the check that `attn.d.luau` names every field the app feeds), `internal/daemon/module_source_wire_test.go`.
- Screens: `native/crates/attn-tile/tests/screens.rs`.

## Gotchas

- An order function sees one item and `read`; a value read by every item (a setting) places every item again over several turns.
- A `ui.list` scrolls on its own; keep it the last child of its column, with nothing scrolling around it.
- Working but wrong: the module's settled agents keep the profile's session order within each desktop, as attn's own does, but the role sections of attn's "more agents" list are not drawn, and the toggle sits in the head instead of between the waiting and the other agents.
