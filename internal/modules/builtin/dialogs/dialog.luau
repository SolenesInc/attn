local attn = require("@attn/attn")
local ui = require("@rune/ui")

local WIDTH = 528
local READING = 464

local function answer(button)
	return function()
		attn.run("dialog.answer", { button = button })
	end
end

local function cancel()
	attn.run("dialog.cancel")
end

local function buttons(dialog)
	local row = {}
	for _, extra in dialog.buttons do
		table.insert(
			row,
			ui.button(extra.label, { key = `button.{extra.key}`, look = extra.look, onPress = answer(extra.key) })
		)
	end
	table.insert(row, ui.spacer())
	table.insert(row, ui.button(dialog.no, { key = "cancel", autofocus = true, onPress = cancel }))
	table.insert(
		row,
		ui.button(
			dialog.yes,
			{ key = "yes", look = if dialog.danger then "danger" else "primary", onPress = answer("yes") }
		)
	)
	return row
end

return {
	render = function()
		local dialog = attn.subject()
		return ui.col({
			w = WIDTH,
			pad = 24,
			gap = 24,
			fill = "panel",
			border = "border-hover",
			borderWidth = 1,
			radius = 12,
		}, {
			ui.col({ w = "full", gap = 8, shrink = true, minH = 0, scrollY = true }, {
				ui.words(dialog.title, { key = "title", type = "heading", role = "heading", wrap = true }),
				if dialog.text
					then ui.words(dialog.text, { key = "text", color = "text-2", wrap = true, maxW = READING })
					else nil,
			}),
			ui.row({ w = "full", gap = 8 }, buttons(dialog)),
		})
	end,
}
