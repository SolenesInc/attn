--!strict
-- Hostile: Sorts a prepared million numbers in each frame
local ui = require("@rune/ui")
local tile = require("@attn/tile")

local frames = 0
local big = table.create(1000000)
for i = 1, 1000000 do big[i] = (i * 7919) % 1000003 end
tile.animate(true)

return {
	frame = function(dt: number)
		frames += 1
		table.sort(big)
		big[1], big[#big] = big[#big], big[1]
	end,
	render = function(view)
		return ui.col({ grow = 1, pad = 16, gap = 8 }, {
			ui.text("Sorts a prepared million numbers in each frame", { size = 14, weight = "semibold" }),
			ui.text(`{frames} frames started`, { size = 13, color = "text-2", tabular = true }),
		})
	end,
}
