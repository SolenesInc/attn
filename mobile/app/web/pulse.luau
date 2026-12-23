local ui = require("@rune/ui")
local attn = require("@attn/attn")
local store = require("@attn/store")

local frames = 0
local elapsed = 0
local unsaid = 0
local shown = 0
local beat = ui.live(1)

attn.everyFrame(true)

return {
	reappear = function(away: number)
		shown += 1
		store.put("shown", { times = shown, away = away })
	end,
	frame = function(dt: number)
		frames += 1
		elapsed += dt
		unsaid += dt
		if unsaid >= 2 then
			unsaid = 0
			store.put("frames", frames)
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
