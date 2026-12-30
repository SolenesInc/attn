--!strict
--- The points of lines drawn by hand.
local strokes = {}

--- How far (px, py) is from the line between two points.
function strokes.away(px: number, py: number, x1: number, y1: number, x2: number, y2: number): number
	local dx, dy = x2 - x1, y2 - y1
	local long = dx * dx + dy * dy
	local t = if long == 0 then 0 else math.clamp(((px - x1) * dx + (py - y1) * dy) / long, 0, 1)
	return math.sqrt((px - x1 - dx * t) ^ 2 + (py - y1 - dy * t) ^ 2)
end

--- The points that a buffer keeps, as x and y in turn.
function strokes.points_of(packed: buffer): { number }
	local out = table.create(buffer.len(packed) // 4)
	for i = 1, buffer.len(packed) // 4 do
		out[i] = buffer.readf32(packed, i * 4 - 4)
	end
	return out
end

--- The fewest of `points` whose line stays within `room` of the hand's.
function strokes.simplified(points: { number }, room: number): { number }
	local n = #points // 2
	local keep = table.create(n, false)
	keep[1], keep[n] = true, true
	local open = { 1, n }
	while #open > 0 do
		local last = table.remove(open) :: number
		local first = table.remove(open) :: number
		local x1, y1, x2, y2 = points[first * 2 - 1], points[first * 2], points[last * 2 - 1], points[last * 2]
		local far, at = room, 0
		for i = first + 1, last - 1 do
			local d = strokes.away(points[i * 2 - 1], points[i * 2], x1, y1, x2, y2)
			if d > far then
				far, at = d, i
			end
		end
		if at > 0 then
			keep[at] = true
			table.insert(open, first)
			table.insert(open, at)
			table.insert(open, at)
			table.insert(open, last)
		end
	end
	local out = {}
	for i = 1, n do
		if keep[i] then
			table.insert(out, points[i * 2 - 1])
			table.insert(out, points[i * 2])
		end
	end
	return out
end

return strokes
