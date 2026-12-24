local ui = require("@rune/ui")
local store = require("@attn/store")
local notes = {}
local typed = ""

return {
	render = function()
		local rows = {}
		for i, note in notes do
			rows[i] = ui.text(`{i}. {note}`, { key = "note" .. i })
		end
		return ui.col({ gap = 8, p = 12 }, {
			ui.text("Release notes"),
			ui.col({ gap = 4 }, rows),
			ui.field({
				key = "add",
				placeholder = "Add a note",
				clears = true,
				onChange = function(e)
					typed = e.text
					store.put("typed", typed)
				end,
				onSubmit = function(e)
					table.insert(notes, e.text)
					store.put("notes", table.concat(notes, " | "))
				end,
			}),
			ui.text(`Typed: {typed}`),
			ui.field({ key = "long", lines = 3, placeholder = "Several lines" }),
			ui.button({ key = "clear", label = "Clear the notes", onPress = function()
				notes = {}
			end }),
		})
	end,
}
