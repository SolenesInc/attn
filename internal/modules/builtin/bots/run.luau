--!strict
local ui = require("@rune/ui")
local store = require("@attn/store")
local from_attn = store.of("attn")
local attn = require("@attn/attn")

local subject = attn.subject() or {}

local function open_run()
	attn.run("agent.open", { id = subject.session, beside = from_attn.read.value("bots", subject.bot, "session_id") })
end

return {
	render = function()
		local open = subject.session and from_attn.read.value("sessions", subject.session, "id")
		return ui.row({ key = "run", gap = 8, align = "start" }, {
			ui.row({ h = 18, center = true }, { ui.text("×", { size = 18, color = "error" }) }),
			ui.rich({
				{ text = subject.name, bold = true, color = "text" },
				" · " .. string.sub(subject.at, 12, 16) .. "  " .. subject.line,
			}, { key = "run.line", size = 13, color = "text-2", wrap = true, shrink = true, minW = 0 }),
			if open
				then ui.row({
					key = "run.open",
					role = "button",
					label = "Open run",
					onPress = open_run,
				}, { ui.text("Open run", { size = 13, color = "accent", noWrap = true }) })
				else nil,
		})
	end,
}
