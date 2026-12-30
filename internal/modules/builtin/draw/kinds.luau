--!strict
--- The kinds of item that a board holds: how each is read from what agents and people saved, and compared.
local letters = require("./letters")

type Item = { [string]: any }

local kinds = {}

kinds.COLORS = { "text", "accent", "success", "warning", "error", "muted" }
kinds.FILLS = { "none", "light", "hatch" }
kinds.LABEL, kinds.WRITING = 18, 20
local KINDS: { [string]: string } = {
	box = "box", rectangle = "box", ellipse = "ellipse", circle = "ellipse", database = "database",
	arrow = "arrow", line = "arrow", text = "text", pen = "pen", freedraw = "pen",
}

--- A short text that differs when the value does.
function kinds.sign(value: any): string
	if type(value) ~= "table" then
		return tostring(value)
	end
	if #value > 0 then
		local a, b = 7, 11
		for _, v in value do
			if type(v) ~= "number" then
				a = -1
				break
			end
			a, b = (a * 31 + v * 10) % 2147483647, (b * 37 + v * 10) % 2147483629
		end
		if a >= 0 then
			return `[{#value} {a} {b}]`
		end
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
		keys[i] = k .. "=" .. kinds.sign(value[k])
	end
	return "{" .. table.concat(keys, ";") .. "}"
end

function kinds.number(v: any): number?
	if type(v) == "number" and v == v and math.abs(v) < 1e6 then
		return v
	end
	return nil
end

local function one_of(v: any, choices: { string }, otherwise: string): string
	return if type(v) == "string" and table.find(choices, v) then v else otherwise
end

kinds.STROKE = { __index = { kind = "pen", text = "", color = "text", fill = "none", size = kinds.LABEL } }

--- A stroke, of which a page holds thousands: it keeps only what differs from other strokes, and its points packed.
local function parse_stroke(id: string, raw: any): (Item?, string?)
	local x, y, points = kinds.number(raw.x), kinds.number(raw.y), raw.points
	if not (x and y) then
		return nil, "needs x and y"
	end
	if type(points) ~= "table" or #points < 2 or #points % 2 == 1 then
		return nil, "needs points, as x and y in turn"
	end
	local w, h = 1, 1
	local packed = buffer.create(#points * 4)
	for i, p in points do
		if not kinds.number(p) then
			return nil, "has a point that is not a number"
		end
		buffer.writef32(packed, i * 4 - 4, p)
		if i % 2 == 1 then w = math.max(w, p) else h = math.max(h, p) end
	end
	local color = one_of(raw.color, kinds.COLORS, "text")
	return setmetatable({
		id = id, x = x, y = y, w = w, h = h, z = kinds.number(raw.z) or 1e6, points = packed,
		color = if color ~= "text" then color else nil,
	}, kinds.STROKE) :: any, nil
end

--- The item of a saved value, or what is wrong with it.
function kinds.parse(id: string, raw: any): (Item?, string?)
	if type(raw) ~= "table" then
		return nil, "is not an object"
	end
	local kind = KINDS[raw.type]
	if not kind then
		return nil, "has no type that the board knows"
	end
	if kind == "pen" then
		return parse_stroke(id, raw)
	end
	local it: Item = {
		id = id, kind = kind,
		x = kinds.number(raw.x), y = kinds.number(raw.y), w = kinds.number(raw.w) or kinds.number(raw.width), h = kinds.number(raw.h) or kinds.number(raw.height),
		text = if type(raw.text) == "string" then raw.text else "",
		color = one_of(raw.color, kinds.COLORS, "text"),
		fill = one_of(raw.fill, kinds.FILLS, "none"),
		z = kinds.number(raw.z) or 1e6,
	}
	it.fill_color = one_of(raw.fill_color, kinds.COLORS, it.color)
	it.size = math.clamp(kinds.number(raw.size) or (if kind == "text" then kinds.WRITING else kinds.LABEL), 6, 200)
	if kind == "arrow" then
		it.from = if type(raw.from) == "string" then raw.from else nil
		it.to = if type(raw.to) == "string" then raw.to else nil
		it.x2, it.y2 = kinds.number(raw.x2), kinds.number(raw.y2)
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
	else
		it.laid = if it.text ~= "" then letters.lay(it.text, it.size, math.max((it.w or 180) - 20, 40)) else nil
		it.w = math.max(it.w or (if it.laid then it.laid.w + 40 else 160), 8)
		it.h = math.max(it.h or 70, if it.laid then it.laid.h + (if kind == "database" then 40 else 12) else 8)
	end
	return it
end

function kinds.inside(it: Item, x: number, y: number, room: number): boolean
	return x >= it.x - room and y >= it.y - room and x <= it.x + it.w + room and y <= it.y + it.h + room
end

--- Where a line from the middle of an item to (tx, ty) leaves it.
function kinds.edge(it: Item, tx: number, ty: number): (number, number)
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

function kinds.looks_as(a: Item, b: Item): boolean
	if a == b then
		return true
	elseif a.kind ~= b.kind then
		return false
	end
	for k, v in a do
		if k == "points" then
			if v ~= b.points and buffer.tostring(v) ~= buffer.tostring(b.points) then
				return false
			end
		elseif k ~= "laid" and v ~= b[k] then
			return false
		end
	end
	for k, v in b do
		if k ~= "points" and k ~= "laid" and v ~= a[k] then
			return false
		end
	end
	return true
end

return kinds
