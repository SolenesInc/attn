local ui = require("@rune/ui")
local tile = require("@attn/tile")

local frames = 0
local elapsed = 0
local unanswered = 0
local beat = ui.live(1)

tile.changed:Connect(function(name, value)
	if name == "shown" then
		tile.answer("away", value.away)
	end
end)

tile.animate(true)

return {
	frame = function(dt: number)
		frames += 1
		elapsed += dt
		unanswered += dt
		if unanswered >= 2 then
			unanswered = 0
			tile.answer("frames", frames)
		end
		beat:set(1 + 0.3 * math.sin(elapsed * 6))
		return false
	end,
	render = function()
		return ui.col({ w = "full", h = "full", center = true }, {
			ui.box({ w = 48, h = 48, radius = 24, fill = "accent", scale = beat }, {}),
		})
	end,
}
