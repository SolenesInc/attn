--!strict
local ui = require("@rune/ui")
local store = require("@attn/store")
local from_attn = store.of("attn")
local attn = require("@attn/attn")

local subject = attn.subject() or {}
local clock = string.sub(subject.at or "", 12, 16)

local unfolded = false
local starting = false
local refused: string? = nil

local function cross()
	return ui.row({ h = 18, center = true }, { ui.text("×", { size = 18, color = "error" }) })
end

local function line(said: string)
	return ui.rich({
		{ text = subject.name, bold = true, color = "text" },
		" · " .. clock,
		{ text = said, color = "error" },
	}, { key = "run.line", size = 13, color = "text-2", wrap = true, shrink = true, minW = 0 })
end

local function open_run()
	attn.run("agent.open", { id = subject.session, beside = from_attn.read.value("bots", subject.bot, "session_id") })
end

local function run_now()
	starting, refused = true, nil
	local answer = attn.run("routine.run", { routine = subject.routine })
	starting = false
	if answer.outcome ~= "ok" then
		refused = answer.reason or "attn could not run this routine."
	end
end

local function not_started()
	return ui.col({ key = "run", gap = 8 }, {
		ui.row({
			key = "run.fold",
			role = "button",
			label = subject.name .. ", " .. clock .. ", did not start",
			expanded = unfolded,
			focusable = true,
			gap = 8,
			align = "center",
			onPress = function()
				unfolded = not unfolded
			end,
		}, {
			cross(),
			line(" · did not start"),
			ui.spacer(),
			ui.icon("chevron-down", { size = "small", color = "muted", rotate = if unfolded then 0 else -90 }),
		}),
		if unfolded
			then ui.col({ key = "run.why", gap = 8, pl = 20 }, {
				ui.errorBox(subject.error, { key = "run.error" }),
				ui.row({}, {
					ui.button({ key = "run.again", label = "Run now", disabled = starting, onPress = run_now }),
				}),
				if refused then ui.refusal(refused, { key = "run.refused" }) else nil,
			})
			else nil,
	})
end

local function failed()
	local open = subject.session and from_attn.read.value("sessions", subject.session, "id")
	return ui.row({ key = "run", gap = 8, align = "start" }, {
		cross(),
		line("  " .. subject.line),
		if open
			then ui.row({
				key = "run.open",
				role = "button",
				label = "Open run",
				onPress = open_run,
			}, { ui.text("Open run", { size = 13, color = "accent", noWrap = true }) })
			else nil,
	})
end

return {
	render = if subject.not_started then not_started else failed,
}
