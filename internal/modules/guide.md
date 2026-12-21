# Write or change a module

A module is a folder in your profile that changes what attn shows. Its `module.toml` declares screens. Each screen draws in a place, the sidebar, a tile or the title bar, from a Luau script or from a surface that the module's program writes (see "A surface"). attn feeds every screen attn's own data, such as the profile's agents, desktops and seeds, and the module's own data, as keyed lists. The built-in `sessions` module draws the attention queue flow's sidebar while the person's `sidebar.screen` setting is `sessions/sessions`. A sidebar screen replaces that flow's sidebar alone: the desktop flow shows attn's own desktop sidebar whatever `sidebar.screen` names, and the screen keeps its state there, so it shows as it was when the queue flow comes back.

Change a module only when the person asks for a change to what attn shows. A module runs in every app that shows the profile.

## Change a module

1. Run `attn module ls` to find the module, and `attn module show <module>` to see its screens and places.
2. Run `attn module edit <module>`. It prints the module's folder. The first edit of a built-in module copies it into your profile.
3. Read the screen's script in that folder. Run `attn module guide types` for every field of the data a screen reads. On the desktop a screen also reads what only the app knows: the agents on screen, crew members, harness names, automation runs, the keys bound to attn's actions and unread critical notifications. The phone feeds none of these, so a screen draws without them there.
4. Edit the script. Keep the first argument of each `kept.list` call and the `key` of each `ui.list` as they are (see "How a screen draws"). attn matches the new version's lists to the old ones by them, so the person's cursor and scroll position stay where they were.
5. Run `attn module apply <module>`. attn checks the folder, starts each screen once against empty data, and refuses a folder with a problem, naming it. It refuses a screen that requires `@attn/tile`, which is for views: a screen reads its size with `attn.box()` and changes something later with `task.delay`. The running version stays until an apply succeeds.
6. Run `attn module show <module>` once the person has used the screen. It lists, for each screen, the errors its draw or handlers raised, with the line. Fix each one and apply again. A screen that no window shows has no problems listed, so ask the person to open it first.
7. Tell the person what changed and how to go back.

Each app that shows the profile starts the new version within a frame. Each matched list keeps its cursor and scroll, and attn places its items again with the new version's `order` function. Values the script keeps in its own variables, such as whether a section is open, start again from the script's first values.

To go back, run `attn module undo <module>`: the version before runs again, or the built-in after a built-in module's first version, and the folder keeps your edits. To drop your profile's copy of a built-in module, run `attn module restore <module>`.

To show a screen, the person runs **Show <Screen> in a tile** from the palette. <Screen> is the module's title when the module has one screen that opens in a tile, such as **Show Sessions in a tile**, and `<module title>: <screen title>` otherwise, such as **Show Glance: Inbox in a tile**, where a screen's title is the `title` its `[screen]` gives, or its name with its first letter capitalized and dashes as spaces. The tile carries the same title. In the attention queue flow, a `sidebar` screen also has **Show <Screen> in the sidebar**, which sets `sidebar.screen` to `<module>/<screen>`. While it shows, the same command reads **Show attn's own sidebar** and empties `sidebar.screen`, which brings attn's own sidebar back.
## How a screen draws

A screen's script returns a table with `render`, which attn calls to draw the screen and again after each change the screen reads.

```luau
--!strict
local ui = require("@rune/ui")
local kept = require("@attn/kept")
local attn = require("@attn/attn")

local agents = kept.list("attn.sessions", {
	order = function(s, read)
		if not s.turn_owed then
			return nil
		end
		return { "waiting", s.turn_opened_at or "", s.id }
	end,
	row = function(s, read, at)
		return ui.row({ key = s.id, h = 28, px = 8, fill = if at.selected then "selected" else nil,
			role = "listitem", label = "Open " .. (s.label or s.id),
			onPress = function() attn.run("agent.open", { id = s.id }) end }, {
			ui.text(s.label or s.id, { size = 13, truncate = true }),
		})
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

- `kept.list(path, { order, row })` keeps a list over one of attn's keyed lists, such as `attn.sessions`, or over the module's own data, such as `tasks.todo` (see "A module's own data"). Call it at the top level of the script. A list that no `ui.list` draws, such as one a script reads with `list:items` and draws its own way, needs no `row`; `ui.list` over a list without `row` stops with an error.
- `order(item, read, key)` sees one item and its key, and returns its position: a list that attn compares part by part. The first part names the item's section. Return `nil` to leave the item out. `kept.desc(value)` marks one part, text, a number or a boolean, as compared in reverse: `{ "chats", kept.desc(chat.at), key }` puts the newest chat first. attn places items a few milliseconds at a time, so a change to many items shows over a few frames.
- `head(section)`, when the spec has it, builds the head of a section. `ui.list` draws it before the section's first item, in the same scroll. A head reads other data through `kept.read`, such as `kept.read.item("attn.beds", section)` for a list whose sections are bed ids. attn draws the head again when the list changes or a value it read changes. Group items under heads this way, in one list, not with one `ui.list` for each group.
- `row(item, read, at)` builds one row; `at.key` is the item's key. attn builds rows only while they are on screen, and builds a row again only when its item, what it read, or `at.selected` changes.
- `read.item(list, key)` and `read.value(...)` read other data. attn records each read and runs the function again for an item only when something it read changes. Read the narrowest value you need: an order function that reads a setting places every item again when that setting changes.
- `read.passed(time)` is false until an RFC 3339 time, and places the item again at that time. In a row, `read.since(time)` and `read.clock(time)` draw the row again each minute.
- Items, and every value `read` returns, are read-only. A write stops the function with an error.
- `ui.list({ from, key, sections, folded, scrollY, onOpen, rowHeight })` shows a list. `sections` shows only the items of the sections it names, in the order it names them, so a screen orders its groups apart from their names. `folded` names sections whose head shows without their items. The list scrolls on its own, so keep it the last child of a column that has `grow = 1` and `minH = 0`. With `scrollY = false` it scrolls with the part around it that has `scrollY = true`, so other parts, and other lists from the same kept list, sit above, between and below it in one scroll. ↑ and ↓ move one cursor over the items of every `ui.list` the screen draws from one kept list, in the order it draws them, and ↩ calls the `onOpen` of the list that draws the row. Draw a `ui.field`, `ui.keys`, `ui.popover` or `ui.menu` from `render`, anchored to a part of the row where it needs one, not from a row or a head: attn builds a row once and keeps it, and forgets these parts when the screen draws again.
- `list:sections()` names the sections that hold an item, in the list's order. `list:count(section)` and `list:len()` count placed items. `list:items(section, n)` returns placed items in the list's order, read-only: of one section, or of all when `section` is nil, and the first `n`, or all when `n` is nil. `list:keys(section, n)` returns their keys, in the same order. None of them builds rows.
- `attn.run(command, args)` runs a command and returns `{ outcome, reason, run }`: `ok`, `refused` with a reason, or `unknown`, with a reason when the home gave one. For the module's own command, `run` is the run id attn handed its program (see Programs), also when the answer never came, so a screen tells apart two runs of one command with the same args. It runs only from the person's own act: a press, a key or typed text, a submit, a paste, a menu pick, a drop or a link's press. A hover, a field's `onFocus`, a drag's move and a scroll run none. A handler runs one command this way, or one write; once `attn.run` has answered, the handler may only write its module's data (see "A module's own data"). attn's own commands are its actions, named by action id, as attn's keymap names them. These take the agent `args.id` names: `agent.open`, `chat.model` (`args.harness`, `args.model`, `args.effort`; without them attn opens its model picker for that chat), `session.settle`, `session.snooze` (`args.until`: an RFC 3339 instant or one of `30m`, `1h`, `2h`, `4h`, `8h`, `tomorrow`, `saturday`, `monday`; without it attn asks the person), `session.unsnooze`, `session.priority` (`args.on`; without it the priority flips), `session.rename` (`args.name`; without it attn asks the person), `session.reload`, `session.close`, `session.cancelCountdown`, `session.wait` (`args.until`, as for a snooze), `session.phoneNotifications` (`args.level`: `all`, `attention`, `none`, or `default` for the profile's own; `args.until` ends a level early) and `desktop.moveTo` (attn asks the person which desktop). `desktop.goTo` takes the desktop `args.id` names. `module.showScreen` shows the screen `args.screen` of the module `args.module`, or of the screen's own module, in a tile on the current desktop, as `attn.subject` says, and refuses a screen that does not open in a tile. `link.open` opens `args.url`, an `http` or `https` address, and refuses any other address with the reason. `args.where` is `tile` for attn's browser tile on the current desktop or `default` for the default browser, and any other value is refused. Without `where` it opens as a link in a document does: in the tile while ⌘⇧ is held, otherwise in the default browser. Where attn shows no web pages or no desktop is current, the tile's address opens in the default browser. These take the crew member `args.member` names, a key of `attn.crew`: `crew.start` (which shows the agent it started), `crew.close` (asks the member to close) and `crew.details`. While `bots_enabled` and `chat_agents_enabled` are on, these act on bots, where `args.bot` is a bot's id or name: `bot.new` (`args.name` makes the bot and opens its chat; without it attn opens the sidebar name box), `bot.set` (`args.bot`, and any of `args.name`, `args.description`, `args.instructions`), `bot.remove` (`args.bot`; attn asks the person to confirm, naming what goes and what stays) and `bot.page` (`args.bot`; opens or focuses the bot's page tile on the current desktop). These run as their keys would: `crew.manage`, `chief.setup`, `notifications.toggle`, `automations.toggle`, `session.goToDashboard`, `session.jumpToWaiting`, `session.nextRun`, `sidebar.agentList`, `desktop.overview`, `ui.actionMenu` and `session.toggleSidebar`. A command that changes the home gives its outcome once the home answers. On the phone a screen runs only `agent.open`; the others refuse with their reason. `data.put` and `data.remove` change the module's own data. Any other name runs the module's own `[command.<name>]`.
- `attn.now()` is the time as RFC 3339, for a handler to stamp what it writes.
- `attn.box()` is `{ w, h }`, the size of the screen's drawing in points: `0, 0` before the first layout, so treat 0 as wide. A screen whose `render` read it draws again when the size changes.
- `attn.scrollIntoView(key)` scrolls the part keyed `key` into view once the handler's change is drawn, moving the scrolling parts around it just far enough.
- `task.delay(seconds, fn)` runs `fn` once, `seconds` from now, such as to hide a status line a while after it shows. attn draws nothing while it waits, and draws the screen again once `fn` has run. Keep a screen still this way rather than drawing it each frame.
- A column with `scrollY = true` scrolls its children, and with `stickBottom = true` too it stays at its bottom as children arrive, as a chat does, while the person has not scrolled up from it.
- A screen in a tile takes the keyboard when its tile does. Once the person moves to the tile with attn's keys, the first part of the screen that takes the keyboard has it, so the screen's keys work at once. A part the screen gave the keyboard with `attn.focus` keeps it.
- Escape backs out of a screen one step at a time. Each press does the first of these steps that applies:
  1. attn closes its own open layer, such as the palette or a dialog.
  2. An open `ui.menu` or `ui.popover` with `onDismiss` closes.
  3. The screen's keys run. A focused `ui.field` whose `keys` name Escape takes the press. Otherwise the innermost `ui.keys` around the focus that names Escape takes it.
  4. A focused field, a `ui.field` or a surface's `field`, lets go of the keyboard. It keeps its text, a `ui.field`'s `onFocus` hears false, and the `ui.keys` around it take the keyboard.
  5. In a tile, attn leaves the tile, and ↩ on the tile goes back in. In the sidebar and the title bar, attn takes its keys back.

  attn's own keys, such as the palette and the move to another tile, always work before the screen's keys. Name Escape in a screen only while it has somewhere to go back to, such as the list behind an open chat, so the person can always leave.
- `attn.text(key)` is the text of the screen's `ui.field` keyed `key`, or an empty string, in `render` and in handlers. A `render` that reads it draws again as the text changes.
- `attn.setText(key, text)` puts `text` in the screen's `ui.field` keyed `key`, all of it selected, so typing replaces it, as a rename starts from the name it changes. In the step of the person's press or key it applies at once. After the handler waited on `attn.run`, it applies only if the person has not typed in that field since the press, so it never overwrites what the person is typing. It returns whether it applied. From `render` or a row it is an error. To keep a field's text when its command is refused, leave `clears` out and call `attn.setText(key, "")` once the outcome is `ok`.
- `attn.subject()` is what the screen's tile was opened for, such as `{ bot = "b-1" }`, or nil. `module.showScreen` takes it as `args.subject`, any value, and goes to the tile of the same screen and subject on the current desktop, or opens a new tile. A tile keeps its subject for its life. A screen in the sidebar or the title bar, or opened from the palette, has none. Each tile keeps its own fields' text and lists' cursors, so two tiles of one screen never share a draft.
- `attn.focus(key)` hands the keyboard to the screen's `ui.field`, `ui.list` or `ui.keys` keyed `key` once the handler's change is drawn, so a key can move the person from a list into a field and back. When the screen draws no part with that key, the keyboard stays where it is.
- A key names a part only in its own drawing. When one screen is drawn twice, such as in two tiles, or when two modules use the same key, `attn.focus`, `attn.scrollIntoView` and the `anchor` of a `ui.popover` or `ui.menu` act only on the drawing that asks. The `key` in the event a handler receives is the key as the script wrote it. Give each `ui.keys` a `key`, as each `ui.field` has one: attn refuses a screen that draws a `ui.keys` without one.
- With the attention queue flow on, attn's next and previous agent (⌘↓ and ⌘↑) follow the first list of the sidebar's screen.

## attn's elements in a screen

- `ui.popover({ key, anchor, open, side, align, gap, w, label, onHover, onDismiss }, children)` draws beside the element keyed `anchor`, a part of a list row included. It draws its children in attn's own panel, so give its child no fill, border or shadow of its own. A popover is as wide as what it holds; give one that holds a `ui.field` a width `w`, as a field fills the width it is given. The script owns `open`. With `onDismiss`, the open popover holds the keyboard and the screen behind it waits, and Escape or a press outside it runs `onDismiss`, which closes it by setting `open` to false. Give a menu `onDismiss`; leave it off a peek that opens on hover.
- `ui.menu({ key, anchor, open, align, label, title, items, note, onPick, onDismiss })` draws attn's row menu beside the element keyed `anchor`, holding the keyboard on its first item, as attn's own menus do: ↑ and ↓ choose, Return or a press runs `onPick` with the item's `key`, and Escape or a press outside runs `onDismiss`. Each item is `{ key, label, detail, icon }`, or `{ separator = true }` for a line between groups. `align` is `end`, under the anchor's end, or `start`. `title` heads the items in capitals, and `note` is a line under them.
- `ui.drop({ key, desktop }, children)` lays out its children as `ui.col` does, and a tile the person drags out of a desktop and lets go over them moves to the desktop with the id `desktop`, as on a desktop of attn's own sidebar. It takes drops in the sidebar's screen. While a tile is dragged, `attn.drag` holds `from`, the id of the desktop it comes from, and `to`, the id of the desktop it would land on, so the screen can mark both; `attn.drag` is empty otherwise.
- `ui.logo({ harness, state, label })` draws the logo of the harness with the id `harness`, such as an agent's `agent`, in the ring attn's sidebar gives an agent in that `state`: `working`, `waiting_input`, `pending_approval`, `scheduled`, `idle` or `recoverable`, and `unknown` for any other; without `state`, or with `launching`, the logo has no ring, as attn draws a terminal's. A harness attn does not know draws attn's mark for one. `label` names it for assistive technology.
- `ui.field({ key, label, placeholder, lines, clears, onChange, onSubmit, onPaste, keys, whenEmpty, onKey, onFocus })` is attn's text field, of one line. With `lines = n` it holds several lines and shows `n` of them: Return adds a line, and Cmd+Return or Ctrl+Return runs `onSubmit`. `onChange` and `onSubmit` get an event whose `text` is the field's text. attn keeps the text under the screen and `key`, so it outlasts a new version of the module. With `clears = true`, a submit empties the field once `onSubmit` has its text. Pasted text goes into the field. A pasted picture goes to `onPaste`, whose event has `kind = "image"`, `width`, `height` and `src`, such as `pasted/<id>.png`, or `error` for a picture over 20 MB. attn sends the PNG to the home, wherever it is, into the module's files folder under `src`, and keeps it there at least a day. `ui.image({ src = e.src })` draws it at once. Pass `src` to a command whose program reads the file in `ATTN_MODULE_FILES`: a command the screen runs waits until its pasted pictures have reached the home, and is refused with the reason when one did not. `keys` binds keys of the field's own, in the form `ui.keys` takes, to `onKey`, so the field does not type them; a key also named in `whenEmpty`, such as `whenEmpty = { "Backspace" }`, is bound only while the field is empty. `onFocus` hears `focused`, true as the field takes the keyboard and false as it lets it go.
- `ui.button({ label, look, disabled, onPress })` is attn's button, with `look` one of `primary`, `quiet` or `danger`. With `icon` and `key`, it draws attn's icon of that name as an icon button, with `label` as its name.
- `ui.icon(name, { size, color })` draws one of attn's icons, with `size` `"small"` or regular and `color` one of attn's palette names.
- `ui.well({ key }, children)` holds its children in the tonal well attn's sidebar holds the agents that owe a turn in, such as a head and a `ui.list` with `scrollY = false`.
- `ui.image({ key, src, w, h, fit, radius, alt, help, onPress })` draws a picture from the module's files folder (`ATTN_MODULE_FILES`) or bundled inside the module's folder. `src` is the picture's relative path, such as `photos/12-345.jpg` or `logo.png`. `w` and `h` are required, in points: the part keeps that size while the picture comes, so nothing moves when it arrives. By default the whole picture sits inside the box; `fit = "fill"` covers the box and crops what overflows. `alt` says what the picture is, and shows in the box when attn cannot show the picture: a missing file, a file that is not a PNG, JPEG, GIF, WebP, AVIF, BMP, ICO or SVG picture, or one over about 6 MB. The phone shows `alt`. An animation shows its first frame. Programs write runtime pictures into `ATTN_MODULE_FILES` (see Programs).

## A module's own data

A module keeps its own values at the home under each name its `module.toml` declares with `[data.<name>]`. The Mac's screens read them under the module's name, then the data's name: the tasks module's `[data.todo]` is `tasks.todo`. The phone is not sent them. A list of things is a keyed list, a map from each item's key to the item, so `kept.list("tasks.todo", spec)` lists the tasks, and a change to one task reaches the screen as that task's change.

A screen writes its own module's data with `attn.run("data.put", { path, value })` and `attn.run("data.remove", { path })`, from the person's press or key, where the data's `by` names the person. A handler's first `attn.run` is one command or one write, and it waits for the answer. After that, the handler may call `data.put` and `data.remove` as often as it needs, each after the one before it answered, and may run no other command. The path is the data's name, then a key at each level, separated by slashes, as `attn module data put` takes it. The home is the one writer: the screen shows the change when the home sends it back. `attn.now()` is exact to the second, so a key made from it needs a suffix when the screen already holds that key:

```luau
local function add(title: string)
	local added = attn.now()
	local key, n = added, 1
	while kept.read.item("tasks.todo", key) ~= nil do
		n += 1
		key = added .. "-" .. n
	end
	attn.run("data.put", { path = "todo/" .. key, value = { title = title, added = added } })
end
```

A handler that records what its command did runs the command first, then writes:

```luau
onPress = function()
	local draft = attn.text("draft")
	local sent = attn.run("reply", { text = draft })
	if sent.outcome ~= "ok" then
		attn.run("data.put", { path = "drafts/reply", value = { text = draft, reason = sent.reason } })
	end
end
```

An agent writes the same data from the command line with `attn module data put <module> <path> '<json>'` where the data's `by` names `agent`, and the module's program with its put and remove lines (see Programs). No screen needs to be open.

## module.toml

| Key | Takes |
|---|---|
| `name` | The module's name, the same as its folder, and not `attn`. Required. |
| `title` | The name people see. Required. |
| `[screen.<name>]` | `script`: a `.luau` file in the folder, or `surface`: the name of a `[data.<name>]` whose surface the module's program writes (see "A surface"), never both. `place`: `sidebar`, `tile` or `title-bar`. `title`: the screen's name people see, its name with a capital when absent. A tile that shows the screen, and its palette command, carry the module's title alone when the module has one screen that opens in a tile, and `<module title>: <screen title>` otherwise. A `title-bar` screen takes `at`: `start` (after attn's own tools), `end` (before attn's own panels, the default) or `middle`. A `middle` screen stands in for attn's attention queue bar only while its module fills the sidebar, in the queue flow, with the sidebar hidden. |
| `[data.<name>]` | Values the module keeps at the home, read by screens as `<module>.<name>` and with `attn module data get`, and changed with `attn module data put` or a screen's `data.put`. `keep = true` saves them across restarts, as one JSON file for each name. `by`: who may change them, `["person"]` when absent. |
| `[program.<name>]` | A process attn runs for the module once the person starts it. `run`: the command and its arguments. `start`: `"always"` or `"on-call"`, or `every`: `"1m"` (see Programs). |
| `[command.<name>]` | A command that `attn module run` hands to a program. `effect`: `read`, `record` or `act`. `by`: `["person"]`, `["agent"]` or both. `program`: the program that runs it. |

## Programs

A program is a process at the home that keeps the module's data and runs its commands. attn starts it only once the person starts it, and `attn module programs` says how each runs and names the file that holds its standard error. It runs in a fresh copy of the applied version's files, so it keeps what must outlast it, such as caches and journals, in the folder `ATTN_MODULE_FILES` names; a script the person runs by hand finds that folder with `attn module files <module>`. A version that changes only screens, data or commands leaves it running. A version that changes its `[program.<name>]` entry, or any file but `module.toml` and the screens' Luau files, the `.luau` and `.luaurc` files no program's `run` names, stops it until the person starts it again; `attn module programs` shows it `changed`. The person starts or stops every program of the module at once by naming none. attn closes its standard input to stop it, and ends it 3 seconds later. What it writes until it exits still counts, so a program can mark what it was still doing, unless attn has started it again by then.

A program whose `start` is `"on-call"` runs no process while it waits. A call for one of its commands starts one, and attn closes its standard input once no call is open, so it exits. A call that comes while it exits starts a new process once it has ended, so a program never runs two. A program that runs `every` takes no calls: an apply refuses a `[command]` that names one.

On the desktop a screen reads each program's state in `attn.programs`, keyed `<module>/<program>`: `stopped`, `changed`, `crashed` when attn stopped restarting it, or `started` while the person has it started, whether a process runs now or not. It changes as a program starts, stops or crashes for good, or a version is applied.

In a tile, attn draws a notice above the screen, naming each program of its module that is `stopped`, `changed` or `crashed`, with a Start button that starts every program of the module. The key `r` does the same while no field of the screen has the keyboard. attn takes that `r` before the screen's keys hear it, so a screen's own binding of `r` works again once the notice is gone.

A picture for `ui.image` goes in the module's files folder too. Write the whole file under another name in the folder and rename it, and only then put its name into the module's data, so a screen never reads half a file. attn reads a picture once while a screen shows it, so give a changed picture a new name.

A program writes one JSON object a line to its standard output:

- `{"put": ["inbox", "chats", "111"], "value": {...}}` sets the value at a path in the module's data. The path starts with a `[data.<name>]`. A map's keys are a keyed list that a screen reads with `kept.list("<module>.inbox.chats")`. After the first put of a map, put its items one by one, so each screen hears only what changed.
- `{"remove": ["inbox", "chats", "111"]}` takes the value at the path away.
- `{"changes": [{"put": ["inbox", "chats", "111"], "value": {...}}, {"remove": ["inbox", "chats", "112"]}]}` writes several puts and removes as one: all apply, with one save for each data name and one change each screen hears, or none does and the program's standard error file says why.
- `{"get": ["inbox", "chats"]}` asks for the value at a path in the module's data, such as what it kept with `keep = true` before attn restarted. attn answers each get on the program's standard input, in the order asked, and the answer sees the program's own earlier lines: `{"got": ["inbox", "chats"], "value": {...}}`, `{"got": [...]}` with no value when the path holds nothing, or `{"got": [...], "reason": "..."}` when attn refused it.
- `{"done": "<call>", "outcome": "ok"}` answers a call. The outcome is `ok`, `refused` with a `reason`, or `unknown` with a `reason` when the program cannot tell whether it acted, such as a send the service never confirmed.

It reads `{"call": "<run id>", "command": "<name>", "args": {...}}` from its standard input for each run of a command it runs, and answers each call once, in any order. A call the program never answers ends `unknown` when the program ends. attn never hands a run id to a program twice, so a program that sends the run id with a side effect, such as an id for a message to a service that drops a repeated one, acts at most once. A line longer than 16 MiB ends the program as broken.

## A surface

A screen whose `[screen.<name>]` gives `surface = "<data>"` draws, with no script, the tree of nodes that the module's program writes to that `[data.<data>]`. The program describes what shows, such as a board's lanes and cards, and attn draws each node in its own look, keeps the person's typing and drags, and sends their actions to the program as the module's commands. It requires the experimental setting `surfaces_enabled`; while it is off, the app shows no surface screen and attn refuses each surface line. When the setting changes, attn starts each running program of a module with a surface again, so it says hello and draws under the new setting. `attn module guide surface` lists each kind of node, with its props and events. The example Kanban module, a Python program, is in attn's repository at `examples/modules/kanban`.

A node is `{"id": "c1", "k": "card", "p": {...}, "c": [...]}`: an id unique in the surface, without `/`, its kind, its props, and its children in order. A program writes a frame, one line that changes the surface as a whole:

- `{"surface": "board", "nodes": [...]}` sends the whole tree. attn keeps the nodes that stay the same and writes only what changed, so a program can send its whole surface after each change.
- `{"surface": "board", "ops": [...]}` changes it op by op, in order: `["add", id, parent, before, node]` adds a node and its children under `parent` (`""` for the top) before the sibling `before`, or last when `before` is null; `["set", id, props]` changes props, and a null prop removes it; `["text", id, "append" | "replace", text]` changes a text's `text`; `["move", id, parent, before]` moves a node with its children; `["del", id]` deletes a node with its children.

Each screen hears a frame as one change. attn refuses an op that breaks the tree, such as a kind it does not draw, a move under the node's own child, or an add of an id that exists with other content, and applies the rest. It tells the program on its standard input: `{"refused": {"surface": "board", "op": 2, "id": "c9", "reason": "..."}}`. A program that writes `{"hello": 1}` hears `{"hello": 1, "version": <n>, "kinds": [...]}` with the kinds this attn draws, none while surfaces are off.

An event runs the action its node names in `actions`, such as `"actions": {"submit": "add"}`: attn runs the module's `[command.add]` with `surface`, the node's `id` and the event's fields as its args, so the action names one of the module's own commands. Until the command's outcome, the node shows that it is busy and ignores another press; a dropped node stays where the person dropped it. When the command ends `refused` or `unknown`, attn puts back what the person did and shows the reason at the node. A key in a node's `keys` runs its action the same way, and the node keeps the keyboard where the action moved it. An agent runs the same commands with `attn module run`. Neither `attn module data put`, a screen's `data.put` nor a program's put and remove lines change a surface's data: only surface lines do.

## When it goes wrong

- A refused apply names the file and the problem. Fix it and apply again.
- A script that fails while it draws shows the error in place of the screen, with a button to start it again.
- A handler that raises an error, such as an `onPress`, shows the person nothing. Find it with `attn module show`, as step 6 of "Change a module" says. The phone's screens are not reported to `module show`.
- An order function that fails leaves its item out, and the screen reports the error once.
- A script runs inside time and memory limits. Keep work out of `render`, and keep each order and row function to reading and comparing.

