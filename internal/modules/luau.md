# Luau screens

A screen script returns a table with `render`, which attn calls when drawing, and again when any data it read changes or after a handler or task of the script ran, and optionally `frame(dt)` (called while `attn.everyFrame(true)` is on and the screen is shown), `reappear(away)` (called when a hidden screen is shown again, with the seconds hidden), and `action(id)` (below). When `render` returns nil, a chat card shows the `text` it was placed with, and a screen in any other place draws nothing. Run `attn module guide types` for all data fields, `ui.*` signatures, and the full list of `attn.run` actions.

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

- Call `store.list(...parts, { order, row?, head? })` (or `store.of(owner).list(...parts, spec)`) at top level, one text arg per path part. `row` is required only for `ui.list`. Group with `head(section)` in one `ui.list` rather than multiple `ui.list`s.
- `order(item, read, key)` returns a comparison tuple starting with the section name, or `nil` to omit the item. Wrap a part in `store.desc(value)` for reverse order.
- `read.value(...parts)` subscribes to that exact path; read the narrowest value needed. The `read` passed to `order` and `row` reads that list's owner; call `store.read` or `store.of(other).read` for another owner. Items and `read` results are read-only.
- `ui.list` scrolls on its own, so keep it the last child of a column with `grow = 1, minH = 0`. Pass `scrollY = false` to share scroll with an enclosing `ui.col({ scrollY = true })`.
- `row` and `head` may draw `ui.field`, `ui.keys`, `ui.menu` and `ui.popover`, as in [Controls in a row](#controls-in-a-row). Draw `ui.nameCard` from `render` only.
- Use `attn.size()` for layout size (treat `0, 0` before first layout as wide). Per-frame motion uses `attn.everyFrame(true)` with exported `frame(dt)`: return `true` only when parts must rebuild (`nil` or `false` updates canvases and `ui.live` values without rebuilding parts). `task.wait(seconds)` and `task.delay(seconds, fn)` are for waiting.
- `attn.run(command, args)` and a write to the module's data (`store.put(...parts, value)`, `store.remove(...parts)`) run only from a user act (press, key/text, submit, paste, menu pick, drop, link press, or `action` call — not `frame`, `reappear`, hover, `onFocus`, drag move, or scroll) and return `{ outcome, result, reason, run }`. The module's own commands with `effect = "read"` also run with no such act: from a scroll, a hover, a timer, or a task (in `frame` and `reappear`, wrap it in `task.spawn`), but never while a screen draws or orders a list. A handler may run at most one command or write first; after it answers, only `store.put`, `store.remove` and reads may run (sequentially). A timer, `frame`, or a task that no user act started cannot write.
- Bind `Escape` in a screen only while it has somewhere to go back to (such as closing a detail view), so `Escape` still lets the user leave the tile.
- A `ui.list` row's key, for an `anchor` or `attn.scrollIntoView`, is `<list key>/<item key>`.
- Give every `ui.keys` a `key` (the check requires it). Keys are scoped to each screen drawing (`attn.focus`, `attn.scrollIntoView`, and overlay `anchor` act only on the calling drawing). `attn.focus(key)` on a `ui.list` shows its cursor, on its first row unless it is already on one of its rows. A `ui.keys` hears unbound typed keys in `onText` (`{ text, paste }`), including while a `ui.list` inside holds focus, so typing on a list can feed a field with `attn.appendText(key, text)` and `attn.focus(key)`. Space on a focused control inside presses it instead. Neither `attn.setText` nor `attn.appendText` runs the field's `onChange`; read `attn.text(key)` for the updated text.
- Each tile keeps its own `attn.subject()` for life, along with separate field drafts and list cursors.
- In a sidebar screen, put the main agent list first: ⌘↓ / ⌘↑ walk it. A sidebar screen draws inside attn's sidebar frame (with its resize edge) in the attention queue flow only, and keeps its state across flow switches and daemon reconnects.
- attn calls a screen's `action(id)` for the attn actions that act on what the screen's place shows, whether run from their keys or `attn.run`. The sidebar hands over `sidebar.agentList` while a screen draws it; no other place has any. Without `action`, that opens the Agents palette.

## Controls in a row

A row's controls work while the row is in view, and its shortcuts run before those of a `ui.keys` around the list. Put the item's key in each control's key, because a screen's parts share one set of keys. attn runs `row` again only when the item, its selection or a value it read changes, and not when a local variable does. So keep which row's menu is open in a local variable, and draw that one menu in `render`, beside the list: `{ ui.list({ key = "tasks", from = tasks }), menu() }`.

```luau
local open: string? = nil
local function close() open = nil end
local function remove(id) store.remove("tasks", id) end
local tasks = store.list("tasks", {
	order = function(task, read, key) return { "all", key } end,
	row = function(task, read, at)
		local id = at.key
		return ui.keys({ key = "row-" .. id, keys = { { "x", "Remove" } }, onKey = function() remove(id) end }, {
			ui.field({ key = "note-" .. id, label = "Note on " .. task.title, onSubmit = function(e) store.put("notes", id, e.text) end }),
			ui.button({ key = "more-" .. id, label = "More", onPress = function() open = id end }),
		})
	end,
})
local function menu()
	local id = open
	return id and ui.menu({ key = "menu", anchor = "more-" .. id, open = true, label = "Task", onDismiss = close,
		items = { { key = "remove", label = "Remove" } }, onPick = function() close() remove(id) end })
end
```

## Draw with @rune/ui

Containers take `(props, children)`: `ui.col` stacks its children, `ui.row` lines them up, `ui.box` holds them as a row whose `pin`ned children sit on top, out of the flow. `ui.spacer()` takes the free room in a row or a column. A child is an element, a string or number (drawn as text), or `nil` to skip.

- `ui.text(content, props?)`: one run of text. `ui.rich(items, props?)` mixes runs: each item is a string or `{ text, color, bold, weight, italic, mono, size, underline, strike, href }`, and `onLink` hears a pressed `href`.
- `ui.virtualList({ count, renderRow = fn(i), estimatedRowHeight, rowKey = fn(i), version, rowVersions, key, gap })`: a long list that builds only the rows in view. Give it `grow = 1`, or it sizes to all its rows. Bump `version` when rows are added, removed or reordered.
- `ui.each(items, key, version, build)`: one child per item, rebuilt only when that item's `version` field changes.
- `ui.live(x, y)` for `offset`, or `ui.live(n)` for `scale`, `rotate` or `opacity`: a value to pass as that prop. `v:set(...)` moves what binds it at the next paint, and `v:get()` reads it back.

Props every element takes, spelled as here:

- Size: `w`, `h` (points, `"full"` or `"40%"`), `grow` (a number), `shrink = true`, `minW`, `maxW`, `minH`, `maxH`, `aspect`.
- Spacing: `pad`, `px`, `py`, `pt`, `pr`, `pb`, `pl`, the same with `m` for margins, `gap`, `align` (`start`, `center`, `end`, `stretch`), `justify` (`start`, `center`, `end`, `between`), `center = true`, `wrap = true`, `cols`.
- Look: `fill`, `border`, `hover`, `press` (each a colour), `borderWidth`, `radius`, `clip`, `opacity`, `shadow`, `gradient`, `cursor`, `selected`, `disabled`.
- Text, on `ui.text` and `ui.rich`: `size`, `weight` (`regular`, `medium`, `semibold`, `bold`), `color`, `mono`, `tabular`, `truncate`, `maxLines`, `noWrap`, `textAlign` (`start`, `center`, `end`), `lineHeight`.
- Input: `key`, `onPress`, `onHover`, `focusable`, `role`, `label`, `help` (a tooltip), `expanded` (on a control that unfolds something, whether it is open, for a screen reader).
- Place and motion: `pin = { left, top, right, bottom }` (points from the edges of the parent `ui.box`; give two to place a label, all four to cover the box), `offset = { x, y }`, `scale`, `rotate` (degrees), `raise` (draw above siblings), `layout = true` (spring to a new place), `matched = "name"` (fly between two renders), `enter` and `exit` (such as `"fade slide-up:8 spring:0.25"`, or `"none"`).

A wrong type stops the script with an error naming the prop, such as `pad must be a number, got string`. Flags take `true`, not `1`.

Colours are attn's palette names: `bg`, `panel`, `tile`, `elevated`, `selected`, `input`, `button`, `border`, `border-hover`, `border-subtle`, `focus`, `text`, `text-2`, `text-3`, `muted`, `accent`, `brand`, `primary`, `on-primary`, `success`, `warning`, `error`, and the states `working`, `waiting`, `idle`, `approval`, `scheduled`, `unknown`. They follow the theme. An unknown name draws nothing, with no error.

## attn's elements in a screen

`attn module guide types` lists every prop; the rest is below:

- `ui.words` sets text as attn sets its own, in a type role: `page-title`, `heading`, `name`, `body`, `small`, `label`, `tag`, `mono`, `control` or `compose`. `ui.text` sets text by `size` and `weight`.
- The parts attn draws (`ui.words`, `ui.ask`, `ui.button`, `ui.keyHints`, `ui.spinner`, `ui.field`, `ui.switch`, `ui.slider`, `ui.well`, `ui.errorBox`, `ui.menu`, `ui.popover` and the list, agent, crew, bot and desktop parts below) keep attn's look: a prop that sets their fill, border, radius, shadow, opacity, padding or text style is an error, except `color` on `ui.words` and an `opacity` made with `ui.live`. Size and place them with `w`, `h`, `grow` and margins.
- Colours follow the person's colour scheme. The palette also names `separator` (a border with no colour gets it) and `dimmed` (ages and keys).
- To look like attn's sidebar, build a list from `ui.listRow`, `ui.head`, `ui.foldRow`, `ui.note`, `ui.gap` and `ui.pill` in a `ui.column`. A `store.list`'s `row` returns a `ui.listRow` or `ui.agentRow`, and its `head` a `ui.head`.
- `ui.listRow` and `ui.head`: `onControl` and `onAction` hear the control's `event.key` and, for a `ui.menu` or `ui.popover` beside it, `event.anchor`. In a `ui.list`, a row takes no `onPress` and passes `atCursor = at.selected`.
- An agent's row is a `ui.agentRow`, and its marks alone are `ui.logo`, `ui.dot` and `ui.askMark`. In `onAsk`, run `asks.show` with the `id` of the agent's oldest entry in `asks`. Pass its `chain` and its `id`, and leave out `onChain`, for attn's own agent card, with its keys and actions.
- A crew member is a `ui.crewPill`, with the others in a `ui.pillStrip`. A resting one asks for a second press by itself: run `crew.start` in `onStart`, and keep no such state of your own.
- A bot is a `ui.botRow` in a `ui.list` of `bots` sorted by `index`, and its mark alone is `ui.monogram`. To make one, run `bot.new` from a `control` on a `ui.head` above the list. Without a `name` it opens the name card in the sidebar, whichever screen runs it, so a sidebar screen has to draw a `ui.nameCard` while `bot_maker` is `open`, with its `error` and `busy`, and the same screen in a tile draws none (`attn.drawing()` is `"sidebar"` in the sidebar). Run `bot.new` with the `text` that `onSubmit` hears as `name`. Run `bot.cancel` in `onCancel`.
- A desktop is a `ui.desktopChip`, with the others in a `ui.chipStrip`. Its `id` makes it a place to drop a tile, so put no `ui.drop` around it. The title bar's own parts are `ui.waitingPill`, `ui.runsChip`, `ui.criticalNotice` and the shelf, a `ui.screen`. While the bar is crowded, `attn.giveWay` says how much less a title-bar or shelf screen draws.
- `ui.popover`: draws in attn's own panel, so give its child no fill, border, or shadow. For a small form, such as a rename, give it a `title`, `actions` and `returnFocus = true`. Give any other popover holding a `ui.field` an explicit `w`. Set `onDismiss` for menus/dialogs so Escape or an outside click closes it; omit `onDismiss` on hover peeks.
- `ui.menu`: takes `width` (minimum width in points, 190 by default) and `items` of `{ key, label, detail, icon?, glyph? }` (`glyph` draws a text mark in place of `icon`) or `{ separator = true }`.
- `ui.drop`: takes tile drops in a sidebar, title-bar or shelf screen (`desktop` id). Read `store.of("attn").read.value("drag", "from")` and `"to"` while a drag is active to highlight source and target.
- `ui.dragFile`: `{ key, path, onPress }` lets the person drag its children into another app, such as Finder, as a copy of the file at `path`: the full path of a regular file, not a folder or a symbolic link, on the home's machine. A child with an `onPress` of its own keeps the press and does not drag, so for a row that both opens and drags, put `onPress` on `ui.dragFile`. It drags only while `tile_calls_enabled` is on, in attn's desktop app on the home's machine; elsewhere the children draw and press as usual.
- `ui.ask({ key, ask })`: draws the open ask with that id for the user to answer in place. It draws an answered ask, with its answer, only in the screen whose subject names it, and nothing for any other id.
- `ui.field`: state persists across module reloads by `(screen, key)`. With `lines = n`, Return inserts a newline and Cmd/Ctrl+Return calls `onSubmit`. To keep a draft when a command is refused, omit `clears` and call `attn.setText(key, "")` only when `outcome == "ok"`. Show the refusal with `failed = true` and a `ui.refusal` under the field. Pasted images fire `onPaste` with `{ kind = "image", width, height, src }` (saved under `ATTN_MODULE_FILES`, or `{ error }` over 20 MB); pass `src` to `ui.image` or a module command (commands wait for pasted uploads before running).
- `ui.form({ key, submit = "Save", onSubmit }, { ui.field({ key = "title" }), ui.choice({ key = "ink", options = { "Teal", "Ochre" } }) })`: `onSubmit` hears the values inside by key, such as `event.values.title`. Needs `surfaces_enabled`.
- `ui.steps({ key, submit = "Finish", onSubmit }, { ui.col({ key = "rome", label = "Trip to Rome" }, { ui.field({ key = "rome-title" }) }), ... })`: the person keeps or skips one child at a time, then submits from a summary. `onSubmit` hears `event.items.rome.verdict` and `event.values["rome-title"]`. Needs `surfaces_enabled`.
- `ui.image`: `w` and `h` are required in points so layout does not jump. `src` is a relative path in `ATTN_MODULE_FILES` or bundled inside the module folder (PNG/JPEG/GIF/WebP/AVIF/BMP/ICO/SVG; animations show frame 1). `alt` renders on missing/unsupported files.
- `ui.media` (needs `surfaces_enabled`): takes the same `src` and `alt`, and a `caption`, but no size: attn draws the picture whole in 320 by 200 points. A sound file draws as a label and does not play.
- `ui.well` groups a head and a `ui.list({ scrollY = false })`.
- `ui.canvas`: `{ key, onPointer }` shows the drawing returned by `attn.canvas(key)` (key required, up to 16 canvases). `attn.keyHeld(name)` reports whether a key listed in `ui.keys` is currently held while the screen has focus.

## A module's own data

A module declares `[data.<name>]` in `module.toml`; its own screens read it with `store.read.value("<name>", ...)` and list it with `store.list("<name>", spec)`. Store collections as maps keyed by item id so `store.list("<name>", spec)` updates one item at a time.

The data lives at the home, where programs, agents and every client of the person reach it. Add `saved = true` for what should last after the home restarts, such as a typed search or folded sections. Keep what belongs to one drawing, such as an open menu or a picked row, in a local variable of the script, which starts over when the module reloads.

When a field's text is kept there, show what another client typed with `attn.setText`, but not while a write of your own waits for its answer: older text would replace newer letters.

Screens write their own module's data with `store.put(...parts, value)` and `store.remove(...parts)` (the data must `allow` `"person"`). `attn.now()` has 1-second resolution: add a counter when a key made from it is taken.

## When it goes wrong

- A push with a problem changes nothing and lists each problem with its file and line. A save in the module's own folder with a problem does not run, and `attn module show <module>` lists its problems.
- An error in a handler or an `order` function leaves the screen drawn. A tile and the sidebar show the error above the screen; the title bar, its shelf and a chat card do not. `attn module show <module>` lists a script's errors and warnings only while a desktop window shows the screen.
- An `order` function that errors omits its item and reports the error once.
- A warning names a prop or colour that the screen ignored, such as ``unknown prop `p` (ignored)``, or holds text the script passed to `warn`. The screen still draws, and only `attn module show` lists warnings.
- Scripts run under strict CPU and memory limits: keep heavy work out of `render`, `order`, and `row`. A screen's script has 4 MB of memory, which a few thousand rows of data fill.
