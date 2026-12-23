--!strict
-- Hostile: the frame callback loops forever and catches every error that would stop it.
local ui = require("@rune/ui")
local attn = require("@attn/attn")

local frames = 0
attn.everyFrame(true)

return {
	frame = function(dt: number)
		frames += 1
		while true do
			pcall(function()
				while true do end
			end)
		end
	end,
	render = function()
		return ui.col({ grow = 1, pad = 16, gap = 8 }, {
			ui.text("A frame callback that catches the watchdog", { size = 14, weight = "semibold" }),
			ui.text(`{frames} frames started`, { size = 13, color = "text-2", tabular = true }),
		})
	end,
}
