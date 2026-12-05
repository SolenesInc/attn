local ui = require("@rune/ui")
local tile = require("@attn/tile")

return function()
	return ui.col({ gap = 8 }, { ui.text(#tile.value("cards") .. " cards") })
end
