--!strict
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local store = require("@attn/store")
local rough = require("./rough")
local letters = require("./letters")
local kinds = require("./kinds")
local strokes = require("./strokes")
local touches = require("./touch")
local deleted = require("./deleted")

local from_attn = store.of("attn")

type Item = { [string]: any }
type Change = { before: Item | false, after: Item | false }
type Changes = { [string]: Change }
--- Strokes that keep their points: how far all of them move and the `spot` where each was left, or their new color and
--- the one each had.
type Strokes = { dx: number, dy: number, spots: { [string]: number }, color: string?, had: { [string]: string } }
type Step = { changes: Changes, strokes: Strokes }

local LOOSE: { [string]: number } = { neat = 0, hand = 1.3, loose = 2.8 }
local SHAPE = { box = true, ellipse = true, database = true }
local TOOLS = {
	{ key = "v", tool = "select", says = "Select, move and resize" },
	{ key = "r", tool = "box", says = "Box" },
	{ key = "o", tool = "ellipse", says = "Ellipse" },
	{ key = "a", tool = "arrow", says = "Arrow" },
	{ key = "p", tool = "pen", says = "Pen" },
	{ key = "e", tool = "eraser", says = "Eraser" },
	{ key = "t", tool = "text", says = "Text" },
}
local INK = 1.8
local WORLD = 20000
local PAPER = { x = 0, y = 0, w = 800, h = 1130 }
local ON_PAPER: { [string]: string } = {
	text = "#1b1b1f", accent = "#1f5fc4", success = "#1f7a40", warning = "#a85b00", error = "#c22f2a", muted = "#77767d",
}

type Region = { x: number, y: number, w: number, h: number }
type Sheet = { canvas: any, name: string, at: any, by: any, seen: any, region: Region }

local ink, halo = attn.canvas("ink"), attn.canvas("halo")
local ROOM, SMALLEST = 800, 400

local function sheet(name: string, seen: number): Sheet
	return { canvas = attn.canvas(name), name = name, at = ui.live(0, 0), by = ui.live(1), seen = ui.live(seen), region = { x = -ROOM, y = -ROOM, w = SMALLEST + 2 * ROOM, h = SMALLEST + 2 * ROOM } }
end
local sheets = { sheet("paper", 1), sheet("paper-2", 0) }
local front, filling = 1, 1
local paper_at, paper_by = ui.live(0, 0), ui.live(1)

local board: string? = nil
local page: string? = nil
local tool = "select"
local color, fill = "text", "none"
local zoom, ox, oy = 1, 0, 0
local scroll = { x = 0, y = 0 }
local selected: { [string]: boolean } = {}
local live: { [string]: any }? = nil
local editing: { id: string, key: string, was: string, filled: boolean, item: Item?, kept: Item | false }? = nil
local texts = 0
local menu: string? = nil
local naming: string? = nil
local undone: { Step } = {}
local done: { Step } = {}
local said, said_at = "", 0
local sending = false
local names_shown = false
local last_down = { at = 0, id = "" }

--- What the person made of an item, until the home has it. A stroke that keeps its points has no value until `value_of`
--- puts together what the home has and where the stroke is now.
type Own = { value: (Item | false)?, item: Item?, known: { [string]: boolean }?, sent: boolean?, only: string? }
type Watched = {
	list: any, parsed: { [string]: Item }, why: { [string]: string }, touched: { [string]: boolean }, added: number,
	mine: { [string]: Own }, written: { [string]: string }, done: { Step }, undone: { Step },
}
local watched: { [string]: Watched } = {}
local held, arrows = 0, 0
local freed: { [string]: boolean } = {}
local items: { [string]: Item } = {}
local order: { string } = {}
local mine: { [string]: Own } = {}
local written: { [string]: string } = {}
local bad: { string } = {}
local unplaced = false
local fitted, fitting = 0, 0
local unseen_ids: { [string]: boolean } = {}
local opened_at = 0
local glow: { [string]: number } = {}
local loaded: string? = nil
local dirty = true
local full = 0
local only_in_view = false
--- How many points the sheet that shows still holds while the other one is filled.
local shown = 0
local unread = false
local stale, unsketched = false, false
local painted = 0
local painted_ids: { string } = {}
local painted_as: { [string]: Item } = {}
local lacks = false
type Shape = { sign: string, lines: rough.Lines, hatch: rough.Lines?, weight: number }
local shapes: { [string]: Shape } = {}

local function watch(on: string): Watched
	local was = watched[on]
	if was then
		return was
	end
	local w: Watched = { list = nil, parsed = {}, why = {}, touched = {}, added = 0, mine = {}, written = {}, done = {}, undone = {} }
	w.list = store.list("items", on, {
		order = function(raw, _, id)
			if on == page and on == loaded then
				w.added += if w.parsed[id] or w.why[id] then 0 else 1
				w.parsed[id], w.why[id] = kinds.parse(id, raw)
			else
				w.parsed[id], w.why[id] = nil, nil
			end
			w.touched[id] = if on == loaded then true else nil
			return { "all", type(raw) == "table" and kinds.number(raw.z) or 1e6, id }
		end,
	})
	watched[on] = w
	return w
end

local function ends(it: Item, moved: ((string) -> Item?)?): (number, number, number, number)
	local a = it.from and (if moved then moved(it.from) else nil) or (it.from and items[it.from])
	local b = it.to and (if moved then moved(it.to) else nil) or (it.to and items[it.to])
	a = if a and a.kind ~= "arrow" then a else nil
	b = if b and b.kind ~= "arrow" then b else nil
	local x1, y1 = it.x or 0, it.y or 0
	local x2, y2 = it.x2 or x1 + 80, it.y2 or y1
	if a then
		x1, y1 = a.x + a.w / 2, a.y + a.h / 2
	end
	if b then
		x2, y2 = b.x + b.w / 2, b.y + b.h / 2
	end
	local ax, ay, bx, by = x1, y1, x2, y2
	if a then
		ax, ay = kinds.edge(a, x2, y2)
	end
	if b then
		bx, by = kinds.edge(b, x1, y1)
	end
	if a and b then
		for _, other in items do
			if other.kind == "arrow" and other.from == it.to and other.to == it.from then
				local long = math.max(math.sqrt((bx - ax) ^ 2 + (by - ay) ^ 2), 1)
				local nx, ny = -(by - ay) / long * 9, (bx - ax) / long * 9
				return ax + nx, ay + ny, bx + nx, by + ny
			end
		end
	end
	return ax, ay, bx, by
end

local function box_of(it: Item): (number, number, number, number)
	if it.kind == "arrow" then
		local x1, y1, x2, y2 = ends(it)
		return math.min(x1, x2), math.min(y1, y2), math.abs(x2 - x1), math.abs(y2 - y1)
	end
	return it.x, it.y, it.w, it.h
end

local function holds(r: Region, it: Item): boolean
	local x, y, w, h = box_of(it)
	return x >= r.x + 4 and y >= r.y + 4 and x + w <= r.x + r.w - 4 and y + h <= r.y + r.h - 4
end

local function meets(r: Region, it: Item): boolean
	local x, y, w, h = box_of(it)
	return x < r.x + r.w and y < r.y + r.h and x + w > r.x and y + h > r.y
end

--- Whether the paper needs drawing anew. Strokes on top of what it shows are added to it instead.
local function outdated(suspects: { [string]: boolean }): boolean
	if lacks or #order < #painted_ids then
		return true
	end
	for i, id in painted_ids do
		if order[i] ~= id then
			return true
		end
	end
	for i = #painted_ids + 1, #order do
		local it = items[order[i]]
		if it.kind == "arrow" or not holds(sheets[filling].region, it) then
			return true
		end
	end
	for id in suspects do
		local was, now = painted_as[id], items[id]
		if was and now and not kinds.looks_as(was, now) then
			return true
		end
	end
	return false
end

local function drop_arrows_without_an_end()
	local function lost(id: string?, x: number?): boolean
		return id ~= nil and x == nil and (items[id] == nil or items[id].kind == "arrow")
	end
	local dropped = {}
	arrows = 0
	for _, id in order do
		local it = items[id]
		if it.kind == "arrow" then
			arrows += 1
			local gone = if lost(it.from, it.x) then it.from elseif lost(it.to, it.x2) then it.to else nil
			if gone then
				dropped[id] = true
				table.insert(bad, `{id} is joined to {gone}, which is not on the board`)
			end
		end
	end
	if next(dropped) then
		local shown = {}
		for _, id in order do
			if dropped[id] then
				items[id] = nil
			else
				table.insert(shown, id)
			end
		end
		order = shown
	end
end

--- Puts the place and color of a stroke in its saved value, or `only` one of them when an agent may have changed the other.
local function put_stroke(value: any, it: Item, only: string?)
	if only ~= "color" then
		value.x, value.y = it.x, it.y
	end
	if only ~= "place" then
		value.color = if it.color ~= "text" or value.color then it.color else nil
	end
end

local function value_of(on: string, id: string, own: Own): Item | false
	local value = own.value
	if value == nil then
		local base: any = store.read.value("items", on, id)
		value = if base then table.clone(base) else false
		local it: any = own.item
		if value then
			put_stroke(value, it, own.only)
		end
		own.value = value
	end
	return value :: Item | false
end

--- Whether the home has sent the page. On a phone, a page that opens for the first time arrives later.
local function here(): boolean
	local loaded_here: any = (store.read :: any).loaded
	return page ~= nil and (not loaded_here or loaded_here("items", page))
end

local function saved(id: string): Item | false
	local own = mine[id]
	if own then
		return value_of(page :: string, id, own)
	end
	if not page then
		return false
	end
	return store.read.value("items", page, id) or false
end

local READ = 0.002

--- Reads the items of a page that was left and is open again, some in each frame.
local function read_again(on: string, w: Watched, ids: { string })
	local t0 = os.clock()
	unread = false
	for _, id in ids do
		if not w.parsed[id] and not w.why[id] then
			if os.clock() - t0 > READ then
				unread = true
				attn.everyFrame(true)
				return
			end
			w.parsed[id], w.why[id] = kinds.parse(id, store.read.value("items", on, id))
		end
	end
end

local function under(a: string, b: string): boolean
	local p, q = items[a].z, items[b].z
	return if p ~= q then p < q else a < b
end

--- Marks an item that someone else changed.
local function notice(w: Watched, id: string)
	local echo = written[id]
	written[id] = nil
	if os.clock() - opened_at <= 2 then
		unplaced = unplaced or not (echo or live)
	elseif not (echo and w.parsed[id] and echo == kinds.sign(saved(id))) then
		glow[id] = os.clock()
		unseen_ids[id] = true
		attn.everyFrame(true)
	end
end

local function suspects_of(w: Watched): { [string]: boolean }
	local out = table.clone(w.touched)
	for id in mine do
		out[id] = true
	end
	for id in freed do
		out[id] = true
	end
	return out
end

--- The changed items of a page, whose own changes `own` holds.
type Unsent = { on: string, own: { [string]: Own }, written: { [string]: string }, ids: { string } }
--- What waits to be sent, the oldest first, and how many tasks send.
local unsent = { all = {} :: { Unsent }, senders = 0 }

--- A table that held a whole page stays that large when it is emptied, so these start anew.
local function settle(w: Watched)
	w.added = 0
	w.touched, freed = {}, {}
	if next(mine) == nil and unsent.senders == 0 and #unsent.all == 0 then
		w.mine, w.written = {}, {}
		mine, written = w.mine, w.written
	end
end

--- Whether the home has the item. Reading all of a stroke would copy its points.
local function holds_item(on: string, id: string): boolean
	return store.read.value("items", on, id, "type") ~= nil or store.read.value("items", on, id) ~= nil
end

--- Takes over the items that changed without going through all others. Returns false when it cannot.
local function sync_changed(w: Watched): boolean
	local len = w.list:len()
	local suspects = suspects_of(w)
	local removed = 0
	for id in suspects do
		if (w.parsed[id] or w.why[id]) and not holds_item(page :: string, id) then
			w.parsed[id], w.why[id] = nil, nil
			removed += 1
		end
	end
	if #bad > 0 or len ~= held + w.added - removed then
		return false
	end
	local gone, new = {}, {}
	for id in suspects do
		local own, was = mine[id], items[id]
		local it = if own then own.item else w.parsed[id]
		if (not it and (if own then own.value else w.why[id])) or (was and was.kind == "arrow") or (it and it.kind == "arrow") then
			return false
		elseif was and it and was.z ~= it.z then
			return false
		elseif was and not it then
			if arrows > 0 then
				return false
			end
			gone[id] = true
		elseif it and not was then
			table.insert(new, id)
		end
	end
	if next(gone) then
		local left = {}
		for _, id in order do
			if not gone[id] then
				table.insert(left, id)
			end
		end
		order = left
	end
	for id in suspects do
		local own = mine[id]
		items[id] = if own then own.item else w.parsed[id]
	end
	table.sort(new, under)
	for _, id in new do
		if #order > 0 and under(id, order[#order]) then
			return false
		end
		table.insert(order, id)
	end
	for id in w.touched do
		if mine[id] then
			written[id] = nil
		else
			notice(w, id)
		end
	end
	for id in gone do
		selected[id] = nil
	end
	held, dirty = len, false
	settle(w)
	stale = stale or outdated(suspects)
	unsketched = true
	return true
end

local function sync()
	local first = loaded ~= page
	if page and not first and not unread and sync_changed(watch(page)) then
		return
	end
	if first then
		opened_at = os.clock()
		unseen_ids = {}
		glow, selected = {}, {}
		editing, live = nil, nil
		table.clear(shapes)
		painted_ids, painted_as, only_in_view = {}, {}, false
		fitted, fitting = 0, 0
	end
	loaded, dirty = page, false
	unplaced = unplaced or first
	items, order, bad = {}, {}, {}
	if not page then
		return
	end
	local w = watch(page)
	if first then
		mine, written, done, undone = w.mine, w.written, w.done, w.undone
	end
	local ids = w.list:keys("all")
	held = #ids
	read_again(page, w, ids)
	if unread then
		stale = true
		return
	end
	for _, id in ids do
		local own = mine[id]
		local it = if own then own.item else w.parsed[id]
		if it then
			items[id] = it
			table.insert(order, id)
		elseif not own and w.why[id] then
			table.insert(bad, `{id} {w.why[id]}`)
		end
		if w.touched[id] and own then
			written[id] = nil
		elseif w.touched[id] then
			notice(w, id)
		end
	end
	local suspects = suspects_of(w)
	settle(w)
	for id, own in mine do
		if own.item and not items[id] then
			items[id] = own.item
			table.insert(order, id)
		end
	end
	drop_arrows_without_an_end()
	for i = 2, #order do
		if under(order[i], order[i - 1]) then
			table.sort(order, under)
			break
		end
	end
	for id in selected do
		if not items[id] then
			selected[id] = nil
		end
	end
	if first or outdated(suspects) then
		stale = true
	end
	unsketched = true
end

local function changed(): boolean
	if dirty or unread or loaded ~= page then
		return true
	end
	if not page then
		return false
	end
	local w = watch(page)
	return w.list:len() ~= held or next(w.touched) ~= nil
end

local function hit(x: number, y: number, only_shapes: boolean?): string?
	local room = 7 / zoom
	for i = #order, 1, -1 do
		local it = items[order[i]]
		if it.kind == "arrow" then
			if not only_shapes then
				local x1, y1, x2, y2 = ends(it)
				if strokes.away(x, y, x1, y1, x2, y2) < room then
					return it.id
				end
			end
		elseif it.kind == "pen" then
			if not only_shapes and kinds.inside(it, x, y, room) then
				local p = strokes.points_of(it.points)
				for k = 1, #p - 3, 2 do
					if strokes.away(x - it.x, y - it.y, p[k], p[k + 1], p[k + 2], p[k + 3]) < room then
						return it.id
					end
				end
			end
		elseif kinds.inside(it, x, y, if only_shapes then room else 0) then
			return it.id
		end
	end
	return nil
end

local by_hand = type(attn.subject()) == "table" and (attn.subject() :: any).hand == true

--- The board that the phone's New button opens. It is saved with the first thing on it, so that one nobody wrote on
--- never exists. While it `waits` for its name, the screen shows no other board.
local scratch = {
	waits = by_hand and (attn.subject() :: any).new == true,
	id = nil :: string?,
	record = nil :: any,
	saving = false,
}
if scratch.waits then
	task.delay(5, function()
		scratch.waits = false
	end)
end

--- What is known of the open board: its name, style, paper and agent.
function scratch.board(): any
	return if scratch.record and board == scratch.id then scratch.record else board and store.read.value("boards", board)
end

--- Saves the board `on` if it is not yet, and returns how that ended if it is not saved.
function scratch.keep(on: string): any
	while scratch.saving do
		task.wait(0.05)
	end
	if not scratch.record or scratch.id ~= on then
		return nil
	end
	scratch.saving = true
	local out = store.put("boards", on, scratch.record)
	scratch.saving = false
	if out.outcome ~= "ok" then
		return out
	end
	scratch.record = nil
	task.spawn(function()
		store.put("last", "board", on)
		store.put("last", "opened", on, attn.now())
	end)
	return nil
end

local function style(): string
	local record: any = scratch.board()
	return if type(record) == "table" and LOOSE[record.style] then record.style else "hand"
end

local function weight_of(lines: rough.Lines): number
	local weight = 0
	for _, line in lines do
		weight += #line / 2
	end
	return weight
end

local function arrow_of(it: Item, loose: number, x: number, y: number): Shape
	local now = `{x} {y} {loose}`
	local was = shapes[it.id]
	if was and was.sign == now then
		return was
	end
	local lines = rough.line(0, 0, x, y, it.id, loose)
	for _, line in rough.head(0, 0, x, y, it.id, loose) do
		table.insert(lines, line)
	end
	local made = { sign = now, lines = lines, weight = weight_of(lines) }
	shapes[it.id] = made
	return made
end

local function shape_of(it: Item, loose: number): Shape
	local now = `{it.kind} {it.w // 1} {it.h // 1} {it.fill} {loose}`
	local was = shapes[it.id]
	if was and was.sign == now then
		return was
	end
	local lines
	if it.kind == "ellipse" then
		lines = rough.ellipse(it.w, it.h, it.id, loose)
	elseif it.kind == "database" then
		lines = rough.database(it.w, it.h, it.id, loose)
	else
		lines = rough.box(it.w, it.h, it.id, loose)
	end
	local hatch = nil
	if it.fill == "hatch" then
		hatch = rough.hatch(it.w, it.h, function(y)
			if it.kind ~= "ellipse" then
				return 0, it.w
			end
			local half = it.w / 2 * math.sqrt(math.max(0, 1 - ((y - it.h / 2) / (it.h / 2)) ^ 2))
			return it.w / 2 - half, it.w / 2 + half
		end, it.id, loose)
	end
	local weight = weight_of(lines) + (if it.fill ~= "none" then #lines[1] else 0) + (if hatch then weight_of(hatch) else 0)
	local made = { sign = now, lines = lines, hatch = hatch, weight = weight }
	shapes[it.id] = made
	return made
end

local budget = 0

local function trace(canvas: any, lines: rough.Lines, x: number, y: number, w: number, c: any)
	local sx, sy = (x - ox) * zoom, (y - oy) * zoom
	for _, line in lines do
		local n = #line
		local out = letters.scratch(n)
		for i = 1, n, 2 do
			out[i] = sx + line[i] * zoom
			out[i + 1] = sy + line[i + 1] * zoom
		end
		canvas:path(out, w, c)
		budget += n / 2
	end
end

local function trace_stroke(canvas: any, packed: buffer, x: number, y: number, w: number, c: any)
	local sx, sy = (x - ox) * zoom, (y - oy) * zoom
	local n = buffer.len(packed) // 4
	local out = letters.scratch(n)
	for i = 1, n, 2 do
		out[i] = sx + buffer.readf32(packed, i * 4 - 4) * zoom
		out[i + 1] = sy + buffer.readf32(packed, i * 4) * zoom
	end
	canvas:path(out, w, c)
	budget += n / 2
end

local function has_paper(): boolean
	local record: any = scratch.board()
	return type(record) == "table" and record.paper == true
end

local papered = false

local function on_paper(it: Item): boolean
	if not papered then
		return false
	end
	local x, y = it.x or 0, it.y or 0
	if it.kind == "pen" then
		x, y = x + buffer.readf32(it.points, 0), y + buffer.readf32(it.points, 4)
	else
		x, y = x + (it.w or 0) / 2, y + (it.h or 0) / 2
	end
	return x >= PAPER.x and y >= PAPER.y and x <= PAPER.x + PAPER.w and y <= PAPER.y + PAPER.h
end

--- The most points that `draw` puts on a canvas for `it`.
local function weigh(it: Item, loose: number, moved: ((string) -> Item?)?): number
	local label = if it.laid then 1 + letters.weight(it.laid) else 0
	if it.kind == "pen" then
		return buffer.len(it.points) // 8
	elseif it.kind == "text" then
		return label
	elseif it.kind == "arrow" then
		local x1, y1, x2, y2 = ends(it, moved)
		return arrow_of(it, loose, x2 - x1, y2 - y1).weight + label
	end
	return shape_of(it, loose).weight + label
end

local function draw(canvas: any, it: Item, loose: number, moved: ((string) -> Item?)?)
	local width = math.max(0.6, INK * zoom)
	local is_on_paper = on_paper(it)
	local shade = if is_on_paper then ON_PAPER[it.color] else it.color
	local fill_shade = if is_on_paper and it.fill_color then ON_PAPER[it.fill_color] else it.fill_color
	local ground = if is_on_paper then "#ffffff" else "bg"
	if it.kind == "arrow" then
		local x1, y1, x2, y2 = ends(it, moved)
		trace(canvas, arrow_of(it, loose, x2 - x1, y2 - y1).lines, x1, y1, width, shade)
		if it.laid then
			local mx, my = ((x1 + x2) / 2 - it.laid.w / 2 - ox) * zoom, ((y1 + y2) / 2 - it.laid.h / 2 - oy) * zoom
			canvas:rect(mx - 4 * zoom, my, (it.laid.w + 8) * zoom, it.laid.h * zoom, ground, 4)
			budget += 1 + letters.draw(canvas, it.laid, mx, my, zoom, it.laid.w * zoom, shade)
		end
		return
	end
	local sx, sy = (it.x - ox) * zoom, (it.y - oy) * zoom
	if it.kind == "text" then
		budget += letters.draw(canvas, it.laid, sx, sy, zoom, nil, shade)
	elseif it.kind == "pen" then
		trace_stroke(canvas, it.points, it.x, it.y, width * 1.2, shade)
	else
		local shape = shape_of(it, loose)
		if it.fill ~= "none" then
			local outline = shape.lines[1]
			local flat = letters.scratch(#outline)
			for i = 1, #outline, 2 do
				flat[i] = sx + outline[i] * zoom
				flat[i + 1] = sy + outline[i + 1] * zoom
			end
			canvas:fill(flat, ground)
			if it.fill == "light" then
				canvas:fill(flat, canvas:color(fill_shade, 0.16))
			elseif shape.hatch then
				trace(canvas, shape.hatch, it.x, it.y, width * 0.6, canvas:color(fill_shade, 0.5))
			end
			budget += #outline
		end
		trace(canvas, shape.lines, it.x, it.y, width, shade)
		if it.laid then
			local lip = if it.kind == "database" then math.min(it.h / 5, 16) else 0
			budget += letters.draw(canvas, it.laid, sx, sy + ((it.h + lip - it.laid.h) / 2) * zoom, zoom, it.w * zoom, shade)
		end
	end
end

local function on_screen(it: Item, w: number, h: number): boolean
	local x, y, iw, ih = box_of(it)
	local sx, sy = (x - ox) * zoom, (y - oy) * zoom
	return sx < w + 40 and sy < h + 40 and sx + iw * zoom > -40 and sy + ih * zoom > -40
end

local function held_away(it: Item): boolean
	local l = live
	if not l or not l.moved then
		return false
	end
	return l.moved[it.id] ~= nil or (it.kind == "arrow" and (l.moved[it.from] or l.moved[it.to]) ~= nil)
end

local STEP = 0.004
--- attn stops a screen whose canvases hold more than 50000 points together. The two sheets hold up to MOST, what
--- moves with the hand up to MOST_INK, and the light around changed items up to 500.
local MOST, MOST_INK = 40000, 8000

local function place()
	for _, s in sheets do
		local r = s.region
		s.at:set((r.x - ox) * zoom - r.w / 2 * (1 - zoom), (r.y - oy) * zoom - r.h / 2 * (1 - zoom))
		s.by:set(zoom)
	end
	paper_at:set(-ox * zoom + (zoom - 1) / 2, -oy * zoom + (zoom - 1) / 2)
	paper_by:set(zoom)
end

--- What the paper holds: every item with room around, so that strokes beside them fit too.
local function region(): Region
	local x1, y1, x2, y2 = 0, 0, SMALLEST, SMALLEST
	for _, id in order do
		local x, y, w, h = box_of(items[id])
		x1, y1, x2, y2 = math.min(x1, x), math.min(y1, y), math.max(x2, x + w), math.max(y2, y + h)
	end
	return { x = math.floor(x1 - ROOM), y = math.floor(y1 - ROOM), w = math.ceil(x2 - x1 + 2 * ROOM), h = math.ceil(y2 - y1 + 2 * ROOM) }
end

local function show_filling()
	sheets[front].seen:set(0)
	sheets[filling].seen:set(1)
	sheets[front].canvas:clear()
	shown = 0
end

local function paint_on()
	local t0 = os.clock()
	local loose = LOOSE[style()]
	local on = sheets[filling]
	local z, x, y = zoom, ox, oy
	local size = attn.size()
	local seen = { x = x - 40 / z, y = y - 40 / z, w = (size.w + 80) / z, h = (size.h + 80) / z }
	zoom, ox, oy = 1, on.region.x, on.region.y
	local i = painted
	while i < #order do
		i += 1
		local id = order[i]
		local it = items[id]
		painted_ids[i], painted_as[id] = id, it
		if only_in_view and not meets(seen, it) then
			continue
		end
		local weight = weigh(it, loose)
		if shown > 0 and shown + budget + weight > MOST then
			show_filling()
		end
		local fits = budget + weight <= MOST
		if not fits and not only_in_view then
			only_in_view, stale = true, true
			i = #order
			attn.everyFrame(true)
		elseif not fits then
			full += #order - i + 1
			for k = i, #order do
				painted_ids[k] = order[k]
			end
			i = #order
		elseif held_away(it) then
			lacks = true
		elseif editing and editing.id == id then
			lacks = true
			if it.kind ~= "text" then
				draw(on.canvas, setmetatable({ laid = false }, { __index = it }) :: any, loose)
			end
		else
			draw(on.canvas, it, loose)
		end
		if os.clock() - t0 > STEP then
			break
		end
	end
	painted = i
	zoom, ox, oy = z, x, y
	if painted < #order then
		attn.everyFrame(true)
	elseif filling ~= front then
		show_filling()
		front = filling
	end
end

local function paint()
	if filling == front then
		shown = budget
	end
	filling = if front == 1 then 2 else 1
	local on = sheets[filling]
	on.canvas:clear()
	on.region = region()
	budget, painted, lacks, full = 0, 0, false, 0
	painted_ids, painted_as = {}, {}
	place()
	paint_on()
end

--- Draws the id of `it` above it when `room` allows, and says how much that took.
local function tag(canvas: any, it: Item, room: number): number
	local x, y = box_of(it)
	local laid = letters.lay(it.id, 12)
	local weight = 1 + letters.weight(laid)
	if weight > room then
		return 0
	end
	local sx, sy = (x - ox) * zoom, (y - oy) * zoom - 18
	canvas:rect(sx - 3, sy, laid.w + 8, 16, "elevated", 4)
	letters.draw(canvas, laid, sx + 1, sy, 1, nil, "text-2")
	return weight
end

local function handles(it: Item): { { x: number, y: number, at: string } }
	if it.kind == "arrow" then
		local x1, y1, x2, y2 = ends(it)
		return { { x = x1, y = y1, at = "start" }, { x = x2, y = y2, at = "stop" } }
	end
	local x, y, w, h = box_of(it)
	return { { x = x, y = y, at = "nw" }, { x = x + w, y = y, at = "ne" }, { x = x, y = y + h, at = "sw" }, { x = x + w, y = y + h, at = "se" } }
end

local function chosen(): { string }
	local out = {}
	for _, id in order do
		if selected[id] then
			table.insert(out, id)
		end
	end
	return out
end

local function shine()
	halo:clear()
	local now = os.clock()
	local lit = 0
	for id, at in glow do
		local it = items[id]
		if it and lit < 500 then
			lit += 1
			local x, y, w, h = box_of(it)
			local left = math.clamp(1 - (now - at) / 1.8, 0, 1)
			halo:rect((x - 8 - ox) * zoom, (y - 8 - oy) * zoom, (w + 16) * zoom, (h + 16) * zoom, halo:color("accent", 0.28 * left), 12)
		end
	end
end

--- A stroke with no more than `most` points, for as long as the hand still draws it.
local function thinned(it: Item, most: number): Item
	local n = buffer.len(it.points) // 8
	if n <= most then
		return it
	end
	local step = math.ceil(n / (most - 1))
	local kept = (n - 1) // step + 2
	local points = buffer.create(kept * 8)
	for i = 0, kept - 2 do
		buffer.copy(points, i * 8, it.points, i * step * 8, 8)
	end
	buffer.copy(points, (kept - 1) * 8, it.points, (n - 1) * 8, 8)
	return setmetatable({ points = points }, { __index = it }) :: any
end

local function sketch()
	unsketched = false
	ink:clear()
	local held_budget = budget
	local left = MOST_INK
	local loose = LOOSE[style()]
	local l = live
	local moved = if l then l.moved else nil
	--- Stands for one moved stroke after another, because a page can have thousands.
	local ghost: any = setmetatable({ x = 0, y = 0 }, { __index = kinds.STROKE.__index })
	local function where(id: string): Item?
		local it: any = moved and moved[id]
		if it and it.kind == "pen" and l.dx then
			getmetatable(ghost).__index = it
			ghost.x, ghost.y = it.x + l.dx, it.y + l.dy
			return ghost
		end
		return it
	end
	local rest: { x1: number, y1: number, x2: number, y2: number }? = nil
	local function outline(x: number, y: number, w: number, h: number, c: string)
		if left < 8 and not rest then
			rest = { x1 = x, y1 = y, x2 = x + w, y2 = y + h }
		end
		if rest then
			rest.x1, rest.y1 = math.min(rest.x1, x), math.min(rest.y1, y)
			rest.x2, rest.y2 = math.max(rest.x2, x + w), math.max(rest.y2, y + h)
			return
		end
		left -= 4
		local sx, sy = (x - ox) * zoom, (y - oy) * zoom
		ink:path({ sx, sy, sx + w * zoom, sy, sx + w * zoom, sy + h * zoom, sx, sy + h * zoom }, 1, c, true)
	end
	--- Draws `it`, or only the box around it once there is no room for more.
	local function pencil(it: Item, at: ((string) -> Item?)?)
		local weight = if rest then math.huge else weigh(it, loose, at)
		if weight <= left - 3000 then
			left -= weight
			draw(ink, it, loose, at)
			return
		end
		local x, y, w, h = box_of(it)
		outline(x, y, w, h, it.color)
	end
	if l and l.item then
		local it = l.item
		pencil(if it.kind == "pen" then thinned(it, MOST_INK // 2) else it)
	end
	if l and moved then
		local function at(id: string): Item?
			return moved[id]
		end
		for _, id in order do
			local it = items[id]
			if held_away(it) then
				pencil(where(id) or it, at)
			end
		end
	end
	if l and l.rub then
		for id in l.gone do
			if items[id] then
				pencil(setmetatable({ color = "error" }, { __index = items[id] }) :: any)
			end
		end
	end
	if l and l.over and items[l.over] then
		local x, y, w, h = box_of(items[l.over])
		ink:rect((x - 6 - ox) * zoom, (y - 6 - oy) * zoom, (w + 12) * zoom, (h + 12) * zoom, ink:color("accent", 0.14), 10)
	end
	if l and l.pull then
		local x, y = math.min(l.x0, l.x1), math.min(l.y0, l.y1)
		ink:rect((x - ox) * zoom, (y - oy) * zoom, math.abs(l.x1 - l.x0) * zoom, math.abs(l.y1 - l.y0) * zoom, ink:color("accent", 0.12), 2)
	end
	local ids = chosen()
	if #ids > 300 then
		local x1, y1, x2, y2 = math.huge, math.huge, -math.huge, -math.huge
		for _, id in ids do
			local x, y, w, h = box_of(items[id])
			x1, y1, x2, y2 = math.min(x1, x), math.min(y1, y), math.max(x2, x + w), math.max(y2, y + h)
		end
		local dx, dy = if l and l.many then l.dx else 0, if l and l.many then l.dy else 0
		outline(x1 + dx, y1 + dy, x2 - x1, y2 - y1, "accent")
		ids = {}
	end
	for _, id in ids do
		local it = where(id) or items[id]
		local x, y, w, h = box_of(it)
		if it.kind ~= "arrow" then
			outline(x - 5 / zoom, y - 5 / zoom, w + 10 / zoom, h + 10 / zoom, "accent")
		end
		if #ids == 1 and not moved then
			for _, at in handles(it) do
				local r = 4.5
				ink:circle((at.x - ox) * zoom, (at.y - oy) * zoom, r + 1.2, "accent")
				ink:circle((at.x - ox) * zoom, (at.y - oy) * zoom, r, "bg")
			end
		end
		if not names_shown then
			left -= tag(ink, it, left - 3000)
		end
	end
	if names_shown then
		local size, n = attn.size(), 0
		for _, id in order do
			if n < 60 and on_screen(items[id], size.w, size.h) then
				n += 1
				left -= tag(ink, items[id], left)
			end
		end
	end
	if rest then
		local around = rest
		rest, left = nil, 8
		outline(around.x1, around.y1, around.x2 - around.x1, around.y2 - around.y1, "accent")
	end
	budget = held_budget
end

local function repaint()
	stale = false
	paint()
	sketch()
	shine()
end

local function look()
	place()
	stale = stale or only_in_view
	unsketched = true
	if next(glow) then
		shine()
	end
end

local function redraw()
	stale = true
end


local function say(text: string)
	said, said_at = text, os.clock()
	task.delay(6, function()
		if os.clock() - said_at > 5.5 then
			said = ""
		end
	end)
end

local function send(w: Unsent, id: string)
	local on, own = w.on, w.own
	local this = own[id]
	if not this or this.sent then
		return
	end
	this.sent = true
	local value, known = value_of(on, id, this), this.known or { [kinds.sign(store.read.value("items", on, id) or false)] = true }
	this.known = known
	local signed = kinds.sign(value)
	known[signed] = true
	w.written[id] = if value then signed else nil
	local out, again = nil :: any, 1
	while true do
		if deleted.has(on) then
			value, out = false, { outcome = "ok" }
			break
		end
		out = scratch.keep(on) or if value then store.put("items", on, id, value) else store.remove("items", on, id)
		if out.outcome ~= "unknown" then
			break
		end
		say("Not saved yet. Trying again.")
		task.wait(again)
		again = math.min(again * 2, 15)
		if own[id] ~= this then
			break
		elseif not known[kinds.sign(store.read.value("items", on, id) or false)] then
			out = { outcome = "refused", reason = `{id} was changed meanwhile, and is left as it is now` }
			break
		end
	end
	if value and deleted.has(on) then
		store.remove("items", on, id)
	end
	if own[id] == this then
		own[id] = nil
		if own == mine then
			freed[id] = true
		end
		dirty = true
	end
	if out.outcome ~= "ok" and out.outcome ~= "unknown" then
		local kept, stored = watch(on), store.read.value("items", on, id)
		if kept.parsed[id] and stored ~= nil then
			kept.parsed[id], kept.why[id] = kinds.parse(id, stored)
		end
		say(`Not saved: {out.reason or out.outcome}`)
	end
end

local function can_send(): boolean
	return #unsent.all > 0 and unsent.senders < 64
end

--- Sends up to `most` of the items that wait, and the next frames go on: what comes back of a whole page at once would
--- take more memory than attn gives the Board.
local function send_some(most: number)
	local t0 = os.clock()
	while most > 0 and can_send() and os.clock() - t0 < 0.003 do
		local w = unsent.all[1]
		local id = table.remove(w.ids) :: string
		if #w.ids == 0 then
			table.remove(unsent.all, 1)
		end
		unsent.senders += 1
		most -= 1
		task.spawn(function()
			send(w, id)
			unsent.senders -= 1
			if can_send() then
				attn.everyFrame(true)
			end
		end)
	end
	if can_send() then
		attn.everyFrame(true)
	end
end

--- Makes `value` of an item, or `stroke` of a stroke that keeps its points. It shows at once.
local function write(id: string, value: (Item | false)?, stroke: Item?, only: string?)
	if not page then
		return
	end
	local was = mine[id]
	if stroke and was and was.value then
		value = table.clone(was.value :: Item)
		put_stroke(value, stroke, only)
	end
	if stroke and (not was or (not was.value and not was.sent)) then
		mine[id] = { item = stroke, only = if not was or was.only == only then only else nil }
	else
		mine[id] = { value = value, item = stroke or (if value then kinds.parse(id, value) else nil), known = if was then was.known else nil }
	end
	written[id] = nil
	dirty = true
	local last = unsent.all[#unsent.all]
	if not last or last.own ~= mine then
		last = { on = page :: string, own = mine, written = written, ids = {} }
		table.insert(unsent.all, last)
	end
	table.insert(last.ids, id)
end

--- Where a stroke is, as one number.
local function spot(it: Item): number
	return math.floor(it.x * 64 + 0.5) * 2 ^ 26 + math.floor(it.y * 64 + 0.5)
end

--- Moves and colors strokes, or takes that back. A page can have thousands, so it changes the items themselves. Puts
--- in `kept` the strokes that are gone or changed since, which it leaves.
local function change_strokes(s: Strokes, way: number, kept: { string })
	for id, was_at in s.spots do
		local it: any = items[id]
		if it and it.kind == "pen" and spot(it) == was_at then
			it.x, it.y = it.x + way * s.dx, it.y + way * s.dy
			s.spots[id] = spot(it)
			write(id, nil, it, "place")
		else
			table.insert(kept, id)
		end
	end
	for id, had in s.had do
		local it: any = items[id]
		local from, to = if way > 0 then had else s.color, if way > 0 then s.color else had
		if it and it.kind == "pen" and it.color == from then
			it.color = if to ~= "text" then to else nil
			write(id, nil, it, "color")
		else
			table.insert(kept, id)
		end
	end
	stale = true
end

local function size_of(step: Step): number
	local size = 0
	for _ in step.strokes.spots do
		size += 20
	end
	for _ in step.strokes.had do
		size += 20
	end
	for _, change in step.changes do
		local before: any, after: any = change.before, change.after
		local points = if before then before.points else nil
		size += 20 + (if type(points) == "table" then #points else 0)
		if after and type(after.points) == "table" and after.points ~= points then
			size += #after.points
		end
	end
	return size
end

--- Drops the oldest changes past what attn has memory for, those of other pages first.
local function forget_old_changes()
	local MOST_UNDO = 100000
	local kept = 0
	for i = #done, 1, -1 do
		kept += size_of(done[i])
		if i < #done and (kept > MOST_UNDO or #done - i >= 100) then
			for _ = 1, i do
				table.remove(done, 1)
			end
			break
		end
	end
	for on, w in watched do
		if on ~= page then
			for _, change in w.done do
				kept += size_of(change)
			end
			for _, change in w.undone do
				kept += size_of(change)
			end
			if kept > MOST_UNDO then
				table.clear(w.done)
				table.clear(w.undone)
			end
		end
	end
end

local function commit(changes: Changes, moved: Strokes?)
	local strokes: Strokes = moved or { dx = 0, dy = 0, spots = {}, had = {} }
	unplaced, fitting = false, 0
	if next(changes) == nil and next(strokes.spots) == nil and next(strokes.had) == nil then
		return
	end
	table.insert(done, { changes = changes, strokes = strokes })
	forget_old_changes()
	table.clear(undone)
	change_strokes(strokes, 1, {})
	for id, change in changes do
		write(id, change.after)
	end
	sync()
	send_some(8)
end

local function step(from: { Step }, to: { Step }, back: boolean)
	local taken = table.remove(from)
	if not taken then
		return
	end
	local kept = {}
	change_strokes(taken.strokes, if back then -1 else 1, kept)
	for id, change in taken.changes do
		local expected = if back then change.after else change.before
		if kinds.sign(saved(id)) == kinds.sign(expected) then
			write(id, if back then change.before else change.after)
		else
			table.insert(kept, id)
		end
	end
	if #kept > 3 then
		say(`Left as they are, changed since: {#kept} items`)
	elseif #kept > 0 then
		say(`Left as it is, changed since: {table.concat(kept, ", ")}`)
	end
	table.insert(to, taken)
	selected = {}
	sync()
	send_some(8)
	redraw()
end

local drawn = 0

local function fresh(kind: string): string
	if kind == "pen" or by_hand then
		drawn += 1
		return string.format("%s-%x-%06x-%d", kind, os.time(), math.random(0, 0xffffff), drawn)
	end
	local top = 0
	local function count(id: string)
		top = math.max(top, tonumber(string.match(id, `^{kind}%-(%d+)$`)) or 0)
	end
	for id in items do
		count(id)
	end
	for _, id in if page then watch(page).list:keys("all") else {} do
		count(id)
	end
	return `{kind}-{top + 1}`
end

local function top_z(): number
	local top = 0
	for _, it in items do
		if it.z < 1e6 then
			top = math.max(top, it.z)
		end
	end
	return top + 1
end

local function round(n: number): number
	return math.floor(n + 0.5)
end

local function with(it: Item, set: { [string]: any }, before: (Item | false)?): Item
	local out = table.clone((if before == nil then saved(it.id) else before) or {})
	for k, v in set do
		out[k] = if v == "none!" then nil else v
	end
	return out
end

local function shifted(it: Item, dx: number, dy: number): { [string]: any }?
	if it.kind == "arrow" then
		local set: { [string]: any } = {}
		if it.x and not it.from then
			set.x, set.y = round(it.x + dx), round(it.y + dy)
		end
		if it.x2 and not it.to then
			set.x2, set.y2 = round(it.x2 + dx), round(it.y2 + dy)
		end
		return if next(set) then set else nil
	end
	return { x = round(it.x + dx), y = round(it.y + dy) }
end

--- Changes what is selected: strokes as `strokes` says, once `add` put each in it, and the rest by the fields that `make`
--- gives.
local function change_selected(make: (Item) -> { [string]: any }?, strokes: Strokes?, add: ((Item) -> ())?)
	local changes: Changes = {}
	for _, id in chosen() do
		local it = items[id]
		if it.kind == "pen" then
			if add then
				add(it)
			end
		else
			local set = make(it)
			local before = if set then saved(id) else false
			if set and before then
				changes[id] = { before = before, after = with(it, set, before) }
			end
		end
	end
	commit(changes, strokes)
end

local function move_selected(dx: number, dy: number)
	local by: Strokes = { dx = round(dx), dy = round(dy), spots = {}, had = {} }
	change_selected(function(it)
		return shifted(it, dx, dy)
	end, by, function(it)
		by.spots[it.id] = spot(it)
	end)
end

local function erase()
	local changes: Changes = {}
	for _, id in chosen() do
		changes[id] = { before = saved(id), after = false }
	end
	for id, it in items do
		if it.kind == "arrow" and not changes[id] and saved(id) then
			local a, b = it.from and changes[it.from], it.to and changes[it.to]
			if a and b then
				changes[id] = { before = saved(id), after = false }
			elseif a or b then
				local x1, y1, x2, y2 = ends(it)
				local set: { [string]: any } = {}
				if a then
					set = { from = "none!", x = round(x1), y = round(y1) }
				else
					set = { to = "none!", x2 = round(x2), y2 = round(y2) }
				end
				local before = saved(id)
				changes[id] = { before = before, after = with(it, set, before) }
			end
		end
	end
	selected = {}
	commit(changes)
end

local function resized(it: Item, at: string, x: number, y: number): { [string]: any }
	local x1, y1, x2, y2 = it.x, it.y, it.x + it.w, it.y + it.h
	if at == "nw" or at == "sw" then x1 = math.min(x, x2 - 12) else x2 = math.max(x, x1 + 12) end
	if at == "nw" or at == "ne" then y1 = math.min(y, y2 - 12) else y2 = math.max(y, y1 + 12) end
	if it.kind == "text" then
		local size = math.clamp(round(it.size * (x2 - x1) / it.w), 8, 160)
		return { size = size, x = round(x1), y = round(y1) }
	end
	if it.kind == "pen" then
		local kx, ky = (x2 - x1) / it.w, (y2 - y1) / it.h
		local points = strokes.points_of(it.points)
		for i, p in points do
			points[i] = round(p * (if i % 2 == 1 then kx else ky) * 10) / 10
		end
		return { x = round(x1), y = round(y1), points = points }
	end
	return { x = round(x1), y = round(y1), w = round(x2 - x1), h = round(y2 - y1) }
end

local started = tostring(attn.now())

local NEW_TEXT = "new text"

local function open_text(id: string)
	texts += 1
	local key = `words-{started}-{texts}`
	local text = if items[id] then items[id].text else ""
	local e = { id = id, key = key, was = text, filled = text == "", item = items[id], kept = saved(id) }
	editing = e
	redraw()
	attn.focus(key)
	if text ~= "" then
		task.delay(0, function()
			attn.setText(key, text)
			e.filled = true
		end)
	end
end

local function beginning(text: string): string
	local past = utf8.offset(text, 81)
	return if past then string.sub(text, 1, past - 1) .. "…" else text
end

--- Saves what was written and closes the field. `stays` leaves the keyboard where it is.
local function close_text(text: string?, stays: boolean?)
	local e = editing
	editing = nil
	local it = if e then items[e.id] else nil
	if e and it and e.id == NEW_TEXT then
		local unwritten = saved(NEW_TEXT)
		mine[NEW_TEXT] = nil
		freed[NEW_TEXT] = true
		dirty = true
		sync()
		if text and text ~= "" then
			commit({ [fresh("text")] = { before = false, after = with(it, { text = text }, unwritten) } })
		end
	elseif e and it and text and e.filled then
		local emptied = text == "" and it.kind == "text"
		if emptied and (it.text == "" or e.was ~= "") then
			commit({ [e.id] = { before = saved(e.id), after = false } })
		elseif text ~= e.was and text ~= it.text then
			if it.text ~= e.was then
				say(`Your words replaced "{beginning(it.text)}", written meanwhile. Undo brings that back.`)
			end
			commit({ [e.id] = { before = saved(e.id), after = with(it, { text = if text == "" then "none!" else text }) } })
		end
	elseif e and e.item and e.kept and text and text ~= "" and text ~= e.was and e.filled then
		say("Your words brought back what was erased meanwhile. Undo erases it again.")
		commit({ [e.id] = { before = false, after = with(e.item, { text = text }, e.kept) } })
	end
	redraw()
	if not stays then
		attn.focus("board.keys")
	end
end

local function close_open_text(stays: boolean?)
	if editing then
		close_text(attn.text(editing.key), stays)
	end
end


local boards = store.list("boards", {
	order = function(b)
		return { "all", string.lower(tostring(b.name or "")) }
	end,
})

--- The pages of the open board in their order. The first has the board's own id, and holds what the board held before
--- it had pages.
local function pages(): { string }
	local more: any = board and store.read.value("pages", board)
	local ids, place = {}, {}
	if type(more) == "table" then
		for id, record in more do
			if type(id) == "string" and type(record) == "table" and id ~= board then
				table.insert(ids, id)
				place[id] = kinds.number(record.place) or 1e6
			end
		end
	end
	table.sort(ids, function(a, b)
		return if place[a] ~= place[b] then place[a] < place[b] else a < b
	end)
	if board then
		table.insert(ids, 1, board)
	end
	return ids
end

local function open_page(id: string)
	close_open_text()
	local left = page and watched[page]
	if left and page ~= id then
		left.parsed, left.why, left.touched = {}, {}, {}
	end
	local on = board :: string
	page = id
	sync()
	if scratch.record and on == scratch.id then
		return
	end
	task.spawn(function()
		store.put("last", "pages", on, id)
	end)
end

local function turn_page(by: number)
	local all = pages()
	local to = all[(table.find(all, page :: any) or 1) + by]
	if to then
		open_page(to)
	end
end

local function add_page()
	if not board or deleted.has(board) then
		return
	end
	local on, all = board :: string, pages()
	local unkept = scratch.keep(on)
	if unkept then
		say(`No page added: {unkept.reason or unkept.outcome}`)
		return
	end
	local last: any = store.read.value("pages", on, all[#all])
	local place = (if type(last) == "table" then kinds.number(last.place) or 0 else 0) + 1
	local id = string.format("%s/%x%06x", on, os.time(), math.random(0, 0xffffff))
	local out = store.put("pages", on, id, { place = place, made = attn.now() })
	if out.outcome ~= "ok" then
		say(`No page added: {out.reason or out.outcome}`)
	elseif board == on then
		open_page(id)
	end
end

local function remove_page()
	if not board or not page or page == board or #order > 0 then
		return
	end
	local on, id = board :: string, page :: string
	turn_page(-1)
	local out = store.remove("pages", on, id)
	if out.outcome ~= "ok" then
		say(`Page not removed: {out.reason or out.outcome}`)
	end
end

local function open_board(id: string)
	board, deleted.shown = id, nil
	zoom, tool = 1, "select"
	ox, oy = -60, -90
	local last: any = store.read.value("last", "pages", id)
	open_page(if table.find(pages(), last) then last else id)
	if scratch.record and id == scratch.id then
		return
	end
	task.spawn(function()
		local now = attn.now()
		store.put("last", "board", id)
		store.put("last", "opened", id, now)
		if store.read.value("boards", id) and not deleted.has(id) then
			store.put("boards", id, "used", now)
		end
	end)
end

--- Makes a board and opens it. Its id is never used again, so that it does not take up what is left of a board that is
--- gone, or of one that another device makes at the same time. With `later` it is saved with the first thing on it.
local function make_board(name: string, paper: boolean?, later: boolean?)
	local base = string.gsub(string.gsub(string.lower(name), "[^%w]+", "-"), "^%-*(.-)%-*$", "%1")
	base = if base == "" then "board" else base
	local id = string.format("%s-%x%06x", base, os.time(), math.random(0, 0xffffff))
	local now = attn.now()
	local record = { name = name, style = "hand", paper = paper, made = now, used = now }
	if later then
		scratch.id, scratch.record = id, record
		open_board(id)
		return
	end
	local out = store.put("boards", id, record)
	if out.outcome == "ok" then
		open_board(id)
	else
		say(`Not made: {out.reason or out.outcome}`)
	end
end

local function board_name(): string
	local record: any = scratch.board()
	return if type(record) == "table" and type(record.name) == "string" then record.name else board or "Board"
end

local function set_board(field: string, value: any)
	if board and not deleted.has(board) then
		local on = board
		if scratch.record and not scratch.saving and on == scratch.id then
			scratch.record[field] = value
			shapes = {}
			redraw()
			return
		end
		task.spawn(function()
			store.put("boards", on, field, value)
			shapes = {}
			redraw()
		end)
	end
end


--- How large the Board was last time. `tall` is how tall it is without the keyboard of a phone.
local had = { w = 0, h = 0, tall = 0 }

local function seen_in_full(): { w: number, h: number }
	local size = attn.size()
	return { w = size.w, h = if by_hand and size.w == had.w then math.max(size.h, had.tall) else size.h }
end

local function zoom_to(z: number)
	unplaced, fitting = false, 0
	local size = attn.size()
	local cx, cy = ox + size.w / 2 / zoom, oy + size.h / 2 / zoom
	zoom = math.clamp(z, 0.1, 4)
	ox, oy = cx - size.w / 2 / zoom, cy - size.h / 2 / zoom
	look()
end

local function view(): string
	local size = seen_in_full()
	return `x {round(ox)} to {round(ox + size.w / zoom)}, y {round(oy + 60 / zoom)} to {round(oy + (size.h - 70) / zoom)}`
end

local function fit()
	local x1, y1, x2, y2 = math.huge, math.huge, -math.huge, -math.huge
	for _, it in items do
		local x, y, w, h = box_of(it)
		x1, y1, x2, y2 = math.min(x1, x), math.min(y1, y), math.max(x2, x + w), math.max(y2, y + h)
	end
	local size = attn.size()
	if has_paper() and size.w > 0 then
		local top = if size.w < 700 then 150 elseif size.w < 1200 then 112 else 66
		local wide, whole = (size.w - 16) / PAPER.w, (seen_in_full().h - top - 70) / PAPER.h
		zoom = math.clamp(if by_hand and whole < wide and whole > wide * 0.7 then whole else wide, 0.1, 1.6)
		ox = PAPER.x + PAPER.w / 2 - size.w / 2 / zoom
		oy = PAPER.y - top / zoom
	elseif x1 == math.huge or size.w == 0 then
		zoom, ox, oy = 1, -60, -90
	else
		local w, h = size.w - 80, size.h - 170
		zoom = math.clamp(math.min(w / math.max(x2 - x1, 1), h / math.max(y2 - y1, 1)), 0.1, 1.2)
		ox = (x1 + x2) / 2 - size.w / 2 / zoom
		oy = (y1 + y2) / 2 - (size.h - 10) / 2 / zoom
	end
	look()
end

local JUMP = 2000

local function on_scroll(e: any)
	local dx, dy = e.x - scroll.x, e.y - scroll.y
	if math.abs(dx) < JUMP and math.abs(dy) < JUMP then
		unplaced, fitting = false, 0
		ox += dx / zoom
		oy += dy / zoom
	end
	scroll.x, scroll.y = e.x, e.y
	if math.min(e.x, e.y) < JUMP or math.max(e.x, e.y) > WORLD - 2 * JUMP then
		attn.scrollIntoView("middle")
	end
	look()
end


local function base_of(kind: string): Item
	local raw: Item = { type = kind, color = color, z = top_z() }
	if SHAPE[kind] then
		raw.fill = fill
	end
	return raw
end

--- Takes hold of a corner of what is selected, when (x, y) is within `reach` of one.
local function grip(x: number, y: number, reach: number): boolean
	local ids = chosen()
	if #ids ~= 1 then
		return false
	end
	for _, at in handles(items[ids[1]]) do
		if math.abs(at.x - x) * zoom < reach and math.abs(at.y - y) * zoom < reach then
			live = { grip = at.at, id = ids[1], moved = { [ids[1]] = items[ids[1]] } }
			redraw()
			return true
		end
	end
	return false
end

local function down(x: number, y: number, e: any)
	if not here() then
		return
	end
	if attn.keyHeld("Space") then
		unplaced, fitting = false, 0
		live = { pan = true, ox = ox, oy = oy }
		return
	end
	if tool == "select" then
		if grip(x, y, 9) then
			return
		end
		local id = hit(x, y)
		local now = os.clock()
		if id and last_down.id == id and now - last_down.at < 0.4 then
			last_down.at = 0
			selected = { [id] = true }
			if items[id].kind ~= "pen" then
				open_text(id)
			end
			return
		end
		last_down = { at = now, id = id or "" }
		if id then
			if e.shift then
				selected[id] = if selected[id] then nil else true
			elseif not selected[id] then
				selected = { [id] = true }
			end
			live = { drag = true, x0 = x, y0 = y }
		else
			if not e.shift then
				selected = {}
			end
			live = { pull = true, x0 = x, y0 = y, x1 = x, y1 = y, kept = table.clone(selected) }
		end
		return
	end
	if tool == "eraser" then
		local id = hit(x, y)
		live = { rub = true, gone = if id then { [id] = true } else {} }
		return
	end
	if tool == "text" then
		live = { write = true, x0 = x, y0 = y }
		return
	end
	local id = fresh(tool)
	local raw = base_of(tool)
	live = { make = tool, id = id, raw = raw, x0 = x, y0 = y, points = { x, y } }
	if tool == "arrow" then
		(live :: any).from = hit(x, y, true)
		;(live :: any).over = (live :: any).from
	end
end

local function move(l: any, x: number, y: number, e: any)
	if l.pan then
		ox, oy = l.ox - e.dx / zoom, l.oy - e.dy / zoom
		look()
	elseif l.rub then
		local id = hit(x, y)
		if id then
			l.gone[id] = true
		end
	elseif l.grip then
		local it = items[l.id]
		if not it then
			live = nil
			return
		end
		if it.kind == "arrow" then
			local x1, y1, x2, y2 = ends(it)
			l.over = hit(x, y, true)
			local raw = if l.grip == "start"
				then with(it, { from = l.over or "none!", x = round(x), y = round(y) })
				else with(it, { to = l.over or "none!", x2 = round(x), y2 = round(y) })
			if l.grip == "start" and not it.to then
				raw.x2, raw.y2 = round(x2), round(y2)
			elseif l.grip == "stop" and not it.from then
				raw.x, raw.y = round(x1), round(y1)
			end
			l.after = raw
		else
			l.after = with(it, resized(it, l.grip, x, y))
		end
		l.moved = { [l.id] = kinds.parse(l.id, l.after) or it }
	elseif l.drag then
		local dx, dy = x - l.x0, y - l.y0
		if l.moved or math.abs(dx) + math.abs(dy) > 4 / zoom then
			local first = l.moved == nil
			l.moved = l.moved or {}
			l.dx, l.dy = dx, dy
			local ids = chosen()
			l.many = #ids > 300
			for _, id in if l.many then {} else ids do
				local it = items[id]
				local set = if it.kind == "pen" then nil else shifted(it, dx, dy)
				l.moved[id] = if set then setmetatable(set, { __index = it }) :: any elseif it.kind == "pen" then it else nil
			end
			if first then
				redraw()
			end
		end
	elseif l.pull then
		l.x1, l.y1 = x, y
		selected = table.clone(l.kept)
		local x1, y1, x2, y2 = math.min(l.x0, x), math.min(l.y0, y), math.max(l.x0, x), math.max(l.y0, y)
		for id, it in items do
			local bx, by, w, h = box_of(it)
			if bx >= x1 and by >= y1 and bx + w <= x2 and by + h <= y2 then
				selected[id] = true
			end
		end
	elseif l.make then
		local raw = l.raw
		if l.make == "pen" then
			local p = l.points
			if math.abs(x - p[#p - 1]) + math.abs(y - p[#p]) >= 0.4 / zoom then
				table.insert(p, x)
				table.insert(p, y)
			end
			l.item = kinds.parse(l.id, { type = "pen", x = 0, y = 0, points = if #p >= 4 then p else { x, y, x + 0.1, y }, color = raw.color })
		elseif l.make == "arrow" then
			l.over = hit(x, y, true)
			local to = if l.over ~= l.from then l.over else nil
			l.over = to
			raw.from, raw.to = l.from, to
			raw.x, raw.y = if l.from then nil else round(l.x0), if l.from then nil else round(l.y0)
			raw.x2, raw.y2 = if to then nil else round(x), if to then nil else round(y)
			l.item = kinds.parse(l.id, raw)
			l.long = math.abs(x - l.x0) + math.abs(y - l.y0)
		else
			raw.x, raw.y = round(math.min(x, l.x0)), round(math.min(y, l.y0))
			raw.w, raw.h = round(math.abs(x - l.x0)), round(math.abs(y - l.y0))
			if e.shift then
				raw.w = math.max(raw.w, raw.h)
				raw.h = raw.w
			end
			l.item = kinds.parse(l.id, raw)
		end
	end
end

local function up(l: any, x: number, y: number)
	live = nil
	unsketched = true
	if l.make then
		l.id = fresh(l.make)
	end
	if l.rub then
		local was = selected
		selected = l.gone
		erase()
		selected = {}
		for id in was do
			selected[id] = if items[id] then true else nil
		end
	elseif l.grip then
		if l.after and saved(l.id) then
			commit({ [l.id] = { before = saved(l.id), after = l.after } })
		end
	elseif l.drag then
		if l.moved then
			last_down.at = 0
			local dx, dy = x - l.x0, y - l.y0
			move_selected(dx, dy)
		end
	elseif l.write then
		local id = hit(x, y, true)
		if id then
			selected = { [id] = true }
			open_text(id)
		else
			local raw = base_of("text")
			raw.x, raw.y, raw.text = round(l.x0), round(l.y0 - kinds.WRITING * 0.6), ""
			mine[NEW_TEXT] = { value = raw, item = kinds.parse(NEW_TEXT, raw) }
			dirty = true
			sync()
			open_text(NEW_TEXT)
		end
		tool = "select"
	elseif l.make == "pen" then
		local p = strokes.simplified(l.points, 0.22 / math.max(zoom, 0.5))
		local x0, y0 = math.huge, math.huge
		for i = 1, #p, 2 do
			x0, y0 = math.min(x0, p[i]), math.min(y0, p[i + 1])
		end
		if #p == 2 or (#p == 4 and p[1] == p[3] and p[2] == p[4]) then
			p = { p[1], p[2], p[1] + 0.5, p[2] }
		end
		local raw = l.raw
		raw.x, raw.y, raw.points = round(x0), round(y0), table.create(#p)
		for i = 1, #p, 2 do
			raw.points[i] = round((p[i] - raw.x) * 10) / 10 + 0
			raw.points[i + 1] = round((p[i + 1] - raw.y) * 10) / 10 + 0
		end
		commit({ [l.id] = { before = false, after = raw } })
	elseif l.make then
		local raw = l.raw
		if l.make == "arrow" then
			if not l.item or (l.long or 0) < 10 then
				redraw()
				return
			end
		elseif not raw.w or raw.w < 10 or raw.h < 10 then
			raw.x, raw.y, raw.w, raw.h = round(l.x0 - 80), round(l.y0 - 40), 160, 80
		end
		commit({ [l.id] = { before = false, after = raw } })
		selected = { [l.id] = true }
		tool = "select"
		if l.make ~= "arrow" then
			open_text(l.id)
		end
	end
	if lacks then
		redraw()
	end
end

local function on_drag(e: any)
	local x, y = (e.x - scroll.x) / zoom + ox, (e.y - scroll.y) / zoom + oy
	if e.phase == "down" then
		menu = nil
		close_open_text()
		attn.focus("board.keys")
		down(x, y, e)
	elseif live then
		if e.cancelled then
			live = nil
			redraw()
			return
		end
		if live.pan and e.phase == "up" then
			live = nil
			redraw()
			return
		end
		move(live, x, y, e)
		if e.phase == "up" and live then
			up(live, x, y)
			return
		end
	end
	unsketched = true
end

--- Whether a pen has drawn since the person picked the tool, so that fingers draw no more.
local pen_seen = false

local on_touch = touches({
	view = function()
		return { zoom = zoom, x = ox, y = oy }
	end,
	look = function(v)
		unplaced, fitting = false, 0
		zoom, ox, oy = v.zoom, v.x, v.y
		look()
	end,
	takes = function(e)
		menu = nil
		if editing then
			close_text(attn.text(editing.key))
		else
			attn.focus("board.keys")
		end
		if attn.keyHeld("Space") then
			return false
		end
		local x, y = e.x / zoom + ox, e.y / zoom + oy
		if tool ~= "select" then
			pen_seen = pen_seen or e.pen
			if e.pen or not pen_seen then
				down(x, y, e)
			end
			return true
		end
		if not here() then
			return false
		elseif grip(x, y, 22) then
			(live :: any).still = e
			return true
		end
		for id in selected do
			local bx, by, w, h = box_of(items[id])
			local room = 10 / zoom
			if x >= bx - room and y >= by - room and x <= bx + w + room and y <= by + h + room then
				live = { drag = true, x0 = x, y0 = y, still = e }
				return true
			end
		end
		return false
	end,
	move = function(e)
		local l: any = live
		if not l or (l.still and math.abs(e.x - l.still.x) + math.abs(e.y - l.still.y) <= 8) then
			return
		end
		l.still = nil
		move(l, e.x / zoom + ox, e.y / zoom + oy, e)
		unsketched = true
	end,
	up = function(e)
		local l: any = live
		if not l then
			return
		end
		local x, y = e.x / zoom + ox, e.y / zoom + oy
		if l.still then
			redraw()
			down(x, y, e)
			live = nil
		else
			up(l, x, y)
		end
	end,
	cancel = function()
		live = nil
		redraw()
	end,
	tap = function(e)
		down(e.x / zoom + ox, e.y / zoom + oy, e)
		live = nil
		unsketched = true
	end,
})

local function set_color(c: string)
	color = c
	local to: Strokes = { dx = 0, dy = 0, spots = {}, color = c, had = {} }
	change_selected(function(it)
		return { color = c }
	end, to, function(it)
		to.had[it.id] = it.color
	end)
end

local function next_fill()
	fill = kinds.FILLS[(table.find(kinds.FILLS, fill) or 1) % #kinds.FILLS + 1]
	change_selected(function(it)
		return if SHAPE[it.kind] then { fill = fill } else nil
	end)
end

local function join(): boolean
	local ids = chosen()
	if #ids ~= 2 or items[ids[1]].kind == "arrow" or items[ids[2]].kind == "arrow" then
		return false
	end
	local a, b = items[ids[1]], items[ids[2]]
	if a.y > b.y + b.h or (math.abs(a.y - b.y) < a.h and a.x > b.x) then
		a, b = b, a
	end
	local raw = base_of("arrow")
	raw.from, raw.to = a.id, b.id
	local id = fresh("arrow")
	commit({ [id] = { before = false, after = raw } })
	selected = { [id] = true }
	return true
end

local NUDGE: { [string]: { number } } = {
	h = { -1, 0 }, j = { 0, 1 }, k = { 0, -1 }, l = { 1, 0 }, Left = { -1, 0 }, Down = { 0, 1 }, Up = { 0, -1 }, Right = { 1, 0 },
}

local function on_key(e: any)
	close_open_text()
	local name = e.name
	local nudge = NUDGE[name]
	if nudge then
		local by = if e.shift then 40 else 10
		if next(selected) then
			move_selected(nudge[1] * by, nudge[2] * by)
		else
			unplaced, fitting = false, 0
			ox += nudge[1] * by * 4 / zoom
			oy += nudge[2] * by * 4 / zoom
		end
	elseif name == "Escape" then
		live = nil
		if menu then menu = nil elseif tool ~= "select" then tool = "select" else selected = {} end
	elseif name == "u" or name == "z" then
		if e.shift then step(undone, done, false) else step(done, undone, true) end
	elseif name == "x" or name == "Backspace" or name == "Delete" then
		erase()
	elseif name == "f" then
		next_fill()
	elseif name == "g" then
		names_shown = not names_shown
	elseif name == "+" or name == "=" then
		zoom_to(zoom * 1.25)
	elseif name == "-" then
		zoom_to(zoom / 1.25)
	elseif name == "0" then
		fit()
	elseif name == "[" then
		turn_page(-1)
	elseif name == "]" then
		turn_page(1)
	elseif name == "s" then
		attn.focus("say")
	elseif name == "Enter" or name == "i" then
		local ids = chosen()
		if #ids == 1 and items[ids[1]].kind ~= "pen" then
			open_text(ids[1])
		end
	elseif name == "a" and join() then
		tool = "select"
	elseif tonumber(name) and kinds.COLORS[tonumber(name) :: number] then
		set_color(kinds.COLORS[tonumber(name) :: number])
	else
		for _, t in TOOLS do
			if t.key == name then
				tool = t.tool
			end
		end
	end
	redraw()
end


local agents = from_attn.list("sessions", {
	order = function(s)
		if s.hidden or s.command_terminal or s.agent == "shell" then
			return nil
		end
		return { "all", string.lower(s.label or s.id), s.id }
	end,
})

local function agent(): any
	local record: any = scratch.board()
	local id = type(record) == "table" and record.agent
	return if type(id) == "string" then from_attn.read.value("sessions", id) else nil
end

local function message(text: string): string
	local ids, all = chosen(), pages()
	local whole = if #all > 1 then "page" else "board"
	local at = if #all > 1 then `, page {table.find(all, page :: any)} of {#all}` else ""
	local about = if #ids > 0 then `Selected: {table.concat(ids, ", ")}` else `About the whole {whole}`
	local paper = if has_paper() then " of white paper" else ""
	return `{text}\n\nFrom the board "{board_name()}"{at} (board {board}, page {page}). {about}. In view: {view()}{paper}.\nTo read or change it, first run: attn module guide board`
end

local function send()
	local to = agent()
	local text = attn.text("say")
	if not to then
		menu = "agents"
		return
	end
	if text == "" or sending or not board then
		return
	end
	close_open_text(true)
	if by_hand then
		attn.focus("board.keys")
	end
	local on = board :: string
	sending = true
	local first: any = nil
	task.spawn(function()
		first = scratch.keep(on)
	end)
	local out = attn.run("agent.message", { id = to.id, text = message(text), picture = true })
	sending = false
	if out.outcome == "ok" then
		attn.setText("say", "")
		say(`Sent to {to.label or to.id}`)
		if scratch.record and scratch.id == on then
			task.spawn(function()
				local again = 1
				local unkept = first
				while scratch.record and scratch.id == on do
					if not unkept or unkept.outcome == "unknown" then
						unkept = scratch.keep(on)
					end
					if not unkept then
						break
					elseif unkept.outcome ~= "unknown" then
						say(`Board not saved: {unkept.reason or unkept.outcome}`)
						break
					end
					task.wait(again)
					again = math.min(again * 2, 15)
				end
			end)
		end
	else
		say(if out.outcome == "unknown" and out.reason then out.reason else `Not sent: {out.reason or out.outcome}`)
	end
end


local draw_icons = require("./icons")(TOOLS)

local KEYS = {
	{ "v", "select" }, { "r", "box" }, { "o", "ellipse" }, { "a", "arrow, or join two selected boxes" }, { "p", "pen" }, { "e", "eraser" }, { "t", "text" },
	{ { "h", "j", "k", "l", "Left", "Down", "Up", "Right" }, "move what is selected, or the view" },
	{ "[", "page before" }, { "]", "page after" }, { { "Enter", "i" }, "write in it" }, { { "x", "Backspace", "Delete" }, "erase" }, { { "u", "z" }, "undo, and with Shift redo" },
	{ "f", "fill" }, { { "1", "2", "3", "4", "5", "6" }, "color" }, { "g", "show ids" },
	{ { "+", "=", "-" }, "zoom" }, { "0", "show all" }, { "s", "write to the agent" }, { "Space", "hold to move the view" },
}

local ESCAPES = table.clone(KEYS)
table.insert(ESCAPES, { "Escape", "back to selecting, then to nothing selected" })

local function island(props: { [string]: any }, children: { any })
	props.fill, props.border, props.radius, props.shadow = "panel", "border-subtle", 10, "md"
	props.align = props.align or "center"
	local key, grow, widest = props.key, props.grow, props.maxW
	props.key, props.grow, props.maxW = nil, nil, nil
	props.w = if grow then "full" else nil
	return ui.drag({ key = key, grow = grow, maxW = widest, cursor = "default", onDrag = function() end }, { ui.row(props, children) })
end

local function toolbar()
	draw_icons(tool)
	local parts = {}
	local side = if by_hand then 40 else 32
	for _, t in TOOLS do
		local on = tool == t.tool
		table.insert(parts, ui.box({
			key = "tool-" .. t.tool, w = side, h = side, radius = 7, center = true, cursor = "pointer", role = "button",
			label = t.says, help = `{t.says} ({string.upper(t.key)})`, fill = if on then "selected" else nil, hover = "selected",
			onPress = function()
				close_open_text()
				tool = if by_hand and tool == t.tool then "select" else t.tool
				pen_seen = false
				attn.focus("board.keys")
			end,
		}, { ui.box({ w = 20, h = 20 }, { ui.canvas({ key = "icon-" .. t.tool, w = 20, h = 20 }) }) }))
	end
	local tools = parts
	local narrow = by_hand and attn.size().w < 700
	if narrow then
		parts = {}
	else
		table.insert(parts, ui.box({ w = 1, h = 20, fill = "border-subtle", mx = 5 }))
	end
	for _, c in kinds.COLORS do
		table.insert(parts, ui.box({
			key = "color-" .. c, w = if by_hand then 34 else 24, h = side, center = true, cursor = "pointer", role = "button", label = "Color " .. c,
			onPress = function()
				set_color(c)
				redraw()
			end,
		}, { ui.box({ w = 16, h = 16, radius = 8, fill = c, border = if color == c then "focus" else "border-subtle", borderWidth = if color == c then 2 else 1 }) }))
	end
	table.insert(parts, ui.box({ w = 1, h = 20, fill = "border-subtle", mx = 5 }))
	if not narrow then
		table.insert(parts, ui.button({ key = "fill", label = `Fill: {fill}`, look = "quiet", onPress = function()
			next_fill()
			redraw()
		end }))
	end
	table.insert(parts, ui.button({ key = "undo", label = "Undo", look = "quiet", disabled = #done == 0, onPress = function()
		close_open_text()
		step(done, undone, true)
	end }))
	table.insert(parts, ui.button({ key = "redo", label = "Redo", look = "quiet", disabled = #undone == 0, onPress = function()
		close_open_text()
		step(undone, done, false)
	end }))
	if next(selected) then
		table.insert(parts, ui.button({ key = "erase", icon = "trash", label = "Erase what is selected", onPress = function()
			close_open_text()
			erase()
		end }))
	end
	if narrow then
		return ui.col({ gap = 6, align = "center" }, {
			island({ key = "toolbar", px = 6, py = 4, gap = 2 }, tools),
			island({ key = "inks", px = 6, py = 4, gap = 2 }, parts),
		})
	end
	return island({ key = "toolbar", px = 6, py = 4, gap = 2, wrap = true }, parts)
end

local function words_field()
	local e = editing
	local here = e and items[e.id]
	local it = here or e and e.item
	if not e or not it then
		return nil
	end
	local changed = if not here then "Erased meanwhile"
		elseif it.text ~= e.was and e.id ~= NEW_TEXT then `Changed meanwhile to "{beginning(it.text)}"`
		else nil
	local x, y, w, h = box_of(it)
	local wide = math.clamp(w * zoom - 12, 160, 420)
	local sx = (x + w / 2 - ox) * zoom - wide / 2
	local sy = (y + h / 2 - oy) * zoom - 16
	if it.kind == "text" then
		sx = (x - ox) * zoom - 8
		wide = math.max(wide, 240)
	end
	return ui.box({ pin = { left = math.max(sx, 4), top = math.max(sy, 4) }, w = wide, key = "words.at" }, { ui.col({ grow = 1, gap = 4 }, {
		ui.field({
			key = e.key, label = "Text", placeholder = "Text, then Return", grow = 1, keys = { "Escape" },
			onSubmit = function(event) close_text(event.text) end,
			onKey = function(event)
				if event.name == "Escape" then
					close_text(attn.text(e.key))
				end
			end,
		}),
		if changed then island({ key = "words.changed", px = 8, py = 4 }, { ui.text(changed, { size = 12 }) }) else nil,
	}) })
end

local function send_bar()
	local to = agent()
	local ids = chosen()
	local name = if to then to.label or to.id else "Pick an agent"
	local narrow = by_hand and attn.size().w < 700
	local cut = if narrow then utf8.offset(name, 15) else nil
	local about = if #ids == 0 then (if #pages() > 1 then "this page" else "the whole board") elseif #ids == 1 then ids[1] else `{#ids} selected`
	return island({ key = "send", pl = 6, pr = 6, py = 5, gap = 6, grow = 1, maxW = 760 }, {
		if to then ui.dot({ state = to.state }) else nil,
		ui.button({ key = "to", label = if cut then string.sub(name, 1, cut - 1) .. "…" else name, look = "quiet", onPress = function() menu = "agents" end }),
		ui.field({ key = "say", label = "Message", grow = 1, placeholder = if narrow then `About {about}` else `Ask about {about}, such as: add a database under it`, onSubmit = send,
			onFocus = function() close_open_text(true) end,
			onKey = function(event)
				if event.name == "Escape" then
					attn.focus("board.keys")
				end
			end }),
		ui.button({ key = "send.go", label = if sending then "Sending" else "Send", look = "primary", disabled = sending, onPress = send }),
	})
end

local function menus()
	if menu == "agents" then
		local rows = {}
		for _, s in agents:items("all") do
			table.insert(rows, { key = s.id, label = s.label or s.id, detail = s.state })
		end
		return ui.menu({ key = "agents.menu", anchor = "to", open = true, title = "Send to", items = rows,
			onDismiss = function() menu = nil end,
			onPick = function(e)
				menu = nil
				set_board("agent", e.key)
				attn.focus("say")
			end })
	elseif menu == "boards" then
		local rows: { any } = {}
		local ids = boards:keys("all")
		for i, b in boards:items("all") do
			table.insert(rows, { key = "open:" .. ids[i], label = b.name or ids[i], detail = if ids[i] == board then "open" else nil })
		end
		table.insert(rows, { separator = true })
		table.insert(rows, { key = "new", label = "New board", icon = "plus" })
		table.insert(rows, { key = "new-paper", label = "New board of paper pages", icon = "plus" })
		if board then
			table.insert(rows, { key = "rename", label = "Rename this board", icon = "pencil" })
			if page ~= board and #order == 0 and not unread and here() then
				table.insert(rows, { key = "remove-page", label = "Remove this empty page", icon = "trash" })
			end
			if store.read.value("boards", board) then
				table.insert(rows, { key = "delete", label = "Delete this board", icon = "trash" })
			end
			table.insert(rows, { separator = true })
			for _, s in { "open space", "white paper" } do
				table.insert(rows, { key = "paper:" .. s, label = `Pages: {s}`, detail = if has_paper() == (s == "white paper") then "now" else nil })
			end
			table.insert(rows, { separator = true })
			for _, s in { "neat", "hand", "loose" } do
				table.insert(rows, { key = "style:" .. s, label = `Lines: {s}`, detail = if style() == s then "now" else nil })
			end
		end
		return ui.menu({ key = "boards.menu", anchor = "boards", open = true, items = rows, onDismiss = function() menu = nil end,
			onPick = function(e)
				menu = nil
				local what, id = string.match(e.key, "^(%a+):(.+)$")
				if what == "open" then
					open_board(id :: string)
					fit()
				elseif what == "paper" then
					set_board("paper", id == "white paper")
				elseif e.key == "remove-page" then
					remove_page()
				elseif what == "style" then
					set_board("style", id)
				else
					naming = e.key
					if naming == "rename" then
						task.delay(0, function()
							attn.setText("name", board_name())
						end)
					end
				end
			end })
	elseif naming == "delete" and board then
		local which, all = board :: string, pages()
		return ui.popover({ key = "deleting", anchor = "boards", open = true, title = `Delete “{board_name()}”?`, returnFocus = true,
			actions = { { key = "keep", label = "Cancel" }, { key = "delete", label = "Delete board", look = "danger" } },
			onAction = function(e)
				naming = nil
				local why = if e.key == "delete" then deleted.delete(which, all) else nil
				if why then
					say(why)
				end
			end,
			onDismiss = function() naming = nil end,
		}, { ui.text(`Deletes {if #all == 1 then "its page and everything on it" else `its {#all} pages and everything on them`}. This cannot be undone.`, { size = 13, color = "text-2", wrap = true }) })
	elseif naming then
		local function finish(text: string, pressed: string?)
			text = string.match(text, "^%s*(.-)%s*$") or ""
			local how = if pressed == "new-paper" then pressed else naming
			naming = nil
			if text == "" then
				return
			end
			if how == "rename" then set_board("name", text) else make_board(text, if how == "new-paper" then true else nil) end
		end
		return ui.popover({ key = "naming", anchor = "boards", open = true, title = if naming == "rename" then "Rename board" else "New board", returnFocus = true,
			actions = {
				{ key = "ok", label = if naming == "rename" then "Rename" else "Make", look = "primary" },
				if by_hand and naming == "new" then { key = "new-paper", label = "Make with paper pages" } else nil,
			},
			onAction = function(e) finish(attn.text("name"), e.key) end,
			onDismiss = function() naming = nil end,
		}, { ui.field({ key = "name", label = "Name", placeholder = "Name", onSubmit = function(e) finish(e.text) end }) })
	end
	return nil
end

--- Which page of which board the view was last placed on, and the style it was drawn in.
local placed: { page: string?, board: string?, style: string } = { style = "" }

local function frame()
	local now = os.clock()
	for id, at in glow do
		if now - at > 1.8 then
			glow[id] = nil
		end
	end
	shine()
	local was_full = full
	send_some(32)
	if painted < #order and not stale then
		paint_on()
	end
	if fitting > 0 then
		fitting -= 1
		if fitting == 0 then
			unplaced = false
		end
	end
	if next(glow) == nil and painted >= #order and not unread and not stale and fitting == 0 and not can_send() then
		attn.everyFrame(false)
	end
	return unread or stale or full ~= was_full
end

local function empty()
	return ui.box({ pin = { left = 0, right = 0, top = 0, bottom = 0 }, center = true }, {
		ui.col({ gap = 12, align = "center" }, {
			ui.text(if deleted.shown then `“{deleted.shown}” was deleted` else "A board to draw on, with your agents", { size = 16, weight = "semibold" }),
			ui.text(if deleted.shown then "Make a new board, or open another one." else "Agents see what you draw, and you see what they draw.", { size = 13, color = "text-2" }),
			ui.row({ gap = 8 }, {
				ui.button({ key = "first", label = "New board", look = "primary", onPress = function() make_board("My first board") end }),
				ui.button({ key = "first-paper", label = "New board of paper pages", onPress = function() make_board("My pages", true) end }),
			}),
		}),
	})
end

local function sheet_box(s: Sheet)
	return ui.box({ key = "sheet-" .. s.name, pin = { left = 0, top = 0 }, w = s.region.w, h = s.region.h, offset = s.at, scale = s.by, opacity = s.seen }, {
		ui.canvas({ key = s.name, w = "full", h = "full" }),
	})
end

local function paper_box()
	return ui.box({ key = "paper-sheet", pin = { left = 0, top = 0 }, w = 1, h = 1, offset = paper_at, scale = paper_by }, {
		if papered then ui.box({ pin = { left = PAPER.x, top = PAPER.y }, w = PAPER.w, h = PAPER.h, fill = ui.hex("#ffffff"), shadow = "md" }) else nil,
	})
end

--- Which page shows, with the buttons to turn and add pages.
local function page_bar()
	local all = pages()
	local at = table.find(all, page :: any) or 1
	local label = `Page {at} of {#all}`
	local parts: { any } = {}
	if #all > 1 then
		table.insert(parts, ui.button({ key = "page.before", icon = "back", label = "Page before", look = "quiet", disabled = at == 1, onPress = function() turn_page(-1) end }))
		table.insert(parts, ui.text(label, { size = 12, color = "text-2", tabular = true }))
		table.insert(parts, ui.button({ key = "page.after", icon = "forward", label = "Page after", look = "quiet", disabled = at == #all, onPress = function() turn_page(1) end }))
	end
	table.insert(parts, ui.button({ key = "page.add", icon = "plus", label = "Add a page", look = "quiet", onPress = add_page }))
	return ui.row({ align = "center", gap = 2 }, parts)
end

local function out_of_view(): number
	local size, n = attn.size(), 0
	for id in unseen_ids do
		local it = items[id]
		local x, y, w, h = 0, 0, 0, 0
		if it then
			x, y, w, h = box_of(it)
		end
		local left, top = (x - ox) * zoom, (y - oy) * zoom
		if not it or (left >= 0 and top >= 0 and left + w * zoom <= size.w and top + h * zoom <= size.h - 60) then
			unseen_ids[id] = nil
		else
			n += 1
		end
	end
	return n
end

--- Carries out a command of module.toml: `open` a board, or make a `new` one, whose name may be missing. The phone app
--- writes the answer after the command instead, as `open:<board id>` or `new:<name>`.
local function action(command: string, args: any)
	local on_phone, answer = string.match(command, "^(%a+):(.*)$")
	if on_phone then
		command, args = on_phone, { board = answer, name = if answer == "" then nil else answer }
	end
	menu, naming = nil, nil
	if command == "open" and store.read.value("boards", args.board) then
		open_board(args.board)
		fit()
	elseif command == "new" then
		make_board(args.name or "Untitled board", scratch.waits, scratch.waits)
		if scratch.waits then
			scratch.waits, tool = false, "pen"
		end
	end
end

return {
	action = action,
	disappear = function()
		if by_hand then
			close_open_text(true)
		end
		send_some(64)
	end,
	frame = frame,
	render = function()
		if board and deleted.has(board) then
			deleted.shown = deleted.name(board)
			for on in watched do
				if deleted.has(on) then
					watched[on] = nil
				end
			end
			board, page, menu, naming = nil, nil, nil, nil
			mine, written, done, undone = {}, {}, {}, {}
			redraw()
		end
		if not (board or scratch.waits or deleted.shown) then
			local subject = attn.subject()
			local wanted = if type(subject) == "table" and type(subject.board) == "string" then subject.board else store.read.value("last", "board")
			if type(wanted) == "string" and store.read.value("boards", wanted) then
				board = wanted
			else
				board = boards:keys("all", 1)[1]
			end
		end
		if board then
			deleted.know(board)
		end
		if board and (not page or not table.find(pages(), page)) then
			local last: any = store.read.value("last", "pages", board)
			page = if table.find(pages(), last) then last else board
		end
		local size = attn.size()
		local reading = unread
		if changed() then
			sync()
			if next(glow) then
				shine()
			end
		end
		if had.w ~= size.w or had.h ~= size.h then
			if had.w == 0 then
				task.delay(0, function()
					attn.scrollIntoView("middle")
				end)
			end
			local written = if by_hand and editing then items[editing.id] else nil
			if written then
				local _, y, _, h = box_of(written)
				oy = math.max(oy, y + h / 2 - (size.h - 60) / zoom)
			end
			look()
		end
		local paper = has_paper()
		if placed.style ~= style() or papered ~= paper then
			placed.page = if papered ~= paper then nil else placed.page
			placed.style, papered = style(), paper
			redraw()
		end
		if page and size.w > 0 and (placed.page ~= page or had.w == 0 or (unplaced and #order > 0 and #order ~= fitted)) then
			local stays = paper and placed.page ~= nil and placed.board == board and had.w > 0
			placed.page, placed.board = page, board
			unplaced = not paper
			if not stays then
				fit()
			end
			if not paper and #order > 0 and not unread then
				fitted, fitting = #order, 2
				attn.everyFrame(true)
			else
				fitted, fitting = 0, 0
			end
		end
		had = { w = size.w, h = size.h, tall = seen_in_full().h }
		if unread or reading then
			attn.everyFrame(true)
		elseif stale then
			repaint()
		elseif painted < #order then
			paint_on()
		end
		if unsketched then
			sketch()
		end
		local unseen = if board then out_of_view() else 0
		local all = { left = 0, right = 0, top = 0, bottom = 0 }
		local paper_to_draw_on = ui.box({ key = "pan", pin = all, scrollX = true, scrollY = true, onScroll = on_scroll }, {
			ui.drag({ key = "sheet", w = WORLD, h = WORLD, shrink = false, onDrag = on_drag }, {
				ui.box({ w = WORLD, h = WORLD, cursor = if tool == "select" then "default" else "crosshair" }, {
					ui.box({ key = "middle", pin = { left = WORLD / 2, top = WORLD / 2 }, w = 1, h = 1 }),
				}),
			}),
		})
		return ui.keys({ key = "board.keys", keys = if tool ~= "select" or next(selected) or live then ESCAPES else KEYS, onKey = on_key, autofocus = true }, {
			ui.box({ grow = 1, w = "full", h = "full", minH = 0, fill = "bg", clip = true }, {
				paper_box(),
				ui.box({ pin = all }, { ui.canvas({ key = "halo", w = "full", h = "full" }) }),
				sheet_box(sheets[1]),
				sheet_box(sheets[2]),
				ui.box({ pin = all }, { ui.canvas({ key = "ink", w = "full", h = "full" }) }),
				if ui.touch then ui.touch({ onTouch = on_touch }, { paper_to_draw_on }) else paper_to_draw_on,
				if board or scratch.waits then nil else empty(),
				words_field(),
				if board then ui.box({ pin = { left = 0, right = 0, top = 10 }, justify = "center" }, { toolbar() }) else nil,
				ui.box({ pin = { left = 10, right = 10, top = if by_hand and size.w < 700 then 116 elseif size.w > 0 and size.w < 1200 then (if by_hand then 70 else 62) else 14 } }, {
					ui.row({ gap = 6, wrap = true }, {
						island({ key = "place", px = 4, h = 40, gap = 2 }, {
							ui.button({ key = "boards", label = board_name() .. " ▾", look = "quiet", onPress = function() menu = "boards" end }),
							if board then page_bar() else nil,
						}),
						if board and by_hand then island({ key = "another", px = 4, h = 40 }, {
							ui.button({ key = "new", label = "New board", look = "quiet", onPress = function() naming = "new" end }),
						}) else nil,
					}),
				}),
				if board then ui.box({ pin = { left = 12, right = 12, bottom = 12 }, justify = "center" }, { send_bar() }) else nil,
				ui.box({ pin = { left = 14, bottom = 62 }, fill = if said ~= "" then "panel" else nil, radius = 6, px = if said ~= "" then 8 else 0, py = if said ~= "" then 3 else 0 }, {
					ui.text(
						if said ~= "" then said elseif board and not here() then "Loading the page…" elseif full > 0 then `{full} items are not drawn. Zoom in to see them, or go on with a new page.` elseif #bad > 0 then "Cannot draw: " .. table.concat(bad, "; ") elseif names_shown then `{round(zoom * 100)}% · {#order} items` else `{round(zoom * 100)}%`,
						{ size = 12, color = if (#bad > 0 or full > 0) and said == "" then "warning" else "text-3", tabular = true }
					),
				}),
				if unseen > 0 then ui.box({ pin = { right = 14, bottom = 62 } }, {
					ui.button({ key = "unseen", label = if unseen == 1 then "Show 1 change out of view" else `Show {unseen} changes out of view`, onPress = function() unseen_ids = {}; fit() end }),
				}) else nil,
				menus(),
			}),
		})
	end,
}
