--!strict
local ui = require("@rune/ui")
local attn = require("@attn/attn")

local subject = attn.subject() or {}

return {
	render = function()
		return ui.col({
			key = "question",
			px = 12,
			py = 10,
			radius = 10,
			fill = "elevated",
			border = "border-subtle",
		}, {
			ui.ask({ key = "question.ask", ask = subject.ask }),
		})
	end,
}
