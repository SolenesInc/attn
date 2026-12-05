--!strict
-- Hostile: each frame burns 50 ms of CPU before it draws.
local ui = require("@rune/ui")
local tile = require("@attn/tile")

local frames = 0
tile.animate(true)

return {
	frame = function(dt: number)
		local start = os.clock()
		local x = 0
		while os.clock() - start < 0.050 do
			for i = 1, 1000 do x += i % 7 end
		end
		frames += 1
	end,
	render = function(view)
		return ui.col({ grow = 1, pad = 16, gap = 8 }, {
			ui.text("A frame callback that takes 50 ms", { size = 14, weight = "semibold" }),
			ui.text(`{frames} frames finished`, { size = 13, color = "text-2", tabular = true }),
		})
	end,
}
