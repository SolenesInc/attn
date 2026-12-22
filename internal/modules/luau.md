# Luau screens

A screen script returns a table with `render`, which attn calls when drawing and again when any data it read changes, and optionally `frame(dt)` (called while `attn.everyFrame(true)` is on and the screen is shown) and `reappear(away)` (called when a hidden screen is shown again, with the seconds hidden). When `render` returns nil, a chat card shows the `text` it was placed with, and a screen in any other place draws nothing. Run `attn module guide types` for all data fields, `ui.*` signatures, and the full list of `attn.run` actions.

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
- Draw `ui.field`, `ui.keys`, `ui.popover`, and `ui.menu` from `render` (anchored to a row part by key when needed), never inside `row` or `head`, because cached rows drop those parts on redraw.
- Do not require `@attn/tile` (that is for views; the check refuses it). Use `attn.size()` for layout size (treat `0, 0` before first layout as wide). Per-frame motion uses `attn.everyFrame(true)` with exported `frame(dt)`: return `true` only when parts must rebuild (`nil` or `false` updates canvases and `ui.live` values without rebuilding parts). `task.wait(seconds)` and `task.delay(seconds, fn)` are for waiting.
- `attn.run(command, args)` and a write to home data (`store.put(...parts, value)`, `store.remove(...parts)`) run only from a user act (press, key/text, submit, paste, menu pick, drop, or link press — not `frame`, `reappear`, hover, `onFocus`, drag move, or scroll) and return `{ outcome, result, reason, run }`. The module's own commands with `effect = "read"` also run with no such act: from a scroll, a hover, a timer, or a task (in `frame` and `reappear`, wrap it in `task.spawn`), but never while a screen draws or orders a list. A handler may run at most one command or home write first; after it answers, only `store.put`, `store.remove` and reads may run (sequentially). Writes to window and machine data answer at once from any handler, timer, or `frame`, outside that limit. On the phone only `agent.open` runs; other commands and home writes return `refused`.
- Bind `Escape` in a screen only while it has somewhere to go back to (such as closing a detail view), so `Escape` still lets the user leave the tile.
- A `ui.list` row's key, for an `anchor` or `attn.scrollIntoView`, is `<list key>/<item key>`.
- Give every `ui.keys` a `key` (the check requires it). Keys are scoped to each screen drawing (`attn.focus`, `attn.scrollIntoView`, and overlay `anchor` act only on the calling drawing). `attn.focus(key)` on a `ui.list` puts its cursor on its first row unless it is already on one of its rows. A `ui.keys` hears unbound typed keys in `onText` (`{ text, paste }`), including while a `ui.list` inside holds focus, so typing on a list can feed a field with `attn.appendText(key, text)` and `attn.focus(key)`. Neither `attn.setText` nor `attn.appendText` runs the field's `onChange`; read `attn.text(key)` for the updated text.
- Each tile keeps its own `attn.subject()` for life, along with separate field drafts and list cursors.
- In a sidebar screen, put the main agent list first: ⌘↓ / ⌘↑ walk it. A sidebar screen draws inside attn's sidebar frame (with its resize edge) in the attention queue flow only, and keeps its state across flow switches and daemon reconnects.
- The phone omits desktop-only `store.of("attn")` data (listed under "On the desktop only" in `attn module guide types`), so handle `nil` or empty values if the screen also shows on the phone.

## attn's elements in a screen

`attn module guide types` lists every prop and signature; the non-obvious constraints are below:

- `ui.words` sets text as attn sets its own, in a type role: `page-title`, `heading`, `name`, `body`, `small`, `label`, `tag`, `mono`, `control` or `compose`. `ui.text` sets text by `size` and `weight`.
- `ui.words`, `ui.logo`, `ui.well`, `ui.menu`, `ui.popover`, `ui.button`, `ui.field`, `ui.switch` and the parts of attn's lists below keep attn's look: a prop that sets their fill, border, radius, shadow, opacity, padding or text style is an error, except `color` on `ui.words` and an `opacity` made with `ui.live`. Size and place them with `w`, `h`, `grow` and margins.
- Colours follow the person's colour scheme; the phone draws attn's default. The palette also names `separator` (the same as `border`, and what a border with no colour gets) and `dimmed` (ages and keys).
- To look like attn's sidebar, build a list from its parts: `ui.listRow`, `ui.head`, `ui.foldRow`, `ui.note`, `ui.gap` and `ui.pill` in a `ui.column`, or `ui.listRow` as what a `store.list`'s `row` returns and `ui.head` as what its `head` returns.
- `ui.listRow` and `ui.head`: `onControl` and `onAction` hear `event.key`, the control's own key, and `event.anchor`, which `ui.menu` and `ui.popover` take as their `anchor`. In a `ui.list`, a row takes no `onPress` and passes `atCursor = at.selected`.
- `ui.popover`: draws in attn's own panel, so give its child no fill, border, or shadow. Give a popover holding a `ui.field` an explicit `w`. Set `onDismiss` for menus/dialogs so Escape or an outside click closes it; omit `onDismiss` on hover peeks.
- `ui.menu`: takes `width` (minimum width in points, 190 by default) and `items` of `{ key, label, detail, icon?, glyph? }` (`glyph` draws a text mark in place of `icon`) or `{ separator = true }`.
- `ui.icon`: draws attn's icons by name, including delegation role marks `role-search`, `role-diamond`, `role-code`, `role-arrow`, `role-list`, `role-bug`, `role-spark`, `role-circle`, `role-layers`, and `role-chain`.
- `ui.drop`: takes tile drops in a sidebar screen (`desktop` id). Read `store.of("attn").read.value("drag", "from")` and `"to"` while a drag is active to highlight source and target.
- `ui.dragFile`: `{ key, path, onPress }` lets the person drag its children out of the window into another app, such as Finder, as a copy of the file at `path`. `path` is the full path of a regular file on the home's machine: a missing file, a folder or a symbolic link does not drag. A child with an `onPress` of its own keeps the press and does not drag, so for a row that both opens and drags, put `onPress` on `ui.dragFile`. It drags only while `tile_calls_enabled` is on, in attn's desktop app on the home's machine; elsewhere the children draw and press as usual.
- `ui.field`: state persists across module reloads by `(screen, key)`. With `lines = n`, Return inserts a newline and Cmd/Ctrl+Return calls `onSubmit`. To keep a draft when a command is refused, omit `clears` and call `attn.setText(key, "")` only when `outcome == "ok"`. Pasted images fire `onPaste` with `{ kind = "image", width, height, src }` (saved under `ATTN_MODULE_FILES`, or `{ error }` over 20 MB); pass `src` to `ui.image` or a module command (commands wait for pasted uploads before running).
- `ui.image`: `w` and `h` are required in points so layout does not jump. `src` is a relative path in `ATTN_MODULE_FILES` or bundled inside the module folder (max ~6 MB; PNG/JPEG/GIF/WebP/AVIF/BMP/ICO/SVG; animations show frame 1). `alt` renders on missing/unsupported files and on the phone.
- `ui.well`: attn's tonal container for grouping a head and a `ui.list({ scrollY = false })`.
- `ui.canvas`: `{ key, onPointer }` shows the drawing returned by `attn.canvas(key)` (key required, up to 16 canvases). `attn.keyHeld(name)` reports whether a key listed in `ui.keys` is currently held while the screen has focus.

## A module's own data

A module declares `[data.<name>]` in `module.toml`; its own screens read it with `store.read.value("<name>", ...)` and list it with `store.list("<name>", spec)`. Store collections as maps keyed by item id so `store.list("<name>", spec)` updates one item at a time.

Without `in`, a name lives at the home, where programs, agents, and other machines reach it, but not the phone. Use `in = "window"` for a typed filter, open peek, or picked row, and `in = "machine"` for filter choices and folded sections. Both survive a reload and a home restart, and work on phones. A window's drawings of a screen share them: `attn.drawing()` names each one.

Screens write their own module's data with `store.put(...parts, value)` and `store.remove(...parts)` (home data must `allow` `"person"`). `attn.now()` has 1-second resolution: add a counter when a key made from it is taken.

## When it goes wrong

- A save runs with no command. One with a problem does not run: `attn module show <module>` lists each problem with its file and line.
- An error in a handler or an `order` function leaves the screen drawn. A tile and the sidebar show the error above the screen; the title bar and a chat card do not. `attn module show <module>` lists a script's errors and warnings only while a desktop window shows the screen. Phone screens report neither there.
- An `order` function that errors omits its item and reports the error once.
- A warning names a prop or colour that the screen ignored, such as ``unknown prop `p` (ignored)``, or holds text the script passed to `warn`. The screen still draws, and only `attn module show` lists warnings.
- Scripts run under strict CPU and memory limits: keep heavy work out of `render`, `order`, and `row`.
