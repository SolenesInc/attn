--!strict
-- Hostile: the render builds 200,000 nodes (1,000 rows of 200 boxes).
local ui = require("@rune/ui")

return {
	render = function(view)
		local rows = {}
		for r = 1, 1000 do
			local cells = {}
			for c = 1, 199 do
				cells[c] = ui.box({ w = 2, h = 2, fill = "accent" })
			end
			rows[r] = ui.row({ gap = 1 }, cells)
		end
		return ui.col({ grow = 1, gap = 1 }, rows)
	end,
}
