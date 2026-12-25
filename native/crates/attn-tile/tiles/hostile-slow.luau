--!strict
-- Hostile: each frame runs five million steps before it draws.
local ui = require("@rune/ui")
local attn = require("@attn/attn")

local frames = 0
attn.everyFrame(true)

return {
	frame = function(dt: number)
		local x = 0
		for i = 1, 5000000 do x += i % 7 end
		frames += 1
	end,
	render = function()
		return ui.col({ grow = 1, pad = 16, gap = 8 }, {
			ui.text("A frame callback that runs five million steps", { size = 14, weight = "semibold" }),
			ui.text(`{frames} frames finished`, { size = 13, color = "text-2", tabular = true }),
		})
	end,
}
