--!strict
-- Hostile: never stops asking for frames. While a window shows it that is allowed (it stays in
-- its budget); hidden, it must cost nothing (R9). It counts its frames to prove it.
local ui = require("@rune/ui")
local tile = require("@attn/tile")

local cv = tile.canvas("c")
local frames, t = 0, 0
local last = "never hidden yet"
tile.animate(true)

tile.changed:Connect(function(name: string, what: any)
	if name == "shown" then
		-- A hidden tile hears nothing, so it cannot count for itself. The count below stands still
		-- while it is away: it comes back at the frame it left on.
		last = string.format("came back after %.1f s away, at frame %d", what.away, frames)
	end
end)

return {
	frame = function(dt: number)
		frames += 1
		t += dt
		local w, h = cv:size()
		cv:clear()
		for i = 1, 2000 do
			local a = i * 0.37 + t
			cv:circle(w / 2 + math.cos(a) * (i % 211) * w / 440, h / 2 + math.sin(a * 1.3) * (i % 173) * h / 360, 2, "accent")
		end
	end,
	render = function(view)
		return ui.col({ grow = 1, w = "full", h = "full" }, {
			ui.row({ px = 14, h = 34, gap = 14, align = "center" }, {
				ui.text(`{frames} frames drawn`, { size = 13, weight = "semibold", tabular = true }),
				ui.text(last, { size = 12, color = "text-2" }),
			}),
			ui.canvas({ draw = "c", grow = 1, w = "full" }),
		})
	end,
}
