--!strict
-- Paint: strokes drawn with the pointer on two stacked canvases. "paper" holds the finished
-- strokes and is redrawn only when one is added or taken back; "ink" holds the stroke under the
-- pointer, so a pointer move costs that one stroke.
local ui = require("@rune/ui")
local tile = require("@attn/tile")

type Stroke = { points: { number }, width: number, color: string }

local paper, ink = tile.canvas("paper"), tile.canvas("ink")
local strokes: { Stroke } = {}
local undone: { Stroke } = {}
local live: Stroke? = nil
local COLORS = { "text", "accent", "success", "warning", "error" }
local color, width = 2, 4

local function redraw()
	paper:clear()
	for _, s in strokes do
		if #s.points >= 4 then
			paper:path(s.points, s.width, s.color)
		else
			paper:circle(s.points[1], s.points[2], s.width / 2, s.color)
		end
	end
end

local function onDrag(e: any)
	if e.phase == "down" then
		live = { points = { e.x, e.y }, width = width, color = COLORS[color] }
	elseif live then
		local p = live.points
		-- Skip a move of less than a point: it adds a segment nobody can see.
		if math.abs(e.x - p[#p - 1]) + math.abs(e.y - p[#p]) >= 1 then
			table.insert(p, e.x)
			table.insert(p, e.y)
		end
		if e.phase == "up" then
			table.insert(strokes, live)
			undone = {}
			live = nil
			redraw()
		end
	end
	ink:clear()
	if live then
		if #live.points >= 4 then
			ink:path(live.points, live.width, live.color)
		else
			ink:circle(live.points[1], live.points[2], live.width / 2, live.color)
		end
	end
end

local function undo()
	local s = table.remove(strokes)
	if s then
		table.insert(undone, s)
		redraw()
	end
end

local function redo()
	local s = table.remove(undone)
	if s then
		table.insert(strokes, s)
		redraw()
	end
end

local function clear()
	strokes, undone = {}, {}
	redraw()
end

local function onKey(e: any)
	if e.name == "z" and e.shift then redo()
	elseif e.name == "z" then undo()
	elseif e.name == "c" then clear()
	elseif e.name == "[" then width = math.max(1, width - 1)
	elseif e.name == "]" then width = math.min(24, width + 1)
	elseif tonumber(e.name) and COLORS[tonumber(e.name) :: number] then color = tonumber(e.name) :: number
	end
end

local function swatch(i: number)
	return ui.box({
		key = "ink-" .. i, w = 20, h = 20, radius = 10, fill = COLORS[i], cursor = "pointer",
		border = if i == color then "focus" else "border-subtle",
		onPress = function() color = i end,
	})
end

return {
	render = function(view)
		local swatches = {}
		for i = 1, #COLORS do
			table.insert(swatches, swatch(i))
		end
		return ui.keys({
			keys = { { "z", "undo" }, { "Z", "redo" }, { "c", "clear" }, { "[", "thinner" }, { "]", "thicker" }, { "1", "colours 1 to 5" }, { "2", "" }, { "3", "" }, { "4", "" }, { "5", "" } },
			onKey = onKey, autofocus = true,
		}, {
			ui.col({ grow = 1, w = "full", h = "full" }, {
				ui.row({ px = 14, h = 40, gap = 10, align = "center" }, {
					ui.row({ gap = 6, align = "center" }, swatches),
					ui.text(`{width} pt`, { size = 12, color = "text-2", tabular = true }),
					ui.spacer(),
					ui.text(`{#strokes} strokes`, { size = 12, color = "text-3", tabular = true }),
					ui.button({ label = "Undo", disabled = #strokes == 0, onPress = undo }),
					ui.button({ label = "Redo", disabled = #undone == 0, onPress = redo }),
					ui.button({ label = "Clear", look = "quiet", disabled = #strokes == 0, onPress = clear }),
				}),
				ui.text("Drag to draw · Z undo · Shift+Z redo · C clear · [ ] width · 1–5 colour", { size = 13, color = "text-2", px = 14, pb = 8 }),
				ui.drag({ onDrag = onDrag, grow = 1, w = "full" }, {
					ui.box({ grow = 1, w = "full", h = "full", fill = "panel", cursor = "crosshair" }, {
						ui.canvas({ draw = "paper", w = "full", h = "full" }),
						ui.canvas({ draw = "ink", pin = { left = 0, top = 0, right = 0, bottom = 0 } }),
					}),
				}),
			}),
		})
	end,
}
