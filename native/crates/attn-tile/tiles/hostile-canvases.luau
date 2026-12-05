--!strict
-- Hostile: spreads 60,000 rectangles a frame over 12 canvases, so no one canvas holds much.
local ui = require("@rune/ui")
local tile = require("@attn/tile")

local N = 5000
local buf = buffer.create(N * 24)
for i = 0, N - 1 do
	buffer.writef32(buf, i * 24, (i % 100) * 3)
	buffer.writef32(buf, i * 24 + 4, (i // 100) * 5)
	buffer.writef32(buf, i * 24 + 8, 2)
	buffer.writef32(buf, i * 24 + 12, 2)
	buffer.writeu32(buf, i * 24 + 20, 0x33ccffff)
end
local made = 0
tile.animate(true)

return {
	frame = function(dt: number)
		for i = 1, 12 do
			made += 1
			local cv = tile.canvas(`c{i}`)
			cv:clear()
			cv:rects(buf, N)
		end
	end,
	render = function(view)
		return ui.text(`{made} canvases drawn`, { size = 13, pad = 12 })
	end,
}
