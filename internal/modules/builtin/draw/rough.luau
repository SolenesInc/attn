--!strict
local rough = {}

export type Lines = { { number } }

local function dice(seed: string): () -> number
	local h = 5381
	for i = 1, #seed do
		h = (h * 33 + string.byte(seed, i)) % 2147483647
	end
	h = h % 2147483646 + 1
	return function()
		h = (h * 48271) % 2147483647
		return h / 2147483647 * 2 - 1
	end
end

local function noise(roll: () -> number, knots: number, amp: number): (number) -> (number, number)
	local dx, dy = {}, {}
	for i = 1, knots + 1 do
		dx[i], dy[i] = roll() * amp, roll() * amp
	end
	return function(t: number)
		local at = math.clamp(t, 0, 1) * knots
		local i = math.min(math.floor(at), knots - 1)
		local f = at - i
		f = f * f * (3 - 2 * f)
		return dx[i + 1] + (dx[i + 2] - dx[i + 1]) * f, dy[i + 1] + (dy[i + 2] - dy[i + 1]) * f
	end
end

local function around(outline: (number) -> (number, number), steps: number, seed: string, loose: number, long: number): Lines
	local roll = dice(seed)
	local lines: Lines = {}
	for pass = 1, if loose > 0 then 2 else 1 do
		local amp = loose * math.clamp(long / 260, 0.6, 1.6)
		local bend = noise(roll, 8, amp)
		local from = if loose > 0 then roll() * 0.02 else 0
		local over = if loose > 0 then 0.012 * loose else 0
		local line = table.create(steps * 2 + 2)
		for i = 0, steps do
			local t = i / steps
			local x, y = outline((from + t * (1 + over)) % 1)
			local bx, by = bend(t)
			table.insert(line, x + bx)
			table.insert(line, y + by)
		end
		table.insert(lines, line)
	end
	return lines
end

function rough.box(w: number, h: number, seed: string, loose: number): Lines
	local r = math.min(14, w / 4, h / 4)
	local marks: { number } = {}
	local corners = { { w - r, r, -90 }, { w - r, h - r, 0 }, { r, h - r, 90 }, { r, r, 180 } }
	local starts = { { r, 0 }, { w, r }, { w - r, h }, { 0, h - r } }
	local stops = { { w - r, 0 }, { w, h - r }, { r, h }, { 0, r } }
	for side = 1, 4 do
		local a, b = starts[side], stops[side]
		for i = 0, 3 do
			table.insert(marks, a[1] + (b[1] - a[1]) * i / 3)
			table.insert(marks, a[2] + (b[2] - a[2]) * i / 3)
		end
		local c = corners[side]
		for i = 1, 4 do
			local angle = math.rad(c[3] + 18 * i)
			table.insert(marks, c[1] + r * math.cos(angle))
			table.insert(marks, c[2] + r * math.sin(angle))
		end
	end
	local n = #marks / 2
	return around(function(t)
		local i = math.floor(t * n + 0.5) % n
		return marks[i * 2 + 1], marks[i * 2 + 2]
	end, n, seed, loose, w + h)
end

function rough.ellipse(w: number, h: number, seed: string, loose: number): Lines
	return around(function(t)
		local a = t * math.pi * 2 - 1.9
		return w / 2 + w / 2 * math.cos(a), h / 2 + h / 2 * math.sin(a)
	end, 36, seed, loose, w + h)
end

function rough.line(x1: number, y1: number, x2: number, y2: number, seed: string, loose: number): Lines
	local roll = dice(seed)
	local long = math.sqrt((x2 - x1) ^ 2 + (y2 - y1) ^ 2)
	local nx, ny = 0, 0
	if long > 0 then
		nx, ny = -(y2 - y1) / long, (x2 - x1) / long
	end
	local bow = roll() * loose * math.min(long / 40, 7)
	local lines: Lines = {}
	for pass = 1, if loose > 0 then 2 else 1 do
		local bend = noise(roll, 3, loose * math.clamp(long / 200, 0.25, 1.1))
		local line = table.create(18)
		for i = 0, 8 do
			local t = i / 8
			local arc = bow * 4 * t * (1 - t)
			local bx, by = bend(t)
			table.insert(line, x1 + (x2 - x1) * t + nx * arc + bx)
			table.insert(line, y1 + (y2 - y1) * t + ny * arc + by)
		end
		table.insert(lines, line)
	end
	return lines
end

function rough.head(x1: number, y1: number, x2: number, y2: number, seed: string, loose: number): Lines
	local roll = dice(seed .. "head")
	local angle = math.atan2(y2 - y1, x2 - x1)
	local size = math.min(16, math.sqrt((x2 - x1) ^ 2 + (y2 - y1) ^ 2) / 2)
	local lines: Lines = {}
	for _, side in { -1, 1 } do
		local a = angle + math.pi + side * (0.42 + roll() * 0.05 * loose)
		local mx, my = roll() * loose, roll() * loose
		table.insert(lines, {
			x2 + size * math.cos(a), y2 + size * math.sin(a),
			x2 + size / 2 * math.cos(a) + mx, y2 + size / 2 * math.sin(a) + my,
			x2, y2,
		})
	end
	return lines
end

function rough.database(w: number, h: number, seed: string, loose: number): Lines
	local lip = math.min(h / 5, 16)
	local body = around(function(t)
		if t < 0.25 then
			return 0, lip + (h - 2 * lip) * t * 4
		elseif t < 0.5 then
			local a = math.pi - (t - 0.25) * 4 * math.pi
			return w / 2 + w / 2 * math.cos(a), h - lip + lip * math.sin(a)
		elseif t < 0.75 then
			return w, h - lip - (h - 2 * lip) * (t - 0.5) * 4
		end
		local a = -(t - 0.75) * 4 * math.pi
		return w / 2 + w / 2 * math.cos(a), lip + lip * math.sin(a)
	end, 32, seed, loose, w + h)
	local rim = table.create(26)
	for i = 0, 12 do
		local a = i / 12 * math.pi
		table.insert(rim, w / 2 + w / 2 * math.cos(a))
		table.insert(rim, lip + lip * math.sin(a))
	end
	table.insert(body, rim)
	return body
end

function rough.hatch(w: number, h: number, span: (number) -> (number, number), seed: string, loose: number): Lines
	local roll = dice(seed .. "hatch")
	local lines: Lines = {}
	local slope = 0.8
	local step = 11
	for at = step / 2, w + h * slope, step do
		local first: { number }?, last: { number }? = nil, nil
		for i = 0, 24 do
			local y = h * i / 24
			local x = at - y * slope
			local l, r = span(y)
			if x >= l + 2 and x <= r - 2 and y > 2 and y < h - 2 then
				first = first or { x, y }
				last = { x, y }
			end
		end
		if first and last and first ~= last then
			table.insert(lines, {
				first[1] + roll() * loose, first[2] + roll() * loose,
				last[1] + roll() * loose, last[2] + roll() * loose,
			})
		end
	end
	return lines
end

return rough
