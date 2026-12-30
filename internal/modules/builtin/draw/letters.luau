--!strict
local hand = require("./hand")

local letters = {}

type Glyph = { adv: number, fine: { { number } }, plain: { { number } } }

letters.LINE = 1.25
letters.PEN = 0.085

local glyphs: { [string]: Glyph } = {}
local extra = {
	["→"] = "760|90 330 660 330|500 460 660 330 500 200",
	["←"] = "760|670 330 100 330|260 460 100 330 260 200",
	["↓"] = "560|280 620 280 60|150 220 280 60 410 220",
	["↑"] = "560|280 60 280 620|150 460 280 620 410 460",
}
local unknown = "620|90 0 90 640 530 640 530 0 90 0"

local function thin(points: { number }): { number }
	local n = #points / 2
	if n <= 4 then
		return points
	end
	local out = { points[1], points[2] }
	for i = 3, n - 1, 2 do
		table.insert(out, points[i * 2 - 1])
		table.insert(out, points[i * 2])
	end
	table.insert(out, points[n * 2 - 1])
	table.insert(out, points[n * 2])
	return out
end

local function glyph(ch: string): Glyph
	local known = glyphs[ch]
	if known then
		return known
	end
	local source = (hand.glyphs :: any)[ch] or extra[ch] or unknown
	local parts = string.split(source, "|")
	local made: Glyph = { adv = tonumber(parts[1]) :: number, fine = {}, plain = {} }
	for i = 2, #parts do
		local points = {}
		for word in string.gmatch(parts[i], "%S+") do
			table.insert(points, tonumber(word) :: number)
		end
		table.insert(made.fine, points)
		table.insert(made.plain, thin(points))
	end
	glyphs[ch] = made
	return made
end

local function chars(text: string): { string }
	local out = {}
	for _, code in utf8.codes(text) do
		table.insert(out, utf8.char(code))
	end
	return out
end

function letters.width(text: string, size: number): number
	local w = 0
	for _, ch in chars(text) do
		w += if ch == " " then hand.space else glyph(ch).adv
	end
	return w * size / 1000
end

local pool: { [number]: { number } } = {}
function letters.scratch(n: number): { number }
	local list = pool[n]
	if not list then
		list = table.create(n, 0)
		pool[n] = list
	end
	return list
end

export type Laid = { lines: { { chars: { string }, w: number } }, w: number, h: number, size: number, weight: number? }

function letters.lay(text: string, size: number, room: number?): Laid
	local clean = if utf8.len(text) then text else string.gsub(text, "[\128-\255]", "?")
	local lines = {}
	local widest = 0
	local function add(line: string)
		local w = letters.width(line, size)
		widest = math.max(widest, w)
		table.insert(lines, { chars = chars(line), w = w })
	end
	for _, written in string.split(clean, "\n") do
		if not room then
			add(written)
			continue
		end
		local line = ""
		for _, word in string.split(written, " ") do
			local longer = if line == "" then word else line .. " " .. word
			if line ~= "" and letters.width(longer, size) > room then
				add(line)
				line = word
			else
				line = longer
			end
		end
		add(line)
	end
	return { lines = lines, w = widest, h = #lines * size * letters.LINE, size = size }
end

--- The most points that `letters.draw` puts on a canvas for `laid`, at any zoom.
function letters.weight(laid: Laid): number
	if laid.weight then
		return laid.weight
	end
	local weight = #laid.lines
	for _, line in laid.lines do
		for _, ch in line.chars do
			if ch ~= " " then
				for _, stroke in glyph(ch).fine do
					weight += #stroke / 2
				end
			end
		end
	end
	laid.weight = weight
	return weight
end

function letters.draw(canvas: any, laid: Laid, x: number, y: number, zoom: number, center: number?, ink: any): number
	local size = laid.size * zoom
	local k = size / 1000
	local spent = 0
	if size < 4 then
		for i, line in laid.lines do
			local lx = if center then x + (center - line.w * zoom) / 2 else x
			local ly = y + (i - 0.45) * size * letters.LINE
			canvas:line(lx, ly, lx + line.w * zoom, ly, math.max(0.5, size * 0.2), ink)
			spent += 1
		end
		return spent
	end
	local pen = math.max(0.8, size * letters.PEN)
	for i, line in laid.lines do
		local at = if center then x + (center - line.w * zoom) / 2 else x
		local base = y + (i - 1) * size * letters.LINE + size * 0.95
		for _, ch in line.chars do
			if ch == " " then
				at += hand.space * k
				continue
			end
			local g = glyph(ch)
			for _, stroke in if size < 15 then g.plain else g.fine do
				local n = #stroke
				if n == 2 then
					canvas:circle(at + stroke[1] * k, base - stroke[2] * k, pen * 0.6, ink)
					spent += 1
					continue
				end
				local out = letters.scratch(n)
				for j = 1, n, 2 do
					out[j] = at + stroke[j] * k
					out[j + 1] = base - stroke[j + 1] * k
				end
				canvas:path(out, pen, ink)
				spent += n / 2
			end
			at += g.adv * k
		end
	end
	return spent
end

return letters
