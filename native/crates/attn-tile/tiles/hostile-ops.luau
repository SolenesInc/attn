--!strict
-- Hostile: 1,000,000 drawing operations in one frame, in batch calls of 10,000 (so the time
-- budget alone would not catch it: each call is one host function).
local ui = require("@rune/ui")
local tile = require("@attn/tile")

local cv = tile.canvas("c")
local N = 10000
local buf = buffer.create(N * 24)
for i = 0, N - 1 do
	buffer.writef32(buf, i * 24, (i % 1000))
	buffer.writef32(buf, i * 24 + 4, (i // 1000))
	buffer.writef32(buf, i * 24 + 8, 1)
	buffer.writef32(buf, i * 24 + 12, 1)
	buffer.writeu32(buf, i * 24 + 20, 0x33ccffff)
end
local frames = 0
tile.animate(true)

return {
	frame = function(dt: number)
		frames += 1
		cv:clear()
		for _ = 1, 100 do
			cv:rects(buf, N)
		end
	end,
	render = function(view)
		return ui.col({ grow = 1, w = "full", h = "full" }, {
			ui.text(`1,000,000 rectangles a frame; {frames} frames started`, { size = 13, pad = 12 }),
			ui.canvas({ draw = "c", grow = 1, w = "full" }),
		})
	end,
}
