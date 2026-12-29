--!strict
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local store = require("@attn/store")
local rough = require("./rough")
local letters = require("./letters")

local from_attn = store.of("attn")

type Item = { [string]: any }
type Changes = { [string]: { before: Item | false, after: Item | false } }

local COLORS = { "text", "accent", "success", "warning", "error", "muted" }
local FILLS = { "none", "light", "hatch" }
local LOOSE: { [string]: number } = { neat = 0, hand = 1.3, loose = 2.8 }
local KINDS: { [string]: string } = {
	box = "box", rectangle = "box", ellipse = "ellipse", circle = "ellipse", database = "database",
	arrow = "arrow", line = "arrow", text = "text", pen = "pen", freedraw = "pen",
}
local SHAPE = { box = true, ellipse = true, database = true }
local TOOLS = {
	{ key = "v", tool = "select", says = "Select, move and resize" },
	{ key = "r", tool = "box", says = "Box" },
	{ key = "o", tool = "ellipse", says = "Ellipse" },
	{ key = "a", tool = "arrow", says = "Arrow" },
	{ key = "p", tool = "pen", says = "Pen" },
	{ key = "t", tool = "text", says = "Text" },
}
local INK, LABEL, WRITING = 1.8, 18, 20
local WORLD = 20000

local paper, ink, halo = attn.canvas("paper"), attn.canvas("ink"), attn.canvas("halo")

local board: string? = nil
local tool = "select"
local color, fill = "text", "none"
local zoom, ox, oy = 1, 0, 0
local scroll = { x = 0, y = 0 }
local selected: { [string]: boolean } = {}
local live: { [string]: any }? = nil
local editing: { id: string, key: string, was: string, filled: boolean }? = nil
local texts = 0
local menu: string? = nil
local naming: string? = nil
local undone: { Changes } = {}
local done: { Changes } = {}
local said, said_at = "", 0
local sending = false
local names_shown = false
local last_down = { at = 0, id = "" }

type Watched = { list: any, parsed: { [string]: Item }, why: { [string]: string }, touched: { [string]: boolean } }
local watched: { [string]: Watched } = {}
local held = 0
local items: { [string]: Item } = {}
local order: { string } = {}
local mine: { [string]: { value: Item | false, item: Item?, n: number } } = {}
local written: { [string]: string } = {}
local writes = 0
local bad: { string } = {}
local unplaced = false
local unseen_ids: { [string]: boolean } = {}
local opened_at = 0
local glow: { [string]: number } = {}
local loaded: string? = nil
local dirty = true

local function sign(value: any): string
	if type(value) ~= "table" then
		return tostring(value)
	end
	if #value > 0 then
		local parts = table.create(#value)
		for i, v in value do
			parts[i] = tostring(v)
		end
		return "[" .. table.concat(parts, ",") .. "]"
	end
	local keys = {}
	for k in value do
		table.insert(keys, tostring(k))
	end
	table.sort(keys)
	for i, k in keys do
		keys[i] = k .. "=" .. sign(value[k])
	end
	return "{" .. table.concat(keys, ";") .. "}"
end

local function number(v: any): number?
	if type(v) == "number" and v == v and math.abs(v) < 1e6 then
		return v
	end
	return nil
end

local function one_of(v: any, choices: { string }, otherwise: string): string
	return if type(v) == "string" and table.find(choices, v) then v else otherwise
end

local function parse(id: string, raw: any): (Item?, string?)
	if type(raw) ~= "table" then
		return nil, "is not an object"
	end
	local kind = KINDS[raw.type]
	if not kind then
		return nil, "has no type that the board knows"
	end
	local it: Item = {
		id = id, kind = kind, raw = raw,
		x = number(raw.x), y = number(raw.y), w = number(raw.w) or number(raw.width), h = number(raw.h) or number(raw.height),
		text = if type(raw.text) == "string" then raw.text else "",
		color = one_of(raw.color, COLORS, "text"),
		fill = one_of(raw.fill, FILLS, "none"),
		z = number(raw.z) or 1e6,
	}
	it.fill_color = one_of(raw.fill_color, COLORS, it.color)
	it.size = math.clamp(number(raw.size) or (if kind == "text" then WRITING else LABEL), 6, 200)
	if kind == "arrow" then
		it.from = if type(raw.from) == "string" then raw.from else nil
		it.to = if type(raw.to) == "string" then raw.to else nil
		it.x2, it.y2 = number(raw.x2), number(raw.y2)
		if not (it.from or (it.x and it.y)) or not (it.to or (it.x2 and it.y2)) then
			return nil, "needs from or x, y, and to or x2, y2"
		end
		it.laid = if it.text ~= "" then letters.lay(it.text, it.size - 2, 180) else nil
		return it
	end
	if not (it.x and it.y) then
		return nil, "needs x and y"
	end
	if kind == "text" then
		it.laid = letters.lay(it.text, it.size, it.w)
		it.w, it.h = math.max(it.laid.w, 10), it.laid.h
	elseif kind == "pen" then
		local points = raw.points
		if type(points) ~= "table" or #points < 2 or #points % 2 == 1 then
			return nil, "needs points, as x and y in turn"
		end
		local w, h = 1, 1
		for i, p in points do
			if not number(p) then
				return nil, "has a point that is not a number"
			end
			if i % 2 == 1 then w = math.max(w, p) else h = math.max(h, p) end
		end
		it.points, it.w, it.h = points, w, h
	else
		it.laid = if it.text ~= "" then letters.lay(it.text, it.size, math.max((it.w or 180) - 20, 40)) else nil
		it.w = math.max(it.w or (if it.laid then it.laid.w + 40 else 160), 8)
		it.h = math.max(it.h or 70, if it.laid then it.laid.h + (if kind == "database" then 40 else 12) else 8)
	end
	return it
end

local function watch(on: string): Watched
	local was = watched[on]
	if was then
		return was
	end
	local w: Watched = { list = nil, parsed = {}, why = {}, touched = {} }
	w.list = store.list("items", on, {
		order = function(raw, _, id)
			local it, why = parse(id, raw)
			w.parsed[id], w.why[id] = it :: any, why :: any
			w.touched[id] = true
			return { "all", if it then it.z else 1e6, id }
		end,
	})
	watched[on] = w
	return w
end

local function drop_arrows_without_an_end()
	local function lost(id: string?, x: number?): boolean
		return id ~= nil and x == nil and (items[id] == nil or items[id].kind == "arrow")
	end
	local dropped = {}
	for _, id in order do
		local it = items[id]
		if it.kind == "arrow" then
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

local function saved(id: string): Item | false
	local own = mine[id]
	if own then
		return own.value
	end
	if not board then
		return false
	end
	local w = watch(board)
	local it = if table.find(w.list:keys("all"), id) then w.parsed[id] else nil
	return if it then it.raw else false
end

local function sync()
	local first = loaded ~= board
	if first then
		opened_at = os.clock()
		unplaced = true
		unseen_ids = {}
		mine, written, glow, selected, done, undone = {}, {}, {}, {}, {}, {}
		editing, live = nil, nil
	end
	loaded, dirty = board, false
	items, order, bad = {}, {}, {}
	if not board then
		return
	end
	local w = watch(board)
	local ids = w.list:keys("all")
	held = #ids
	for _, id in ids do
		local own = mine[id]
		local it = if own then own.item else w.parsed[id]
		if it then
			items[id] = it
			table.insert(order, id)
		elseif not own then
			table.insert(bad, `{id} {w.why[id]}`)
		end
		if w.touched[id] and not own then
			local echo = written[id]
			written[id] = nil
			if os.clock() - opened_at > 2 and not (echo and w.parsed[id] and echo == sign(w.parsed[id].raw)) then
				glow[id] = os.clock()
				unseen_ids[id] = true
				attn.everyFrame(true)
			end
		end
	end
	table.clear(w.touched)
	for id, own in mine do
		if own.item and not items[id] then
			items[id] = own.item
			table.insert(order, id)
		end
	end
	drop_arrows_without_an_end()
	table.sort(order, function(a, b)
		local p, q = items[a].z, items[b].z
		return if p ~= q then p < q else a < b
	end)
	for id in selected do
		if not items[id] then
			selected[id] = nil
		end
	end
end

local function changed(): boolean
	if dirty or loaded ~= board then
		return true
	end
	if not board then
		return false
	end
	local w = watch(board)
	return w.list:len() ~= held or next(w.touched) ~= nil
end

local function inside(it: Item, x: number, y: number, room: number): boolean
	return x >= it.x - room and y >= it.y - room and x <= it.x + it.w + room and y <= it.y + it.h + room
end

local function edge(it: Item, tx: number, ty: number): (number, number)
	local cx, cy = it.x + it.w / 2, it.y + it.h / 2
	local dx, dy = tx - cx, ty - cy
	local long = math.sqrt(dx * dx + dy * dy)
	if long < 1 then
		return cx, cy
	end
	local t
	if it.kind == "ellipse" then
		t = 1 / math.sqrt((dx / (it.w / 2)) ^ 2 + (dy / (it.h / 2)) ^ 2)
	else
		t = math.min(if dx == 0 then math.huge else it.w / 2 / math.abs(dx), if dy == 0 then math.huge else it.h / 2 / math.abs(dy))
	end
	t += 6 / long
	return cx + dx * math.min(t, 1), cy + dy * math.min(t, 1)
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
		ax, ay = edge(a, x2, y2)
	end
	if b then
		bx, by = edge(b, x1, y1)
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

local function away(px: number, py: number, x1: number, y1: number, x2: number, y2: number): number
	local dx, dy = x2 - x1, y2 - y1
	local long = dx * dx + dy * dy
	local t = if long == 0 then 0 else math.clamp(((px - x1) * dx + (py - y1) * dy) / long, 0, 1)
	return math.sqrt((px - x1 - dx * t) ^ 2 + (py - y1 - dy * t) ^ 2)
end

local function box_of(it: Item): (number, number, number, number)
	if it.kind == "arrow" then
		local x1, y1, x2, y2 = ends(it)
		return math.min(x1, x2), math.min(y1, y2), math.abs(x2 - x1), math.abs(y2 - y1)
	end
	return it.x, it.y, it.w, it.h
end

local function hit(x: number, y: number, only_shapes: boolean?): string?
	local room = 7 / zoom
	for i = #order, 1, -1 do
		local it = items[order[i]]
		if it.kind == "arrow" then
			if not only_shapes then
				local x1, y1, x2, y2 = ends(it)
				if away(x, y, x1, y1, x2, y2) < room then
					return it.id
				end
			end
		elseif it.kind == "pen" then
			if not only_shapes and inside(it, x, y, room) then
				local p = it.points
				for k = 1, #p - 3, 2 do
					if away(x - it.x, y - it.y, p[k], p[k + 1], p[k + 2], p[k + 3]) < room then
						return it.id
					end
				end
			end
		elseif inside(it, x, y, if only_shapes then room else 0) then
			return it.id
		end
	end
	return nil
end

local shapes: { [string]: { sign: string, lines: rough.Lines, hatch: rough.Lines? } } = {}

local function style(): string
	local record: any = board and store.read.value("boards", board)
	return if type(record) == "table" and LOOSE[record.style] then record.style else "hand"
end

local function shape_of(it: Item, loose: number)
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
	local made = { sign = now, lines = lines, hatch = hatch }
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

local function draw(canvas: any, it: Item, loose: number, moved: ((string) -> Item?)?)
	local width = math.max(0.6, INK * zoom)
	if it.kind == "arrow" then
		local x1, y1, x2, y2 = ends(it, moved)
		local now = `{x1 // 1} {y1 // 1} {x2 // 1} {y2 // 1} {loose}`
		local was = shapes[it.id]
		if not was or was.sign ~= now then
			local lines = rough.line(0, 0, x2 - x1, y2 - y1, it.id, loose)
			for _, line in rough.head(0, 0, x2 - x1, y2 - y1, it.id, loose) do
				table.insert(lines, line)
			end
			was = { sign = now, lines = lines }
			shapes[it.id] = was
		end
		trace(canvas, was.lines, x1, y1, width, it.color)
		if it.laid then
			local mx, my = ((x1 + x2) / 2 - it.laid.w / 2 - ox) * zoom, ((y1 + y2) / 2 - it.laid.h / 2 - oy) * zoom
			canvas:rect(mx - 4 * zoom, my, (it.laid.w + 8) * zoom, it.laid.h * zoom, "bg", 4)
			budget += letters.draw(canvas, it.laid, mx, my, zoom, it.laid.w * zoom, it.color)
		end
		return
	end
	local sx, sy = (it.x - ox) * zoom, (it.y - oy) * zoom
	if it.kind == "text" then
		budget += letters.draw(canvas, it.laid, sx, sy, zoom, nil, it.color)
	elseif it.kind == "pen" then
		trace(canvas, { it.points }, it.x, it.y, width * 1.2, it.color)
	else
		local shape = shape_of(it, loose)
		if it.fill ~= "none" then
			local outline = shape.lines[1]
			local flat = letters.scratch(#outline)
			for i = 1, #outline, 2 do
				flat[i] = sx + outline[i] * zoom
				flat[i + 1] = sy + outline[i + 1] * zoom
			end
			canvas:fill(flat, "bg")
			if it.fill == "light" then
				canvas:fill(flat, canvas:color(it.fill_color, 0.16))
			elseif shape.hatch then
				trace(canvas, shape.hatch, it.x, it.y, width * 0.6, canvas:color(it.fill_color, 0.5))
			end
			budget += #outline
		end
		trace(canvas, shape.lines, it.x, it.y, width, it.color)
		if it.laid then
			local lip = if it.kind == "database" then math.min(it.h / 5, 16) else 0
			budget += letters.draw(canvas, it.laid, sx, sy + ((it.h + lip - it.laid.h) / 2) * zoom, zoom, it.w * zoom, it.color)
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

local painted = 0
local stale = false
local drawn_style = ""

local STEP = 0.004

local function paint_on()
	local t0 = os.clock()
	local size = attn.size()
	local loose = LOOSE[style()]
	local i = painted
	while i < #order do
		i += 1
		local id = order[i]
		local it = items[id]
		if budget > 40000 then
			i = #order
		elseif not held_away(it) and on_screen(it, size.w, size.h) then
			if editing and editing.id == id then
				if it.kind ~= "text" then
					draw(paper, setmetatable({ laid = false }, { __index = it }) :: any, loose)
				end
			else
				draw(paper, it, loose)
			end
			if os.clock() - t0 > STEP then
				break
			end
		end
	end
	painted = i
	if painted < #order then
		attn.everyFrame(true)
	end
end

local function paint()
	paper:clear()
	budget, painted = 0, 0
	paint_on()
end

local function tag(canvas: any, it: Item)
	local x, y = box_of(it)
	local laid = letters.lay(it.id, 12)
	local sx, sy = (x - ox) * zoom, (y - oy) * zoom - 18
	canvas:rect(sx - 3, sy, laid.w + 8, 16, "elevated", 4)
	letters.draw(canvas, laid, sx + 1, sy, 1, nil, "text-2")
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
	for id, at in glow do
		local it = items[id]
		if it then
			local x, y, w, h = box_of(it)
			local left = math.clamp(1 - (now - at) / 1.8, 0, 1)
			halo:rect((x - 8 - ox) * zoom, (y - 8 - oy) * zoom, (w + 16) * zoom, (h + 16) * zoom, halo:color("accent", 0.28 * left), 12)
		end
	end
end

local function sketch()
	ink:clear()
	budget = 0
	local loose = LOOSE[style()]
	local l = live
	local moved = if l then l.moved else nil
	if l and moved then
		local function at(id: string): Item?
			return moved[id]
		end
		for _, id in order do
			local it = items[id]
			if held_away(it) then
				draw(ink, moved[id] or it, loose, at)
			end
		end
	end
	if l and l.item then
		draw(ink, l.item, loose)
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
	for _, id in ids do
		local it = (moved and moved[id]) or items[id]
		local x, y, w, h = box_of(it)
		local sx, sy = (x - ox) * zoom - 5, (y - oy) * zoom - 5
		local sw, sh = w * zoom + 10, h * zoom + 10
		if it.kind ~= "arrow" then
			ink:path({ sx, sy, sx + sw, sy, sx + sw, sy + sh, sx, sy + sh }, 1, "accent", true)
		end
		if #ids == 1 and not moved then
			for _, at in handles(it) do
				local r = 4.5
				ink:circle((at.x - ox) * zoom, (at.y - oy) * zoom, r + 1.2, "accent")
				ink:circle((at.x - ox) * zoom, (at.y - oy) * zoom, r, "bg")
			end
		end
		if not names_shown then
			tag(ink, it)
		end
	end
	if names_shown then
		local size, n = attn.size(), 0
		for _, id in order do
			if n < 60 and on_screen(items[id], size.w, size.h) then
				n += 1
				tag(ink, items[id])
			end
		end
	end
end

local function repaint()
	stale = false
	paint()
	sketch()
	shine()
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

local function write(id: string, value: Item | false)
	if not board then
		return
	end
	local on = board :: string
	writes += 1
	local n = writes
	mine[id] = { value = value, item = if value then parse(id, value) else nil, n = n }
	written[id] = if value then sign(value) else nil
	dirty = true
	task.spawn(function()
		local out = if value then store.put("items", on, id, value) else store.remove("items", on, id)
		if mine[id] and mine[id].n == n then
			mine[id] = nil
			dirty = true
		end
		if out.outcome ~= "ok" then
			say(`Not saved: {out.reason or out.outcome}`)
		end
	end)
end

local function commit(changes: Changes)
	unplaced = false
	if next(changes) == nil then
		return
	end
	table.insert(done, changes)
	if #done > 100 then
		table.remove(done, 1)
	end
	undone = {}
	for id, change in changes do
		write(id, change.after)
	end
	sync()
	redraw()
end

local function step(from: { Changes }, to: { Changes }, back: boolean)
	local changes = table.remove(from)
	if not changes then
		return
	end
	local kept = {}
	for id, change in changes do
		local now = saved(id)
		local expected = if back then change.after else change.before
		if sign(now) == sign(expected) then
			write(id, if back then change.before else change.after)
		else
			table.insert(kept, id)
		end
	end
	if #kept > 0 then
		say(`Left as it is, changed since: {table.concat(kept, ", ")}`)
	end
	table.insert(to, changes)
	selected = {}
	sync()
	redraw()
end

local function with(it: Item, set: { [string]: any }): Item
	local out = table.clone(it.raw)
	for k, v in set do
		out[k] = if v == "none!" then nil else v
	end
	return out
end

local function fresh(kind: string): string
	local top = 0
	local function count(id: string)
		top = math.max(top, tonumber(string.match(id, `^{kind}%-(%d+)$`)) or 0)
	end
	for id in items do
		count(id)
	end
	for _, id in if board then watch(board).list:keys("all") else {} do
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


local function change_selected(make: (Item) -> { [string]: any }?)
	local changes: Changes = {}
	for _, id in chosen() do
		local set = make(items[id])
		if set then
			changes[id] = { before = items[id].raw, after = with(items[id], set) }
		end
	end
	commit(changes)
end

local function erase()
	local changes: Changes = {}
	for _, id in chosen() do
		changes[id] = { before = items[id].raw, after = false }
	end
	for id, it in items do
		if it.kind == "arrow" and not changes[id] then
			local a, b = it.from and changes[it.from], it.to and changes[it.to]
			if a and b then
				changes[id] = { before = it.raw, after = false }
			elseif a or b then
				local x1, y1, x2, y2 = ends(it)
				local set: { [string]: any } = {}
				if a then
					set = { from = "none!", x = round(x1), y = round(y1) }
				else
					set = { to = "none!", x2 = round(x2), y2 = round(y2) }
				end
				changes[id] = { before = it.raw, after = with(it, set) }
			end
		end
	end
	selected = {}
	commit(changes)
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
		local points = table.create(#it.points)
		for i, p in it.points do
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
	local e = { id = id, key = key, was = text, filled = text == "" }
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

local function close_text(text: string?)
	local e = editing
	editing = nil
	local it = if e then items[e.id] else nil
	if e and it and e.id == NEW_TEXT then
		mine[NEW_TEXT] = nil
		dirty = true
		sync()
		if text and text ~= "" then
			commit({ [fresh("text")] = { before = false, after = with(it, { text = text }) } })
		end
	elseif e and it and text and e.filled then
		local emptied = text == "" and it.kind == "text"
		if emptied and (it.text == "" or e.was ~= "") then
			commit({ [e.id] = { before = it.raw, after = false } })
		elseif text ~= e.was and text ~= it.text then
			commit({ [e.id] = { before = it.raw, after = with(it, { text = if text == "" then "none!" else text }) } })
		end
	end
	redraw()
	attn.focus("board.keys")
end


local boards = store.list("boards", {
	order = function(b)
		return { "all", string.lower(tostring(b.name or "")) }
	end,
})

local function open_board(id: string)
	if editing then
		close_text(attn.text(editing.key))
	end
	board = id
	zoom, tool = 1, "select"
	ox, oy = -60, -90
	sync()
	redraw()
	task.spawn(function()
		store.put("last", "board", id)
	end)
end

local function make_board(name: string)
	local base = string.gsub(string.gsub(string.lower(name), "[^%w]+", "-"), "^%-*(.-)%-*$", "%1")
	base = if base == "" then "board" else base
	local id, n = base, 1
	while store.read.value("boards", id) do
		n += 1
		id = `{base}-{n}`
	end
	local out = store.put("boards", id, { name = name, style = "hand", made = attn.now() })
	if out.outcome == "ok" then
		open_board(id)
	else
		say(`Not made: {out.reason or out.outcome}`)
	end
end

local function board_name(): string
	local record: any = board and store.read.value("boards", board)
	return if type(record) == "table" and type(record.name) == "string" then record.name else board or "Board"
end

local function set_board(field: string, value: any)
	if board then
		local on = board
		task.spawn(function()
			store.put("boards", on, field, value)
			shapes = {}
			redraw()
		end)
	end
end


local function zoom_to(z: number)
	local size = attn.size()
	local cx, cy = ox + size.w / 2 / zoom, oy + size.h / 2 / zoom
	zoom = math.clamp(z, 0.1, 4)
	ox, oy = cx - size.w / 2 / zoom, cy - size.h / 2 / zoom
	redraw()
end

local function view(): string
	local size = attn.size()
	return `x {round(ox)} to {round(ox + size.w / zoom)}, y {round(oy + 60 / zoom)} to {round(oy + (size.h - 70) / zoom)}`
end

local function fit()
	local x1, y1, x2, y2 = math.huge, math.huge, -math.huge, -math.huge
	for _, it in items do
		local x, y, w, h = box_of(it)
		x1, y1, x2, y2 = math.min(x1, x), math.min(y1, y), math.max(x2, x + w), math.max(y2, y + h)
	end
	local size = attn.size()
	if x1 == math.huge or size.w == 0 then
		zoom, ox, oy = 1, -60, -90
	else
		local w, h = size.w - 80, size.h - 170
		zoom = math.clamp(math.min(w / math.max(x2 - x1, 1), h / math.max(y2 - y1, 1)), 0.1, 1.2)
		ox = (x1 + x2) / 2 - size.w / 2 / zoom
		oy = (y1 + y2) / 2 - (size.h - 10) / 2 / zoom
	end
	redraw()
end

local JUMP = 2000

local function on_scroll(e: any)
	local dx, dy = e.x - scroll.x, e.y - scroll.y
	if math.abs(dx) < JUMP and math.abs(dy) < JUMP then
		ox += dx / zoom
		oy += dy / zoom
	end
	scroll.x, scroll.y = e.x, e.y
	if math.min(e.x, e.y) < JUMP or math.max(e.x, e.y) > WORLD - 2 * JUMP then
		attn.scrollIntoView("middle")
	end
	redraw()
end


local function thinned(points: { number }): { number }
	local out = { points[1], points[2] }
	for i = 3, #points - 3, 2 do
		local n = #out
		if away(points[i], points[i + 1], out[n - 1], out[n], points[i + 2], points[i + 3]) > 0.35
			or math.abs(points[i] - out[n - 1]) + math.abs(points[i + 1] - out[n]) > 24 then
			table.insert(out, points[i])
			table.insert(out, points[i + 1])
		end
	end
	table.insert(out, points[#points - 1])
	table.insert(out, points[#points])
	return out
end

local function base_of(kind: string): Item
	local raw: Item = { type = kind, color = color, z = top_z() }
	if SHAPE[kind] then
		raw.fill = fill
	end
	return raw
end

local function down(x: number, y: number, e: any)
	if attn.keyHeld("Space") then
		live = { pan = true, ox = ox, oy = oy }
		return
	end
	if tool == "select" then
		local ids = chosen()
		if #ids == 1 then
			for _, at in handles(items[ids[1]]) do
				if math.abs(at.x - x) * zoom < 9 and math.abs(at.y - y) * zoom < 9 then
					live = { grip = at.at, id = ids[1], moved = { [ids[1]] = items[ids[1]] } }
					paint()
					return
				end
			end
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
		paint()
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
		l.moved = { [l.id] = parse(l.id, l.after) or it }
	elseif l.drag then
		local dx, dy = x - l.x0, y - l.y0
		if l.moved or math.abs(dx) + math.abs(dy) > 4 / zoom then
			local first = l.moved == nil
			l.moved = {}
			for _, id in chosen() do
				local set = shifted(items[id], dx, dy)
				if set then
					l.moved[id] = setmetatable(set, { __index = items[id] }) :: any
				end
			end
			if first then
				paint()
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
			if math.abs(x - p[#p - 1]) + math.abs(y - p[#p]) >= 1.2 / zoom then
				table.insert(p, x)
				table.insert(p, y)
			end
			l.item = { id = l.id, kind = "pen", x = 0, y = 0, points = if #p >= 4 then p else { x, y, x + 0.1, y }, color = raw.color }
		elseif l.make == "arrow" then
			l.over = hit(x, y, true)
			local to = if l.over ~= l.from then l.over else nil
			l.over = to
			raw.from, raw.to = l.from, to
			raw.x, raw.y = if l.from then nil else round(l.x0), if l.from then nil else round(l.y0)
			raw.x2, raw.y2 = if to then nil else round(x), if to then nil else round(y)
			l.item = parse(l.id, raw)
			l.long = math.abs(x - l.x0) + math.abs(y - l.y0)
		else
			raw.x, raw.y = round(math.min(x, l.x0)), round(math.min(y, l.y0))
			raw.w, raw.h = round(math.abs(x - l.x0)), round(math.abs(y - l.y0))
			if e.shift then
				raw.w = math.max(raw.w, raw.h)
				raw.h = raw.w
			end
			l.item = parse(l.id, raw)
		end
	end
end

local function up(l: any, x: number, y: number)
	live = nil
	if l.make then
		l.id = fresh(l.make)
	end
	if l.grip then
		if l.after and items[l.id] then
			commit({ [l.id] = { before = items[l.id].raw, after = l.after } })
		end
	elseif l.drag then
		if l.moved then
			last_down.at = 0
			local dx, dy = x - l.x0, y - l.y0
			change_selected(function(it)
				return shifted(it, dx, dy)
			end)
		end
	elseif l.write then
		local id = hit(x, y, true)
		if id then
			selected = { [id] = true }
			open_text(id)
		else
			local raw = base_of("text")
			raw.x, raw.y, raw.text = round(l.x0), round(l.y0 - WRITING * 0.6), ""
			mine[NEW_TEXT] = { value = raw, item = parse(NEW_TEXT, raw), n = -1 }
			dirty = true
			sync()
			open_text(NEW_TEXT)
		end
		tool = "select"
	elseif l.make == "pen" then
		local p = thinned(l.points)
		local x0, y0 = math.huge, math.huge
		for i = 1, #p, 2 do
			x0, y0 = math.min(x0, p[i]), math.min(y0, p[i + 1])
		end
		if #p == 4 and p[1] == p[3] and p[2] == p[4] then
			p[3] += 0.5
		end
		local raw = l.raw
		raw.x, raw.y, raw.points = round(x0), round(y0), table.create(#p)
		for i = 1, #p, 2 do
			raw.points[i] = round((p[i] - raw.x) * 10) / 10
			raw.points[i + 1] = round((p[i + 1] - raw.y) * 10) / 10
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
	redraw()
end

local function on_drag(e: any)
	local x, y = (e.x - scroll.x) / zoom + ox, (e.y - scroll.y) / zoom + oy
	if e.phase == "down" then
		menu = nil
		if editing then
			close_text(attn.text(editing.key))
		end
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
	sketch()
end


local function set_color(c: string)
	color = c
	change_selected(function(it)
		return { color = c }
	end)
end

local function next_fill()
	fill = FILLS[(table.find(FILLS, fill) or 1) % #FILLS + 1]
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
	local name = e.name
	local nudge = NUDGE[name]
	if nudge then
		local by = if e.shift then 40 else 10
		if next(selected) then
			change_selected(function(it)
				return shifted(it, nudge[1] * by, nudge[2] * by)
			end)
		else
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
	elseif name == "s" then
		attn.focus("say")
	elseif name == "Enter" or name == "i" then
		local ids = chosen()
		if #ids == 1 and items[ids[1]].kind ~= "pen" then
			open_text(ids[1])
		end
	elseif name == "a" and join() then
		tool = "select"
	elseif tonumber(name) and COLORS[tonumber(name) :: number] then
		set_color(COLORS[tonumber(name) :: number])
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
	local record: any = board and store.read.value("boards", board)
	local id = type(record) == "table" and record.agent
	return if type(id) == "string" then from_attn.read.value("sessions", id) else nil
end

local GUIDE = [[
---
This is about the board "%s" in attn (module draw, board id %s). %s They see %s of the board. The attached picture is what the person sees now.

Read it: attn module data get draw '["items","BOARD"]'   (a map of item id to item)
Add or change one item: attn module data put draw '["items","BOARD","<id>"]' '<the whole item as JSON>'
Erase one: attn module data remove draw '["items","BOARD","<id>"]'
See it: attn surface shot draw/board --to board.png
The person sees each change at once. Put one item at a time, and keep the ids of the items you change.
Keep new items in what the person sees when they fit there, and leave the person's items where they are unless asked. The board offers to show what lands outside.

Items (x grows to the right, y down, in points; name a new item for what it is, such as orders-db, and never a kind and a number, such as box-7, which the person's next item may get):
- {"type":"box","x":0,"y":0,"w":160,"h":80,"text":"API"}; also "ellipse" and "database"
- {"type":"arrow","from":"box-1","to":"box-2","text":"reads"}: stays attached when a box moves. A loose end: x,y for the start, x2,y2 for the end
- {"type":"text","x":0,"y":0,"text":"a note","size":20}: does not wrap, so break lines with \n. At size 20 a letter is about 10 wide and a line 25 high
- {"type":"pen","x":0,"y":0,"points":[0,0,10,5]}: points from x,y
Optional: "color" and "fill_color" text, accent, success, warning, error or muted; "fill" none, light or hatch; "z" to put it above lower ones.
Leave 80 points or more between boxes, so that arrows and their words fit. New items glow for a moment.]]

local function message(text: string): string
	local ids = chosen()
	local selected = if #ids > 0 then `Selected: {table.concat(ids, ", ")}.` else "Nothing is selected, so it is about the whole board."
	local id = board :: string
	local at_hand = string.gsub(GUIDE, "BOARD", function() return id end)
	return text .. "\n" .. string.format(at_hand, board_name(), id, selected, view())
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
	sending = true
	local out = attn.run("agent.message", { id = to.id, text = message(text), picture = true })
	sending = false
	if out.outcome == "ok" then
		attn.setText("say", "")
		say(`Sent to {to.label or to.id}`)
	else
		say(`Not sent: {out.reason or out.outcome}`)
	end
end


local icon_of: { [string]: any } = {}
for _, t in TOOLS do
	icon_of[t.tool] = attn.canvas("icon-" .. t.tool)
end
local icons_for = ""

local function draw_icons()
	if icons_for == tool then
		return
	end
	icons_for = tool
	for _, t in TOOLS do
		local c = icon_of[t.tool]
		local on = if t.tool == tool then "accent" else "text-2"
		c:clear()
		local lines: rough.Lines
		if t.tool == "select" then
			lines = { { 5, 3, 5, 16, 8.5, 12.5, 11, 17.5, 13, 16.5, 10.7, 11.8, 15.5, 11.5, 5, 3 } }
		elseif t.tool == "box" then
			lines = rough.box(15, 12, "icon", 0.35)
		elseif t.tool == "ellipse" then
			lines = rough.ellipse(16, 13, "icon", 0.35)
		elseif t.tool == "arrow" then
			lines = rough.line(3, 16, 17, 4, "icon", 0.3)
			for _, line in { { 11, 4, 17, 4, 16.5, 10 } } do
				table.insert(lines, line)
			end
		elseif t.tool == "pen" then
			lines = { { 3, 15, 5, 8, 8, 5, 9, 9, 7.5, 14, 10, 14.5, 13, 10, 14.5, 13, 17.5, 11.5 } }
		else
			lines = { { 4, 5, 16, 5 }, { 10, 5, 10, 16.5 } }
		end
		local dx = if t.tool == "box" then 2.5 elseif t.tool == "ellipse" then 2 else 0
		local dy = if t.tool == "box" then 4 elseif t.tool == "ellipse" then 3.5 else 0
		for _, line in lines do
			local out = {}
			for i = 1, #line, 2 do
				out[i], out[i + 1] = line[i] + dx, line[i + 1] + dy
			end
			c:path(out, 1.4, on)
		end
	end
end

local KEYS = {
	{ "v", "select" }, { "r", "box" }, { "o", "ellipse" }, { "a", "arrow, or join two selected boxes" }, { "p", "pen" }, { "t", "text" },
	{ { "h", "j", "k", "l", "Left", "Down", "Up", "Right" }, "move what is selected, or the view" },
	{ { "Enter", "i" }, "write in it" }, { { "x", "Backspace", "Delete" }, "erase" }, { { "u", "z" }, "undo, and with Shift redo" },
	{ "f", "fill" }, { { "1", "2", "3", "4", "5", "6" }, "color" }, { "g", "show ids" },
	{ { "+", "=", "-" }, "zoom" }, { "0", "show all" }, { "s", "write to the agent" }, { "Space", "hold to move the view" },
}

local ESCAPES = table.clone(KEYS)
table.insert(ESCAPES, { "Escape", "back to selecting, then to nothing selected" })

local function island(props: { [string]: any }, children: { any })
	props.fill, props.border, props.radius, props.shadow = "panel", "border-subtle", 10, "md"
	props.align = props.align or "center"
	return ui.row(props, children)
end

local function toolbar()
	draw_icons()
	local parts = {}
	for _, t in TOOLS do
		local on = tool == t.tool
		table.insert(parts, ui.box({
			key = "tool-" .. t.tool, w = 32, h = 32, radius = 7, center = true, cursor = "pointer", role = "button",
			label = t.says, help = `{t.says} ({string.upper(t.key)})`, fill = if on then "selected" else nil, hover = "selected",
			onPress = function()
				tool = t.tool
				attn.focus("board.keys")
			end,
		}, { ui.box({ w = 20, h = 20 }, { ui.canvas({ key = "icon-" .. t.tool, w = 20, h = 20 }) }) }))
	end
	table.insert(parts, ui.box({ w = 1, h = 20, fill = "border-subtle", mx = 5 }))
	for _, c in COLORS do
		table.insert(parts, ui.box({
			key = "color-" .. c, w = 24, h = 32, center = true, cursor = "pointer", role = "button", label = "Color " .. c,
			onPress = function()
				set_color(c)
				redraw()
			end,
		}, { ui.box({ w = 16, h = 16, radius = 8, fill = c, border = if color == c then "focus" else "border-subtle", borderWidth = if color == c then 2 else 1 }) }))
	end
	table.insert(parts, ui.box({ w = 1, h = 20, fill = "border-subtle", mx = 5 }))
	table.insert(parts, ui.button({ key = "fill", label = `Fill: {fill}`, look = "quiet", onPress = function()
		next_fill()
		redraw()
	end }))
	table.insert(parts, ui.button({ key = "undo", label = "Undo", look = "quiet", disabled = #done == 0, onPress = function() step(done, undone, true) end }))
	table.insert(parts, ui.button({ key = "redo", label = "Redo", look = "quiet", disabled = #undone == 0, onPress = function() step(undone, done, false) end }))
	if next(selected) then
		table.insert(parts, ui.button({ key = "erase", icon = "trash", label = "Erase what is selected", onPress = erase }))
	end
	return island({ key = "toolbar", px = 6, py = 4, gap = 2, wrap = true }, parts)
end

local function words_field()
	local e = editing
	local it = e and items[e.id]
	if not e or not it then
		return nil
	end
	local x, y, w, h = box_of(it)
	local wide = math.clamp(w * zoom - 12, 160, 420)
	local sx = (x + w / 2 - ox) * zoom - wide / 2
	local sy = (y + h / 2 - oy) * zoom - 16
	if it.kind == "text" then
		sx = (x - ox) * zoom - 8
		wide = math.max(wide, 240)
	end
	return ui.box({ pin = { left = math.max(sx, 4), top = math.max(sy, 4) }, w = wide, key = "words.at" }, {
		ui.field({
			key = e.key, label = "Text", placeholder = "Text, then Return", grow = 1, keys = { "Escape" },
			onSubmit = function(event) close_text(event.text) end,
			onKey = function(event)
				if event.name == "Escape" then
					close_text(attn.text(e.key))
				end
			end,
		}),
	})
end

local function send_bar()
	local to = agent()
	local ids = chosen()
	local about = if #ids == 0 then "the whole board" elseif #ids == 1 then ids[1] else `{#ids} selected`
	return island({ key = "send", pl = 6, pr = 6, py = 5, gap = 6, grow = 1, maxW = 760 }, {
		if to then ui.dot({ state = to.state }) else nil,
		ui.button({ key = "to", label = if to then (to.label or to.id) else "Pick an agent", look = "quiet", onPress = function() menu = "agents" end }),
		ui.field({ key = "say", label = "Message", grow = 1, placeholder = `Ask about {about}, such as: add a database under it`, onSubmit = send,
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
		if board then
			table.insert(rows, { key = "rename", label = "Rename this board", icon = "pencil" })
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
	elseif naming then
		local function finish(text: string)
			text = string.match(text, "^%s*(.-)%s*$") or ""
			local how = naming
			naming = nil
			if text == "" then
				return
			end
			if how == "new" then make_board(text) else set_board("name", text) end
		end
		return ui.popover({ key = "naming", anchor = "boards", open = true, title = if naming == "new" then "New board" else "Rename board", returnFocus = true,
			actions = { { key = "ok", label = if naming == "new" then "Make" else "Rename", look = "primary" } },
			onAction = function() finish(attn.text("name")) end,
			onDismiss = function() naming = nil end,
		}, { ui.field({ key = "name", label = "Name", placeholder = "Name", onSubmit = function(e) finish(e.text) end }) })
	end
	return nil
end

local had = { w = 0, h = 0 }

local function frame()
	local now = os.clock()
	for id, at in glow do
		if now - at > 1.8 then
			glow[id] = nil
		end
	end
	shine()
	if painted < #order then
		paint_on()
	end
	if next(glow) == nil and painted >= #order then
		attn.everyFrame(false)
	end
	return false
end

local function empty()
	return ui.box({ pin = { left = 0, right = 0, top = 0, bottom = 0 }, center = true }, {
		ui.col({ gap = 12, align = "center" }, {
			ui.text("A board to draw on, with your agents", { size = 16, weight = "semibold" }),
			ui.text("Agents see what you draw, and you see what they draw.", { size = 13, color = "text-2" }),
			ui.button({ key = "first", label = "Make the first board", look = "primary", onPress = function() make_board("My first board") end }),
		}),
	})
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

return {
	frame = frame,
	render = function()
		if not board then
			local subject = attn.subject()
			local wanted = if type(subject) == "table" and type(subject.board) == "string" then subject.board else store.read.value("last", "board")
			if type(wanted) == "string" and store.read.value("boards", wanted) then
				board = wanted
			else
				board = boards:keys("all", 1)[1]
			end
		end
		local size = attn.size()
		local was = loaded
		if changed() or had.w ~= size.w or had.h ~= size.h then
			sync()
			if size.w > 0 and (was ~= board or had.w == 0 or (unplaced and #order > 0)) then
				unplaced = #order == 0
				fit()
			end
			if had.w == 0 and size.w > 0 then
				task.delay(0, function()
					attn.scrollIntoView("middle")
				end)
			end
			had = { w = size.w, h = size.h }
			redraw()
		end
		if drawn_style ~= style() then
			drawn_style = style()
			redraw()
		end
		if stale then
			repaint()
		end
		local unseen = if board then out_of_view() else 0
		local all = { left = 0, right = 0, top = 0, bottom = 0 }
		return ui.keys({ key = "board.keys", keys = if tool ~= "select" or next(selected) or live then ESCAPES else KEYS, onKey = on_key, autofocus = true }, {
			ui.box({ grow = 1, w = "full", h = "full", minH = 0, fill = "bg", clip = true }, {
				ui.box({ pin = all }, { ui.canvas({ key = "halo", w = "full", h = "full" }) }),
				ui.box({ pin = all }, { ui.canvas({ key = "paper", w = "full", h = "full" }) }),
				ui.box({ pin = all }, { ui.canvas({ key = "ink", w = "full", h = "full" }) }),
				ui.box({ key = "pan", pin = all, scrollX = true, scrollY = true, onScroll = on_scroll }, {
					ui.drag({ key = "sheet", w = WORLD, h = WORLD, shrink = false, onDrag = on_drag }, {
						ui.box({ w = WORLD, h = WORLD, cursor = if tool == "select" then "default" else "crosshair" }, {
							ui.box({ key = "middle", pin = { left = WORLD / 2, top = WORLD / 2 }, w = 1, h = 1 }),
						}),
					}),
				}),
				if board then nil else empty(),
				words_field(),
				if board then ui.box({ pin = { left = 0, right = 0, top = 10 }, justify = "center" }, { toolbar() }) else nil,
				ui.box({ pin = { left = 10, top = if size.w > 0 and size.w < 900 then 62 else 14 } }, {
					ui.button({ key = "boards", label = board_name() .. " ▾", look = "quiet", onPress = function() menu = "boards" end }),
				}),
				if board then ui.box({ pin = { left = 12, right = 12, bottom = 12 }, justify = "center" }, { send_bar() }) else nil,
				ui.box({ pin = { left = 14, bottom = 62 } }, {
					ui.text(
						if said ~= "" then said elseif #bad > 0 then "Cannot draw: " .. table.concat(bad, "; ") elseif names_shown then `{round(zoom * 100)}% · {#order} items` else `{round(zoom * 100)}%`,
						{ size = 12, color = if #bad > 0 and said == "" then "warning" else "text-3", tabular = true }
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
