--!strict
-- Hostile: keeps more state every frame. Tile state outlives the script's VM, so the memory
-- limit alone would not catch it.
local ui = require("@rune/ui")
local tile = require("@attn/tile")

local kept = 0
tile.animate(true)

return {
	frame = function(dt: number)
		for _ = 1, 1000 do
			kept += 1
			tile.setState(`k{kept}`, "abcdefghabcdefghabcdefghabcdefgh")
		end
	end,
	render = function(view)
		return ui.text(`{kept} keys kept`, { size = 13, pad = 12 })
	end,
}
