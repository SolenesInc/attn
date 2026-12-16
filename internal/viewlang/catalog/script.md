### Writing a tile script

A script part hands the whole tile to a Luau script: it builds the tile from elements, draws freely on canvases, moves things every frame, and hears the keyboard and the pointer. For lists, tables, questions and line charts that the user only reads, the parts are simpler and an agent can read what they show.

The script runs in the app, on the user's machine, when its tile is shown. It cannot read files, reach the network or start programs: an image the user pastes reaches it as a file's path, which it can hand to a command. It reaches attn only through `require("@attn/tile")`: the view's values in, the view's own `:::commands` out, answers, state while the tile is open, and the tile's size. `attn view press` presses the script's keys and moves, presses or drags the tile's pointer, as Pressing the tile below says.

#### The view and the script

Put the view file and its script in one folder, and show it with `attn open <folder>/view.md`.

A script file is one Luau module of at most 256 KB, with no `require` of other files. It returns either a render function or a table:

```luau
local ui = require("@rune/ui")
local tile = require("@attn/tile")

local count = 0

return {
	frame = function(dt: number)        -- optional: once a display frame while tile.animate(true)
	end,
	render = function(view)             -- required: returns the tile's one root element
		return ui.col({ pad = 16, gap = 8 }, {
			ui.text(`{count} presses`, { size = 20, weight = "semibold" }),
			ui.button({ label = "Press", onPress = function() count += 1 end }),
		})
	end,
}
```

- The top level runs once when the tile starts, and again from scratch when you save the script: keep the tile's state in local variables there.
- `render(view)` builds the tile and returns one element. attn calls it again after every handler and `tile.changed` event, and after every `frame` that does not return `false`. It must only build: it cannot wait, and it cannot run commands. `view.dark` is true in the dark theme and `view.reducedMotion` when the user asked for less motion.
- `task.spawn`, `task.delay(seconds, fn)`, `task.wait(seconds)` and `task.cancel(thread)` time things inside handlers and spawned tasks, never inside `render` or `frame`.
- There is no clock: add up `dt` for elapsed time. `math.random` works. `print` goes nowhere you can read: show what you need to see in the tile.
- `--!strict` only helps an editor: a type mistake does not stop the tile.

#### Fill the tile and say how to use it

The user sees the tile at whatever size their layout gives it, with nobody there to explain it.

- Size the main content from the tile. Read `tile.box()` in `render`, which runs again after a resize, and work sizes out from `w` and `h`: a grid's cell as `math.min(w / cols, h / rows)`, a headline number's `size` as a share of `h`. Give the main element `grow = 1` so it takes the room the lines above it leave, and fit a canvas drawing to `cv:size()`. A fixed `size = 72` or `h = 120` leaves most of a large tile empty.
- Set words the user reads at `size = 13` or larger, the size of the `# Title` in the tile's header. Keep 11 and 12 for labels beside a value.
- Write each key, and what a press or a drag does, in a line of the tile's own text, such as `← → steer · Space pauses · Enter starts`. Keep the line on screen while the keys work: the user sees nothing of the `ui.keys` list.
- Show a value that changes with its recent past and the time it was read. Keep the last readings in a local and draw them beside the value as a line or bars. A script has no clock, so have the `:::data` command print the time with the value.

#### @attn/tile

| Call | What it does |
|---|---|
| `tile.value(name)` | A copy of the view's value `name`: a `:::data` part's `as=` field, or a top-level field of its data. A `file=` or `attn=` value is there at once; a `run=` value is `nil` until the user starts the view's commands and the command has printed. |
| `tile.changed:Connect(fn(name, value))` | Runs when a value changes (`name` is its name, `value` the new copy), when the tile's size changes (`"box"`), and when a hidden tile shows again (`"shown"`, with `value.away` the seconds it was hidden). |
| `tile.answer(name, value)` | Saves an answer, as a question does, from anywhere, the top level included: any value a JSON object can hold. Answers outlive the tile and the app. A table with items `1..n` is saved as a list and any other table as an object, so an empty table is `{}`. |
| `tile.answers()` | Every answer the view holds, by name, including those given before the tile was last closed; an empty table when there are none. |
| `tile.state(key)`, `tile.setState(key, value)` | Small state kept while the window shows the tile, at most 64 KB. It is gone when the tile closes: keep what must last in an answer. |
| `tile.run(command, args?)` | Runs the view's `:::commands` entry `command`, once per handler, from a handler of the user's own press, key, drag or toggle; from `frame` or the top level it errors. `args` reaches the program as its last argument, as `:::entry`'s typed text does: a string as it is, any other value as JSON text. `{field}` in the command's line takes the view's top-level values, since no row was pressed. Until the user starts the view's commands, attn runs nothing and shows why under the tile; the script hears nothing of it. |
| `tile.animate(on)` | Asks for `frame(dt)` every display frame (`true`), or stops asking (`false`). |
| `tile.key(name)` | Whether a key the tile declared in `ui.keys` is held down now, such as `"Left"`, `"Space"` or `"a"`, in any case. Read it in `frame`. |
| `tile.box()` | `{ w, h }`, the tile's size in points: `0, 0` before its first layout, so treat 0 as wide. |
| `tile.canvas(name)` | The drawing named `name`, which a `ui.canvas({ draw = name })` shows. Call it at the top level. See Canvas. |

#### @rune/ui

Containers take `(props, children)`: `ui.col` stacks its children, `ui.row` lines them up, `ui.box` holds them as a row whose `pin`ned children sit on top, out of the flow. `ui.spacer()` takes the free room in a row or a column. A child is an element, a string or number (drawn as text), or `nil` to skip.

- `ui.text(content, props?)`: one run of text. `ui.rich(items, props?)` mixes runs: each item is a string or `{ text, color, bold, weight, italic, mono, size, underline, strike, href }`, and `onLink` hears a pressed `href`.
- `ui.virtualList({ count, renderRow = fn(i), estimatedRowHeight, rowKey = fn(i), version, rowVersions, key, gap })`: a long list that builds only the rows in view. Give it `grow = 1`, or it sizes to all its rows. Bump `version` when rows are added, removed or reordered.
- `ui.each(items, key, version, build)`: one child per item, rebuilt only when that item's `version` field changes.
- `ui.hex("#rrggbb")`: a colour outside the palette.
- `ui.live(x, y)` for `offset`, or `ui.live(n)` for `scale`, `rotate` or `opacity`: a value to pass as that prop. `v:set(...)` moves what binds it at the next paint, and `v:get()` reads it back.

Props every element takes, spelled as here:

- Size: `w`, `h` (points, `"full"` or `"40%"`), `grow`, `shrink`, `minW`, `maxW`, `minH`, `maxH`, `aspect`.
- Spacing: `pad`, `px`, `py`, `pt`, `pr`, `pb`, `pl`, the same with `m` for margins, `gap`, `align` (`start`, `center`, `end`, `stretch`), `justify` (`start`, `center`, `end`, `between`), `center`, `wrap`, `cols`.
- Look: `fill`, `border`, `borderWidth`, `radius`, `clip`, `opacity`, `shadow`, `gradient`, `hover`, `press`, `cursor`, `selected`, `disabled`.
- Text, on `ui.text` and `ui.rich`: `size`, `weight` (`regular`, `medium`, `semibold`, `bold`), `color`, `mono`, `tabular`, `truncate`, `maxLines`, `noWrap`, `textAlign` (`start`, `center`, `end`), `lineHeight`.
- Input: `key`, `onPress`, `onHover`, `focusable`, `role`, `label`, `help` (a tooltip).
- Place and motion: `pin = { left, top, right, bottom }` (points from the edges of the parent `ui.box`; give two to place a label, all four to cover the box), `offset = { x, y }`, `scale`, `rotate` (degrees), `raise` (draw above siblings), `layout = true` (spring to a new place), `matched = "name"` (fly between two renders), `enter` and `exit` (such as `"fade slide-up:8 spring:0.25"`, or `"none"`).

A wrong type stops the script with an error naming the prop, such as `pad must be a number, got string`. Flags take `true`, not `1`.

Colours are attn's palette names: `bg`, `panel`, `tile`, `elevated`, `selected`, `input`, `button`, `border`, `border-hover`, `border-subtle`, `focus`, `text`, `text-2`, `text-3`, `muted`, `accent`, `brand`, `primary`, `on-primary`, `success`, `warning`, `error`, and the states `working`, `waiting`, `idle`, `approval`. They follow the theme. An unknown name draws nothing and raises no error, so check the spelling.

#### attn's elements

| Element | Props | What it is |
|---|---|---|
| `ui.keys(props, children)` | `keys = { { "Left", "move" }, ... }`, `onKey = fn(e)`, `onText = fn(e)`, `onPaste = fn(e)`, `autofocus` | The tile's keyboard. Wrap the tile's root in it and list every key the tile uses, each as `{ name, what it does }`; attn reads only the name. List the key alone for its Shift form too: `onKey` hears both. `e.name` is `Up`, `Down`, `Left`, `Right`, `Enter`, `Escape`, `Home`, `End`, `PageUp`, `PageDown`, `Backspace`, `Delete`, `Space`, or one lowercase character; `e.shift` is true with Shift. The list matches names in any case. A key not on the list stays attn's, unless the tile has `onText`: it hears the text the user types that no listed key takes, `e.text` in its own case and of any length, including Option characters, dead-key accents, the emoji picker, and a paste, where `e.paste` is true. A text box lists only Enter, Backspace and the arrows, and appends `e.text`. With several `ui.keys`, the first with `onText` hears it. `onPaste` hears an image pasted with no text, such as a screenshot: attn writes it as a PNG of at most 20 MB to a folder only the user can read and keeps it a day. `e.kind` is `image`, `e.path` the file, `e.width` and `e.height` its size in pixels; when the image is too large, or the view is on another machine, `e.path` is `nil` and `e.error` says why. Hand the file to a command with `tile.run("send", e.path)`. With several `ui.keys`, the first with `onPaste` hears it. ⌘ and Ctrl chords stay attn's. |
| `ui.button(props)` | `label`, `look` (`"primary"`, `"quiet"`, `"danger"`), `disabled`, `onPress` | attn's button. |
| `ui.switch(props)` | `label`, `on`, `onToggle = fn(e)` (`e.on` is the new value), `name`, `disabled` | attn's switch. |
| `ui.drag(props, children)` | `onDrag = fn(e)` | Makes its child draggable by mouse and touch. `e.phase` is `down`, `move` or `up`; `e.x`, `e.y` are inside the child, `e.dx`, `e.dy` the distance since the press, `e.w`, `e.h` the child's size. |
| `ui.canvas(props)` | `draw` (required), `onPointer = fn(e)` | Shows the drawing `tile.canvas(draw)` holds, clipped to its box. `onPointer` runs on every pointer move over the canvas, pressed or not, with `e.x`, `e.y` and `e.down`; nothing runs when the pointer leaves, and `cv:pointer()` then says it is outside. |

Keys reach the tile while it holds the keyboard. Escape gives the keyboard back to attn, and ↩ on the tile gives it to the tile again. Chords with ⌘, Ctrl or Alt stay attn's. So the user starts the view's commands with the notice's button, or with Escape and then `r`.

Once the script has answered, a tile an agent opened beside itself shows attn's Send under the script, as any view with questions does, and Cmd+Enter (Ctrl+Shift+Enter on Linux) sends. The script draws no Send of its own.

#### Canvas

```luau
local cv = tile.canvas("field")             -- at the top level

-- anywhere after the top level: render, frame, a handler or a tile.changed connection
local w, h = cv:size()                      -- the size it was last painted at: 0, 0 until its first paint
cv:clear()
cv:rect(0, 0, w, h, "panel", 6)             -- x, y, w, h, colour, radius?
cv:circle(x, y, 6, "accent")                -- x, y, r, colour
cv:line(x1, y1, x2, y2, 2, "text-3")        -- ..., width, colour
cv:path({ x1, y1, x2, y2, x3, y3 }, 3, "warning", closed?)  -- points, width, colour
cv:fill({ x1, y1, x2, y2, x3, y3 }, "success")      -- a filled polygon

-- in render:
ui.canvas({ draw = "field", grow = 1, w = "full" })
```

- Points are inside the canvas, from its top left. Nothing draws outside the canvas's box.
- A tile that draws only when something changes draws in its `tile.changed` connection when `name` is `"box"`: that runs after the first layout and after each resize, once the canvas has its new size. A tile that moves draws in `frame`.
- A drawing stays until you clear it, and paints in the order you added to it.
- A colour is a palette name, `"#rrggbb"` or `"#rrggbbaa"`, or a number `0xRRGGBBAA`. An unknown name draws magenta. `cv:color(name, alpha?)` turns a palette name into that number, with `alpha` from 0 to 1. Palette numbers differ between the themes: fetch them again when `view.dark` changes.
- `cv:pointer()` gives `x, y, inside, down` for the pointer over the canvas; read it in `frame`. `cv:count()` is the number of operations the drawing holds.
- There is no text or image on a canvas: put a `ui.text` over it with `pin`.
- To redraw less, stack two canvases in a `ui.box`: one in the flow, one with `pin = { left = 0, top = 0, right = 0, bottom = 0 }` above it. Paint, below, keeps finished strokes on one and the stroke under the pointer on the other.

For thousands of objects, fill a `buffer` and draw it in one call:

| Call | Each record, little-endian | Bytes |
|---|---|---|
| `cv:circles(buf, n)` | `x, y, r` as f32, colour as u32 | 16 |
| `cv:rects(buf, n)` | `x, y, w, h, radius` as f32, colour as u32 | 24 |
| `cv:lines(buf, n)` | `x1, y1, x2, y2, width` as f32, colour as u32 | 24 |

#### Frames and input

A tile that moves by itself calls `tile.animate(true)` and exports `frame(dt)`, where `dt` is the seconds since its last frame, at most 0.1. Move things by `dt`, never by frames: a tile that costs too much gets fewer frames.

A `frame` that only sets `ui.live` values and draws on canvases returns `false`: both show at the next paint and attn skips `render`, so the frame costs the app almost nothing. Motion, Board and Game below move this way. Any other result, nothing included, renders: return one from a frame that changes what `render` builds.

- A tile gets frames only while it is shown. A hidden tile runs nothing. A game pauses itself on `changed("shown")`.
- Call `tile.animate(false)` once nothing moves, as Board does when the dropped card settles. A tile at rest costs nothing.
- For things that settle, let attn animate: `layout = true`, `enter`, `exit` and `matched` cost no script time.

#### Limits

attn keeps every tile inside these limits, and a tile cannot turn them off.

- One entry (the top level, a `frame`, a `render` or a handler) stops after 8 ms of CPU; the top level gets 150 ms when the tile starts.
- All shown tiles share 8 ms of each display frame, counted as the time the app takes to draw what they changed. A tile that takes more gets fewer frames: its own motion slows, and the app's does not.
- One render builds at most 4,000 elements. Use `ui.virtualList` for long lists.
- A tile's canvases hold at most 50,000 operations together (a path or a fill counts one per point), at most 16 canvases, and paint each point of their area at most 64 times a frame.
- A tile's script holds at most 4 MB of memory.
- Each cut or limit is a strike. Three strikes in 10 seconds stop the tile: attn shows why, with a Restart button, in its place.

#### Pressing the tile

The guide's start says how to see the tile with `attn view shot` and press its keys with `attn view press`. `attn view --help` lists every flag. In a scripted tile, `attn view press` takes the script's key names and the pointer:

- `attn view press --path <folder>/view.md <key>...` presses keys by the names `e.name` lists in `ui.keys`, each with an optional `Shift+`. A single character no listed key takes, such as `é`, reaches `onText`. The keys that nothing in the tile took come back as `missed`.
- `attn view press --path <folder>/view.md --hover 120,80` moves the pointer to a point with no button down, so a canvas's `onPointer` and `cv:pointer()` hear it: take a shot after it to see what the tile shows under the pointer. `--at 120,80` moves the pointer to a point and presses there, and `--from 40,60 --to 240,60` drags, reaching `onPress`, `onDrag` and `onPointer` as the pointer would. Points count from the tile's top left. The shot holds one pixel a point, so a point you read off the picture is the point to press.

The user keeps the keyboard and the pointer meanwhile: the tile keeps your last point as its pointer only until the user's own pointer moves over it, and `onHover` and the `hover` look follow the user's pointer alone, so a hover you need to check belongs in a canvas's `onPointer`. A press cannot start the view's commands, answer a confirmation, type in a field, or send the answers.

#### When it goes wrong

A script that fails to start, errs in an entry, or is stopped shows attn's card in its place with the reason, and `attn view read --path <folder>/view.md` lists the same problem with the script's line, such as:

```text
problem: line 177: runtime error: board.luau:177: attempt to index nil with 'title'
stack traceback:
	[C]: in ?
	board.luau:177: in function 'render' Fix board.luau and save it: the tile runs the new script at once, and this problem goes when it runs.
script: board.luau (runs in the app)
```

attn checks a script only by running it, in the app, while a window shows its tile: a script that does not parse shows as a problem then, with its line. So read the `script:` line of `view read` first:

- `script: board.luau (runs in the app)`: a window runs it, and the problems listed are all it has.
- `script: board.luau (not running: ...)`: no window shows the tile now, as when it opened behind another tab or the user went to another desktop, so nothing checks the script you saved. Ask the user to show the tile, then read again.

The plain `view read` lists the answers the script gave (`answer: name = value`) and each source's state. `attn view read --path <folder>/view.md --json` also gives the values, under `values`: one entry per source, whose `values` are what `tile.value` returns for that source's `as=` name, which `sources` lists.

#### Reference tiles

Each tile below runs as it is. Copy one, then change it.
