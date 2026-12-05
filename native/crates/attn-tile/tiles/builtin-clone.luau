--!strict
-- Hostile: Clones a table of two million numbers in each frame
local ui = require("@rune/ui")
local tile = require("@attn/tile")

local frames = 0
local big = table.create(2000000, 1)
tile.animate(true)

return {
	frame = function(dt: number)
		frames += 1
		local c = table.clone(big)
		frames += #c % 2
	end,
	render = function(view)
		return ui.col({ grow = 1, pad = 16, gap = 8 }, {
			ui.text("Clones a table of two million numbers in each frame", { size = 14, weight = "semibold" }),
			ui.text(`{frames} frames started`, { size = 13, color = "text-2", tabular = true }),
		})
	end,
}
