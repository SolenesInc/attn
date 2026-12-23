--!strict
-- Hostile: One pattern match that backtracks
local ui = require("@rune/ui")
local attn = require("@attn/attn")

local frames = 0

attn.everyFrame(true)

return {
	frame = function(dt: number)
		frames += 1
		local s = string.rep("a", 4000)
		string.find(s, ".-.-.-.-.-.-b")
	end,
	render = function()
		return ui.col({ grow = 1, pad = 16, gap = 8 }, {
			ui.text("One pattern match that backtracks", { size = 14, weight = "semibold" }),
			ui.text(`{frames} frames started`, { size = 13, color = "text-2", tabular = true }),
		})
	end,
}
