# Modules

A module is a folder of Luau scripts and a `module.toml` that changes what attn
shows: each screen it declares draws in a place, the sidebar, the title bar or
a tile, over attn's own data and the module's own data, kept as keyed lists. People pick a sidebar screen
and open screens in tiles; agents write, check, apply and undo modules with
`attn module`. The built-in Sessions module lists the profile's agents in the
order attn's own sidebar uses. Behind the experimental `modules_enabled`
setting (off by default): while off, `attn module` refuses naming the setting,
the daemon sends the app no module, the app shows attn's own sidebar, and a
`module` tile is refused.

## Sub-features

- `module-commands`: `attn module ls|show|new|edit|apply|undo|restore|remove`, each script checked by `attn-module-check` before the app receives it.
- `app-data`: on the desktop only, `attn.shown` (agents in tiles on screen, `on_screen` for the one acted on), `attn.crew`, `attn.harnesses`, `attn.runs` (the automation behind each agent), `attn.keys` (keys by action id), `attn.notifications` (`unread`, `critical`, `critical_title`), `attn.phones` (paired phones) and `attn.programs` (each program's state, `module_screen_programs_wire_test.go`).
- `module-guide`: `attn module guide` teaches agents to write or change a module. `attn module guide types` gives the Luau types of what a screen reads: `internal/modules/attn.d.luau`, which also lists every list attn feeds a screen, and `Session` reflected from `protocol.Session`.
- `sidebar-place`: the per-profile setting `sidebar.screen` (`<module>/<screen>`, empty for attn's own) puts a `sidebar` screen in place of the attention queue flow's sidebar; the desktop flow keeps attn's own sidebar and offers no palette switch, and the screen keeps its state there. Test: `modules.rs` `the_sidebar_screen_replaces_the_queue_flows_sidebar_alone…`.
- `title-bar-place`: a `title-bar` screen draws in the title bar `at` `start` (after attn's own tools), `end` (before attn's own panels, the default) or `middle`. A `middle` screen stands in for attn's attention queue bar only while its module fills the sidebar place, in the queue flow, with the sidebar hidden; otherwise attn's own bar shows.
- `tile-place`: a `module` tile (params `{"module","screen","subject"?}`) shows a `tile` or `sidebar` screen on a desktop. `attn.subject()` reads the subject the tile was opened for, kept for the tile's life; `attn.run("module.showScreen", {screen, module?, subject?})` goes to the tile of that screen and subject or docks one, so each subject has a tile of its own. Test: `module_subjects.rs`.
- `kept-lists`: `kept.list(path, {order, row})` keeps a fed list in its order function's order, placed a 4 ms slice a turn whether shown or not; `ui.list` shows it, or only the `sections` it names in the order it names them, and builds rows only while shown.
- `list-scroll`: `ui.list({scrollY = false})` shares the scroll of the part around it; `folded` sections show their head alone, and one cursor walks every `ui.list` of one kept list in drawn order. A row's `read.since(at)` and `read.clock(at)` draw it again when the minute turns.
- `list-heads`: a kept list's `head` draws each section's head before its first item, in the same scroll; `list:sections()` names the sections that hold an item.
- `list-carry`: a new version of a screen keeps each list's cursor and scroll when it declares the list over the same path and `ui.list` key.
- `screen-commands`: `attn.run(<action id>, args)` from a press or key runs attn's action and answers `{outcome, reason?}`, from the home's `command_outcome` when it changes the home. `desktop.goTo` takes desktop `id`; `module.showScreen` is under `tile-place`. The phone runs only `agent.open`.
- `screen-links`: `attn.run("link.open", {url, where})` opens an http or https `url` in attn's browser tile (`where = "tile"`) or the default browser (`"default"`); without `where` the keys held pick (⌘⇧ for the tile). Test: `module_commands.rs`.
- `screen-key-actions`: `crew.manage`, `chief.setup`, `notifications.toggle`, `automations.toggle`, `session.goToDashboard`, `session.jumpToWaiting`, `session.nextRun`, `sidebar.agentList`, `desktop.overview`, `ui.actionMenu` and `session.toggleSidebar` run as their keys.
- `agent-commands`: on agent `id`: `agent.open`, `session.settle`, `session.snooze` (`until`; none opens the menu), `session.unsnooze`, `session.priority` (`on`), `session.rename` (`name`; none opens the dialog), `session.reload`, `session.close`, `session.cancelCountdown`, `session.wait` (`until`), `session.phoneNotifications` (`level`, `until`), `desktop.moveTo` (opens the picker).
- `crew-commands`: on crew `member`: `crew.start` (shows its agent), `crew.close`, `crew.details` (crew panel). Test: `module_commands.rs`.
- `screen-menus`: `ui.menu` draws attn's row menu at a part, first item focused with its ring, ↑↓ ↵ Esc; `attn.setText` fills a `ui.field` selected, and after the handler waited on `attn.run` only if the person typed nothing there since the press; `attn.text` reads a field, and a render that reads it draws again as it changes. Test: `module_menus.rs`.
- `screen-drops`: in the sidebar screen, `ui.drop({key, desktop})` takes a dragged tile to that desktop; `attn.drag` {from, to} lets it mark source and target; `ui.logo({harness, state, label})` draws an agent's harness logo with its state ring. Test: `module_drops.rs`.
- `module-own-commands`: `attn.run` with a name other than those above and `data.put` or `data.remove` runs the screen's own module command on the home (`run_module_command`) and answers with its outcome and `run`, the run id the program got, also when the connection dropped before the answer.
- `module-programs`: `attn module start|stop|programs|run`; a program writes put, remove and done lines and reads call lines (`module_programs.go`), answering `ok`, `refused` or `unknown`; an unanswered call ends `unknown`, and a stdout line over 16 MiB ends it, its log says why. `start = "on-call"` runs one process only while a call is open.
- `screen-popover`: `ui.popover({key, anchor, open, side, align, gap, w, label, onHover, onDismiss}, children)` draws beside the element keyed `anchor`, a part in a `ui.list` row included; the script owns `open`, its hover area spans the gap, and with `onDismiss` Escape or a press outside runs it.
- `screen-field`: `ui.field({key, label, placeholder, clears, onChange, onSubmit, onPaste})` is attn's text field; `clears = true` empties it on a submit. ⌘V of a picture runs `onPaste` with `src` (`pasted/<id>.png`), which `ui.image` draws at once; it lands in the module's files folder at the home, and the screen's commands wait for it. Tests: `module_screens.rs`, `module_pastes_wire_test.go`.
- `screen-field-lines`: `ui.field({lines = n})` shows `n` lines; Return adds a line, and ⌘↩ or Ctrl+↩ runs `onSubmit`. Test: `module_subjects.rs`.
- `screen-box`: `attn.box()` is the screen's drawing size, and a render that read it draws again when it changes; `attn.scrollIntoView(key)` scrolls inside that drawing only. `attn module apply` refuses a screen that requires `@attn/tile` (`bad_script`), naming `attn.box()` and `task.delay`. Tests: `screens.rs`, `module_source_wire_test.go`.
- `screen-keyboard`: `attn.focus(key)` hands the keyboard to the screen's `ui.field`, `ui.list` or `ui.keys` keyed `key`; a field's own `keys` go to its `onKey` (those in `whenEmpty` only while it is empty), and `onFocus` hears `focused`.
- `module-data`: a module's `[data.<name>]` reaches each Mac screen as `<module>.<name>`, each change at the narrowest path that differs; a screen writes it as the person with `attn.run("data.put"|"data.remove")` (`change_module_data`), an agent with `attn module data put`. `order(item, read, key)` and `at.key` give an item's key; `attn.now()` stamps a write. No module is named `attn`.
- `screen-well`: `ui.well({key}, children)` draws the tonal well that holds the agents owing a turn in attn's sidebar.
- `screen-icons`: `ui.icon(name)` and `ui.button({icon, key, label})` draw attn's icons by name; `list:items(section, n)` reads a kept list's first items.
- `screen-image`: `ui.image` draws a picture a module's program wrote into its files folder, read at the home with `module_picture_read`; `alt` when the home refuses it, the first frame of an animation, `alt` on the phone. Pictures a still-shown screen drew stay up to `KEPT_BYTES`, so a chat shown again draws them at once.
- `phone-screen`: an iPhone paired at Home Gateway api 27 runs the profile's sidebar screen (`sidebar.screen`, or else the first `sidebar` screen) from `module_sources` and `attn_data`; a press opens the agent through the phone's navigation, other commands are refused, and "Share timing" exports module-code time per change from real use.
- `screen-problems`: each window reports its module screens' script problems to the home (`module_screen_report`), and `attn module show` says for each screen of the running version whether a window shows it and lists its problems, kept in memory per app connection and profile. The phone reports none.
- `agent-steps`: with the attention queue flow on, next and previous agent follow the sidebar screen's first list while it fills the sidebar place, shown or hidden; with it off they step desktops, as without modules.

## How to get to it

### People

- Turning it on: **Settings → Experimental → Modules**, or `attn settings set modules_enabled true`.
- Sidebar: palette "Show Sessions in the sidebar" and "Show attn's own sidebar" (`module-sidebar-<module>/<screen>`, `native/crates/attn-app/src/palette/commands.rs`), or `attn settings set sidebar.screen sessions/sessions`. The screen draws under `module.sidebar` (`native/crates/attn-app/src/module/mod.rs`).
- Title bar: put the Sessions screen in the sidebar, turn the queue flow on and hide the sidebar (`session.toggleSidebar`), and the Sessions module's `bar` screen (`internal/modules/builtin/sessions/bar.luau`) stands in for `queue-bar` under `module.title-bar.sessions/bar`: pill `sessions-bar.pill` ("N waiting · a › b +n"), hover popover `sessions-bar.peek` listing owed agents ("Open <agent>"), and desktop chips `sessions-bar.desktop.<slot>`.
- Tile: palette "Show Sessions in a tile" (`module-tile-<module>/<screen>`, `Action::ShowModuleScreen`), on any desktop, Home included; the tile's mark is `MOD`. The command and the tile carry the module's title alone when the module has one screen that opens in a tile, and `<module title>: <screen title>` otherwise (`titled`, `native/crates/attn-app/src/module/mod.rs`).
- Sessions screen (`internal/modules/builtin/sessions/sessions.luau`): head `waiting-head` ("N waiting") beside toggle `more-toggle` ("N more agents"), the outcome line `said`, and list `agents`: owed turns, then, with the toggle open, settled and snoozed agents, each row named "Open <agent>". Row buttons show on hover: "Unsnooze <agent>" on a snoozed row, and "Settle <agent>" and "Snooze <agent>" with the attention queue flow on. ↑/↓ walk the list and ↩ opens the agent.
- Next and previous agent: `session.next` and `session.prev` (⌘↓ and ⌘↑), with the attention queue flow on.
- iPhone: Queue tab → **Module screens** row per home (`module-entry`, `mobile/app/src/QueueScreen.ts`) → module screen (`/module/:pairingId`, `mobile/app/src/ModuleScreen.ts`) with **Share timing** below it. Android shows no entry.

### Agents

- `attn module ...` (`internal/catalog/content/module.yaml`; MCP tools `module_*`). The attn map's row "Change the sidebar or another module" (MCP instructions and the CLI launch map, both behind `modules_enabled`) points to `module guide`.

### Triggers

- None. A change to attn's data or a module's data reaches each screen as a keyed change the next frame, and draws a screen again when its last `render` read a path at, under or above it; on the phone, the home sends it on the next state push (`homeGatewaySendModules`, `internal/daemon/home_gateway_modules.go`).

## Driving it

Preconditions:

- The baseline instance, with a copy of real data for comparing with attn's own sidebar, and the app in the macOS VM ([macOS VM](../../../../docs/internal/macos-vm.md)) for anything you look at.
- Run `./attn settings set modules_enabled true` and `./attn settings set queue_mode_enabled true` before launching the app.

- **Off.** With `modules_enabled` off, `./attn module ls` refuses naming the setting and `./attn settings set sidebar.screen sessions/sessions` leaves attn's own sidebar (`sidebar.queue`) on screen.
- **Sidebar.** Open the palette, type `sessions sidebar`, `enter`: `module.sidebar` replaces `sidebar.queue` and lists the same agents in the same order. `bridge shot` both sidebars for the comparison.
- **Order follows a change.** `./attn turn open` from a mock agent: its row moves into `waiting` and the head counts it. `mod+down` from Home opens the head's agent; again opens the next in the list's order.
- **Commands.** Hover a waiting row and press "Settle <agent>": the daemon log shows `settle_turn` and `said` reads "Settled <agent>". "Snooze <agent>" opens the snooze menu; "For an hour" sends `snooze_turn`. Open `more-toggle` and press "Unsnooze <agent>": `said` reads "Unsnoozed <agent>".
- **Title bar.** With the Sessions sidebar, hide the sidebar: `sessions-bar.pill` replaces `queue-bar.pill`. Hover it: `sessions-bar.peek` opens 6 pt below, stays open as the pointer moves into it, and closes when the pointer leaves both. A row opens its agent; a desktop chip goes to its desktop.
- **An agent changes the sidebar.** Ask a fresh agent in the instance, in one sentence, for a change to the sidebar, such as grouping agents by bed. The agent reads `attn module guide`, runs `attn module edit sessions`, edits the screen, and runs `attn module apply sessions`. The sidebar redraws with the cursor and scroll where they were. `attn module undo sessions` brings back the version that ran before.
- **A screen's problems reach the agent.** From a mock agent, `attn module new feed`, write a `feed.luau` whose button's `onPress` indexes nil, and `attn module apply feed`. Palette `>Show Feed in a tile`, then `attn module show feed`: the screen reads "a window shows it" with no problem. `bridge press` the button: the tile looks the same, and `attn module show feed` lists "problem: line <n>: runtime error: feed.luau:<n>: …" with the fix. Apply a corrected version: the problem goes. Go Home: the screen reads "no window shows it".
- **Tile.** Palette "Show Sessions in a tile": a `MOD` tile docks right with the same list; running the palette again goes to it.
- **Tile keyboard.** Move to a module tile with attn's keys (`terminal.focusRight`): the screen's first part that takes the keyboard has it, so ↑/↓ walk the Sessions list at once. Escape gives attn its keys back before the screen's own keys see it, ↩ goes back in, and an open popover with `onDismiss` takes Escape first.
- **A module's own data.** Copy `internal/modules/testdata/tasks/` into `attn module new tasks`'s folder and `./attn module apply tasks`, then palette "Show Tasks in a tile": type a task in `new-task` and press Return; the row appears once the home sends it back, and the field empties. Press "Complete <task>": the row leaves. `./attn module data get tasks todo` and the folder's `../.data/tasks/todo.json` and `done.json` hold them. From an agent session, `./attn module data put tasks todo/<key> '{"title": "…"}'` adds a row with every screen closed; `./attn module data put tasks done/<key> …` is refused `not_allowed`.
- **iPhone.** Pair the simulator (`scripts/ios-simulator/drive`) with the instance, then Queue → the home's **Module screens** row: the rows match the Mac's `module.sidebar` at the same moment; pressing one opens its agent. **Share timing** opens the share sheet with the timing table.
- **Idle.** Record frames for 60 s with the sidebar idle; nothing draws after the first frame, and an owed turn's age redraws once a minute.
- **Pictures.** Apply Glance's `messages/` folder from `attn-lookout-view` (branch `glance-module`) as `glance`, `mkdir` a `fake` folder in its files folder, and `./attn module start glance telegram`: the stand-in Telegram serves Mika's chat with a wide photo, a tall one and one that never finishes. Palette `>Show Inbox in a tile`: the two photos draw in their bubbles and the third shows its chip. `bridge state '{"of":"pictures"}'` lists each picture with `drawn`, `state` and decoded `bytes`. Go to another chat and back: the photos draw at once, and the daemon log shows no new `module_picture_read`. Go Home: the slice empties. Frames: launch with `RUNE_FRAME_LOG=<file>` on an app built with `--features rune/frame-profile` (one line a frame).

## Contexts

- **Profiles**: `sidebar.screen` is per profile, and the app's kept data holds only the selected profile's sessions and module data; a switch removes them all and feeds the new profile's.
- **Phone**: the home sends only the paired profile's items under attn, and no module's own data; turning `modules_enabled` off sends no module and removes every item. A reconnect starts the screen over from what the home sends.
- **Outposts**: an agent on an unreachable machine stays in its band, dimmed, without buttons, and next agent skips it.
- **Performance and idle cost**: placing runs at most 4 ms a turn, shown or not; rows build only while shown; nothing runs while no data changes. Receipts: `cargo run -p attn-tile --release --example measure` (`native/crates/attn-tile/src/timing`).

## Tests

- Wire: `internal/daemon/module_pictures_wire_test.go` (the home reads a picture from the files folder and refuses the rest), `native/crates/attn-app/tests/wire/module_pictures.rs` (a screen and a list row draw pictures and `alt`, kept pictures and the budget), `internal/daemon/module_screen_reports_wire_test.go` (module show's shown and problems, per profile), `native/crates/attn-app/tests/wire/module_data.rs` (the Tasks module from `internal/modules/testdata/tasks/` in a tile), `internal/daemon/module_data_wire_test.go`, `native/crates/attn-app/tests/wire/modules.rs` (includes the check that `attn.d.luau` names every field the app feeds), `native/crates/attn-app/tests/wire/module_subjects.rs` (a screen opened for two subjects in two tiles; the keys of a field of several lines), `native/crates/attn-app/tests/wire/module_screens.rs` (a second module's title-bar button, field and row popover; the keyboard of a screen in a tile; a handler's error reaches the home with its line and version; a tile and a title-bar screen drawn again for a change render read and not for one it did not; a module command's run id, answered or dropped), `internal/daemon/module_source_wire_test.go`, `internal/daemon/home_gateway_modules_wire_test.go`.
- Phone: `mobile/app/src/Modules.play.test.ts`.
- Screens: `native/crates/attn-tile/tests/screens.rs`.

## Gotchas

- An order function sees one item and `read`; a value read by every item (a setting) places every item again over several turns.
- A `ui.list` scrolls on its own; keep it the last child of its column, with nothing scrolling around it, unless it has `scrollY = false` inside a part with `scrollY = true`.
- Working but wrong: on the phone, settled agents within a desktop follow the home's session order (by id), while the Mac follows the order its app received them; agents created since the Mac connected can sit in a different place among the settled ones. Owed turns match.
- Working but wrong, the Sessions module against attn's own: its `bar` screen draws no shelf, critical strip or runs chip, keeps every part when the bar is crowded (attn's own bar drops parts in a fixed order), lists only owed agents in its popover (attn's lists every agent), and its pill opens the first owed agent instead of attn's agent palette. Its `sessions` screen keeps settled agents in the profile's session order within each desktop, as attn's own does, but does not draw the role sections of attn's "more agents" list, and its toggle sits in the head instead of between the waiting and the other agents.
