--!strict
-- Hostile: One huge string in a frame
local ui = require("@rune/ui")
local attn = require("@attn/attn")

local frames = 0

attn.everyFrame(true)

return {
	frame = function(dt: number)
		frames += 1
		local s = string.rep("x", 200000000)
		frames += #s % 2
	end,
	render = function()
		return ui.col({ grow = 1, pad = 16, gap = 8 }, {
			ui.text("One huge string in a frame", { size = 14, weight = "semibold" }),
			ui.text(`{frames} frames started`, { size = 13, color = "text-2", tabular = true }),
		})
	end,
}
