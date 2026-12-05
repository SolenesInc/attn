--!strict
-- Hostile: One sort of a million numbers in a frame
local ui = require("@rune/ui")
local tile = require("@attn/tile")

local frames = 0

tile.animate(true)

return {
	frame = function(dt: number)
		frames += 1
		local t = table.create(1000000)
		for i = 1, 1000000 do t[i] = (i * 7919) % 1000003 end
		table.sort(t)
	end,
	render = function(view)
		return ui.col({ grow = 1, pad = 16, gap = 8 }, {
			ui.text("One sort of a million numbers in a frame", { size = 14, weight = "semibold" }),
			ui.text(`{frames} frames started`, { size = 13, color = "text-2", tabular = true }),
		})
	end,
}
