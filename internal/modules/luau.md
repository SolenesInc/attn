# Luau screens

A screen script returns a table with `render`, plus optional callbacks: `frame(dt)` (called while `attn.everyFrame(true)` is on and the screen is shown), `disappear()` (called as a shown screen is hidden, the last moment to save what is being written), `reappear(away)` (called when a hidden screen shows again, with seconds hidden), and `action(command, args)` (below). attn calls `render` when drawing, when any data it read changes, or after a handler or task runs. When `render` returns `nil`, a chat card shows its fallback `text` and any other screen draws nothing. Run `attn module guide types` for all data fields, `ui.*` signatures, and every `attn.run` action.

```luau
--!strict
local ui = require("@rune/ui")
local store = require("@attn/store")
local from_attn = store.of("attn")
local attn = require("@attn/attn")

local agents = from_attn.list("sessions", {
	order = function(s, read)
		if not s.turn_owed then
			return nil
		end
		return { "waiting", s.turn_opened_at or "", s.id }
	end,
	row = function(s, read, at)
		return ui.listRow({ key = s.id, title = s.label or s.id, lead = { dot = s.state or "unknown" }, atCursor = at.selected })
	end,
})

return {
	render = function()
		return ui.col({ grow = 1, minH = 0 }, {
			ui.text(agents:count("waiting") .. " waiting", { size = 13, weight = "semibold" }),
			ui.list({ key = "agents", from = agents, onOpen = function(e) attn.run("agent.open", { id = e.key }) end }),
		})
	end,
}
```

## Keyed lists and screen rules

- Call `store.list(...parts, { order, row?, head? })` (or `store.of(owner).list(...)`) at top level, one string arg per path part. Keep the path of each `store.list` and the `key` of each `ui.list` stable across versions so cursor and scroll position stay put. `row` is required only for `ui.list`. Group sections with `head(section)` in one `ui.list` rather than stacking multiple `ui.list`s.
- `order(item, read, key)` returns a comparison tuple starting with the section name, or `nil` to omit the item. Wrap a tuple part in `store.desc(value)` for reverse order.
- `read.value(...parts)` subscribes to that exact path; read the narrowest path needed. The `read` passed to `order` and `row` reads that list's owner; use `store.read` or `store.of(other).read` for another owner. Items and `read` results are read-only.
- `ui.list` scrolls on its own; keep it the last child of a column with `grow = 1, minH = 0`, or pass `scrollY = false` to share scroll with an enclosing `ui.col({ scrollY = true })`.
- `row` and `head` may draw `ui.field`, `ui.keys`, `ui.menu`, and `ui.popover` (see [Controls in a row](#controls-in-a-row)). Draw `ui.nameCard` and editable `ui.editor` parts from `render` only.
- Use `attn.size()` for layout size (treat `0, 0` before first layout as wide). Per-frame motion uses `attn.everyFrame(true)` with `frame(dt)`: return `true` only when parts must rebuild (`nil` or `false` updates canvases and `ui.live` values without rebuilding). Use `task.wait(seconds)` and `task.delay(seconds, fn)` to wait.
- `attn.run(command, args)`, `store.put(...parts, value)`, and `store.remove(...parts)` run from any handler, timer, or task and return `{ outcome, result, reason, run }` (except `agent.message`, below). Wrap them in `task.spawn` inside `frame`, `disappear` and `reappear`, which cannot wait. None of them runs during `render`, `order`, or `row`.
- `attn.run("agent.message", { id = agent, text = text, picture = true })` sends the person's message to an agent (with a screenshot of the tile when `picture = true`). It runs only from the person's direct press handler on a visible screen (`onPress`, `onKey`, `onSubmit`, or `onPick`) before that handler first waits. To message two agents, start one `task.spawn` per agent. Canvas `onPointer`, drags, sliders, `onChange`, `onFocus`, `onPaste`, `onText`, `onDismiss`, timers, and agent presses cannot send it. On `unknown`, the message may have arrived.
- Since api 6, `attn.confirm({ title = "Delete board?", text = "Its pages go too.", yes = "Delete", danger = true })` asks the person a yes-or-no question in a dialog. `attn.prompt({ title = "Retries", type = "integer", min = 1 })` asks for one value, and `attn.dialog` takes more buttons or fields. `check` can refuse an answer while the dialog is open, such as when your command fails (`attn module guide types`).
- Bind `Escape` only while the screen has an inner view to dismiss, so `Escape` still leaves the tile.
- Keys are scoped per drawing (`attn.focus`, `attn.scrollIntoView`, and overlay `anchor` act only on the calling drawing). A `ui.list` row's key is `<list key>/<item key>`. Give every `ui.keys` a `key` (required by the checker). `attn.focus(key)` on a `ui.list` shows its cursor (on row 1 unless already on a row). Since api 5, `attn.focus` also takes a row's key and puts the cursor on that row.
- `ui.keys` hears unbound typing in `onText({ text, paste })`, including while an inner `ui.list` holds focus, so typing on a list can feed a field with `attn.appendText(key, text)` and `attn.focus(key)`. Space on a focused control presses it instead. Neither `attn.setText` nor `attn.appendText` triggers `onChange`; read `attn.text(key)` for the current text.
- Each tile, chat card, or linked-file ask panel keeps its own `attn.subject()` for life, with separate field drafts and list cursors.
- In a `sidebar` screen, put the main agent list first so ⌘↓ and ⌘↑ walk it. A `sidebar` screen draws inside attn's sidebar frame in attention queue flow only and keeps its state across flow switches and reconnects.
- attn calls `action(command, args)` when a `[command.<name>]` opens the screen from the palette, passing the command's name and its arguments table (empty when the command takes none). On a `sidebar` screen, attn also calls `action("sidebar.agentList", {})` for the sidebar agent-list shortcut (falling back to the Agents palette when omitted).

## Controls in a row

Row controls work while visible, and their shortcuts run before an outer `ui.keys`. Include the item's key in each control's key because one screen shares one key namespace. Keep the open row id in a local variable and draw `menu()` beside `ui.list` in `render`. Unlike `render`, `row` reruns only when the item, selection, or read data changes.

```luau
local open: string?
local tasks = store.list("tasks", {
	order = function(task, read, key) return { "all", key } end,
	row = function(task, read, at)
		local id = at.key
		return ui.keys({ key = "row-" .. id, keys = { { "x", "Remove" } }, onKey = function() store.remove("tasks", id) end }, {
			ui.field({ key = "note-" .. id, label = "Note on " .. task.title, onSubmit = function(e) store.put("notes", id, e.text) end }),
			ui.button({ key = "more-" .. id, label = "More", onPress = function() open = id end }),
		})
	end,
})
local function menu()
	local id = open
	if not id then return nil end
	return ui.menu({ key = "menu", anchor = "more-" .. id, open = true, label = "Task",
		items = { { key = "remove", label = "Remove" } }, onDismiss = function() open = nil end,
		onPick = function() open = nil; store.remove("tasks", id) end })
end
```

## Draw with @rune/ui

Containers take `(props, children)`: `ui.col` stacks vertically, `ui.row` aligns horizontally, and `ui.box` holds a row whose `pin`ned children float above it. `ui.spacer()` takes remaining space. A child is an element, a string or number, or `nil`.

- `ui.text(content, props?)` draws one run; `ui.rich(items, props?)` mixes styled runs and links (`onLink` hears pressed `href`).
- `ui.virtualList(props)` builds only rows in view (all props in `attn module guide types`, including `onVisibleRows`, `onScroll`, and `scrollY`). Give it `grow = 1`, or it sizes to all rows. Bump `version` when rows are added, removed, or reordered.
- `ui.each(items, key, version, build)` rebuilds one item only when its `version` field changes.
- `ui.live(x, y)` (for `offset`) or `ui.live(n)` (for `scale`, `rotate`, `opacity`): `v:set(...)` updates at next paint without rebuilding; `v:get()` reads back.

Standard props on every `@rune/ui` element:

- Size: `w`, `h` (points, `"full"`, or `"40%"`), `grow` (number), `shrink = true`, `minW`, `maxW`, `minH`, `maxH`, `aspect`.
- Spacing: `pad`, `px`, `py`, `pt`, `pr`, `pb`, `pl`, `m` / `mx` / `my` / `mt` / `mr` / `mb` / `ml`, `gap`, `align` (`start`, `center`, `end`, `stretch`), `justify` (`start`, `center`, `end`, `between`), `center = true`, `wrap = true`, `cols`.
- Look: `fill`, `border`, `hover`, `press` (colors), `borderWidth`, `radius`, `clip`, `opacity`, `shadow`, `gradient`, `cursor`, `selected`, `disabled`.
- Text (`ui.text`, `ui.rich`): `size`, `weight` (`regular`, `medium`, `semibold`, `bold`), `color`, `mono`, `tabular`, `truncate`, `maxLines`, `noWrap`, `textAlign` (`start`, `center`, `end`), `lineHeight`.
- Input: `key`, `onPress`, `onHover`, `focusable`, `role`, `label`, `help` (tooltip), `expanded` (accessibility state), `level` (since api 5: a row's level in a tree, from 1).
- Place and motion: `pin = { left, top, right, bottom }` (points from parent `ui.box` edges), `offset = { x, y }`, `scale`, `rotate` (degrees), `raise` (draw above siblings), `layout = true` (spring to a new place), `matched = "name"` (fly between two renders), `enter` and `exit` (such as `"fade slide-up:8 spring:0.25"` or `"none"`).

Wrong prop types stop the script with an error naming the prop. Flags take `true`, not `1`.

Theme palette colors: `bg`, `panel`, `tile`, `elevated`, `selected`, `input`, `button`, `border`, `border-hover`, `border-subtle`, `separator` (default border color), `focus`, `text`, `text-2`, `text-3`, `muted`, `dimmed` (ages and keys), `accent`, `brand`, `primary`, `on-primary`, `success`, `warning`, `error`, and agent states `working`, `waiting`, `idle`, `approval`, `scheduled`, `unknown`. Unknown color names draw nothing and report a warning in `attn module show`.

## attn's parts

`attn module guide types` lists every prop. Key constraints:

- **Locked look**: parts attn draws (`ui.words`, `ui.ask`, `ui.button`, `ui.keyHints`, `ui.spinner`, `ui.field`, `ui.editor`, `ui.switch`, `ui.slider`, `ui.video`, `ui.well`, `ui.errorBox`, `ui.menu`, `ui.popover`, and the list, agent, crew, bot, and desktop parts) reject `fill`, `border`, `radius`, `shadow`, `opacity`, `pad`, and text-style props, except `color` on `ui.words` and `ui.live` for `opacity`. Size and place them with `w`, `h`, `grow`, and margins.
- **Lists**: match attn's sidebar with `ui.listRow`, `ui.head`, `ui.foldRow`, `ui.note`, `ui.gap`, and `ui.pill` inside `ui.column` (or `ui.well` around a head and `ui.list({ scrollY = false })`). Inside `ui.list`, omit `onPress` on rows and pass `atCursor = at.selected`. `onControl` and `onAction` receive `{ key, anchor }` for opening menus or popovers.
- **Agents, crew, bots, desktops, title bar**:
  - `ui.agentRow`: omit `onChain` (and pass `id` + `chain`) for attn's built-in agent card. In `onAsk`, run `asks.show` with the agent's oldest ask id.
  - `ui.crewPill` in `ui.pillStrip`: resting members ask for a second press automatically and call `onStart` (`crew.start`).
  - `ui.botRow` in a `ui.list` sorted by `index`: running `bot.new` with no `name` opens `bot_maker` in the sidebar, so a sidebar screen (`attn.drawing() == "sidebar"`) must draw `ui.nameCard` while `bot_maker.open` is true (`onSubmit` runs `bot.new` with `name`, `onCancel` runs `bot.cancel`).
  - `ui.desktopChip` in `ui.chipStrip`: already accepts tile drops via `id`; do not wrap in `ui.drop`. Use `ui.drop` for custom drop zones and read `store.of("attn").read.value("drag", "from" | "to")` to highlight.
  - Title bar and shelf: read `attn.giveWay` (with `attn.barSteps`) to drop elements as the bar narrows.
- **Overlays**: give `ui.popover` children no fill, border, or shadow; give non-form popovers holding a `ui.field` an explicit `w`. Set `onDismiss` for menus and dialogs (omit on hover peeks).
- **Inputs and media**:
  - `ui.field` and `ui.editor` persist drafts across reloads by `(screen, key)`. With `lines = n` or `ui.editor`, Return inserts a newline and Cmd/Ctrl+Return calls `onSubmit`. To keep a draft on refusal, omit `clears`, clear with `attn.setText(key, "")` only when `outcome == "ok"`, and show `failed = true` with `ui.refusal`.
  - Pasted images fire `onPaste({ kind = "image", width, height, src })` (stored under `ATTN_MODULE_FILES`, or `{ error }` over 20 MB). Pass `src` to `ui.image` or a command. Any command or `store.put` naming `src` waits for the upload and fails if the upload fails; other commands run immediately, and later data writes wait in order behind it.
  - `ui.image` requires `w` and `h` in points; `src` is a relative path in `ATTN_MODULE_FILES` at the home or bundled in the module folder. `ui.media` draws images at 320×200 points without explicit size (audio draws as a label and does not play).
  - `ui.dragFile` takes `file` (a `File` from attn or a full path on the home) and drags a regular file on this computer out to another app. Put `onPress` on `ui.dragFile`, not a child.
  - `ui.ask({ key, ask })` draws an open ask inline (or an answered ask when the screen's subject names it).

## Draw dialogs

Since api 6, a screen with `place = "dialog"` that the user picks draws every dialog that a module asks, and some of attn's own. `attn.subject()` is the `Dialog` to draw. attn dims the window behind it, holds the keyboard inside the panel, cancels on Escape or a press outside, and gives the keyboard back afterwards.

- Give the panel its own `w` in points, `fill` and `border`. attn centers it, and narrows it in a smaller window. Put the text and the fields in a `ui.col({ scrollY = true, shrink = true, minH = 0, pad = 4 })`, so that long ones scroll, the buttons stay in view and focus rings have room.
- Draw `title`, any `text`, `yes` (with `look = "danger"` when `danger` is true), `no`, and all `buttons`. `yes` runs `attn.run("dialog.answer", { button = "yes" })`, each of `buttons` the same with its own `key`, and `no` runs `attn.run("dialog.cancel")`. Set `autofocus = true` on the button that `starts` names.
- When `body` is true, draw `ui.surface({ from = "body" })` once: it draws the fields, focuses the first, answers `yes` on Return, and shows under a field why its text was refused. Draw `reason` when it is set: a refusal that belongs to no single field.
- While `busy` is true, disable `yes` and `buttons`. While `held` is true, disable `no`.
- When the script fails, goes past a limit or draws nothing, attn draws that dialog with its own copy of the built-in screen, and `attn module show` lists the problem.
- To change how attn's own dialogs look, fork the built-in module `dialogs`.

## Module data

Declare `[data.<name>]` in `module.toml`. All module data lives at the home, shared by programs, screens, people, and agents. Values stay in memory until the home restarts unless `saved = true`.

Read with `store.read.value("<name>", ...)`. Store collections as maps keyed by item id so `store.list` updates one item at a time. Write non-surface data with `store.put(...parts, value)` and `store.remove(...parts)` (`attn.now()` has 1-second resolution; add a counter on collisions). Surface data changes only through its program.

Keep drawing-only state (such as an open menu) in local variables, which reset on reload. When a field mirrors module data, call `attn.setText` only when no write is in flight so stale data does not overwrite typing.

## When it goes wrong

- Install, update, and reload validate files before switching; on error, nothing changes and each problem lists its file and line. When a running module fails to load, `attn module show <module>` lists the problems.
- Runtime errors in a handler or `order` leave the screen drawn, except in a dialog, which attn then draws itself; tiles and the sidebar show the error above the screen (title bar, shelf, and chat cards do not). `order` errors omit the failing item and report once.
- `attn module show <module>` reports script errors and warnings (ignored props or colors, or `warn(...)`) only while a desktop window shows the screen.
- Scripts run under strict CPU and memory limits (8 MB per screen, including the data rows it holds). Keep heavy work out of `render`, `order`, and `row`.

## Palette commands

These keys go in `[command.<name>]` in `module.toml`. Set `title` to offer the command in the command palette and shortcut editor (when it needs no arguments or sets `ask`), with optional `description`, `search` (extra search words), and `icon` (an icon name from `attn module guide types`). Set `ask` (placeholder text) to prompt in the palette. With `ask`, `args` must hold exactly one argument, of type `"string"` or `"data.<name>"`. On a `"data.<name>"` command, optional `new` names another command in this module that asks for a `"string"` argument, listed last: picking it passes the typed text, runs at once when nothing was typed and its argument is optional, or asks its question when required. Every `tile` or `sidebar` screen without `opens` that no command opens keeps a default **Open \<title\>** row.

This module puts two commands in the command palette: one opens its tile, and the other saves a note straight to module data without opening a tile.

```toml
name = "quick-notes"
title = "Quick notes"
api = 3

[screen.notes]
script = "notes.luau"
place = "tile"

[data.notes]
saved = true

[command.open]
title = "Open quick notes"
description = "Everything you wrote down, newest first"
search = ["memo", "scratchpad"]
icon = "notebook"
screen = "notes"

[command.add]
title = "Add a quick note"
description = "Write it here without opening a tile"
search = ["memo", "jot"]
icon = "pencil"
data = "notes"
ask = "Write a note"
args = { text = "string" }
```
