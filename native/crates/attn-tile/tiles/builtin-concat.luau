--!strict
-- Hostile: One table.concat of a million strings
local ui = require("@rune/ui")
local attn = require("@attn/attn")

local frames = 0
local parts = table.create(1000000, "abcdefghij")
attn.everyFrame(true)

return {
	frame = function(dt: number)
		frames += 1
		table.concat(parts, ",")
	end,
	render = function()
		return ui.col({ grow = 1, pad = 16, gap = 8 }, {
			ui.text("One table.concat of a million strings", { size = 14, weight = "semibold" }),
			ui.text(`{frames} frames started`, { size = 13, color = "text-2", tabular = true }),
		})
	end,
}
