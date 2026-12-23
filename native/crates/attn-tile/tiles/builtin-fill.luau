--!strict
-- Hostile: Fills a 60 MB buffer in each frame
local ui = require("@rune/ui")
local attn = require("@attn/attn")

local frames = 0
local big = buffer.create(60 * 1024 * 1024)
attn.everyFrame(true)

return {
	frame = function(dt: number)
		frames += 1
		buffer.fill(big, 0, frames % 255)
	end,
	render = function()
		return ui.col({ grow = 1, pad = 16, gap = 8 }, {
			ui.text("Fills a 60 MB buffer in each frame", { size = 14, weight = "semibold" }),
			ui.text(`{frames} frames started`, { size = 13, color = "text-2", tabular = true }),
		})
	end,
}
