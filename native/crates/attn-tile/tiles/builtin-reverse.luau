--!strict
-- Hostile: Reverses a 30 MB string in each frame
local ui = require("@rune/ui")
local tile = require("@attn/tile")

local frames = 0
local big = string.rep("x", 30 * 1024 * 1024)
tile.animate(true)

return {
	frame = function(dt: number)
		frames += 1
		local r = string.reverse(big)
		frames += #r % 2
	end,
	render = function(view)
		return ui.col({ grow = 1, pad = 16, gap = 8 }, {
			ui.text("Reverses a 30 MB string in each frame", { size = 14, weight = "semibold" }),
			ui.text(`{frames} frames started`, { size = 13, color = "text-2", tabular = true }),
		})
	end,
}
