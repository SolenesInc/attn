--!strict
-- The Sessions order rule as the timing child measured it, reading the whole of settings for
-- every item, so that a change to one setting runs every order function again (case 2). Each
-- section has a head, drawn again whenever the list moves.
local ui = require("@rune/ui")
local kept = require("@attn/kept")

local DOT = {
	working = "accent",
	waiting_input = "attention",
	needs_approval = "attention",
	idle = "text-3",
	launching = "text-2",
}

local function order(s, read)
	local settings = read.value("attn", "settings")
	if s.command_terminal or s.automations_queue then
		return nil
	end
	local here = read.item("attn.placements", s.id)
	if not here and not (s.hidden and settings.queue_mode_enabled and settings.queue_show_hidden_sessions) then
		return nil
	end
	if s.crew_member and not settings.queue_crew_enabled then
		return { "crew", s.crew_member, s.id }
	end
	if s.parent_session_id and here then
		local parent = read.item("attn.placements", s.parent_session_id)
		if parent and parent.desktop == here.desktop then
			return nil
		end
	end
	if s.turn_snoozed_until and not read.passed(s.turn_snoozed_until) then
		return { "snoozed", s.turn_snoozed_until, s.id }
	end
	if s.turn_owed then
		local machine = read.item("attn.machines", s.host or "local")
		local offline = machine ~= nil and machine.reachable == false
		return { "turns", if offline then 1 else 0, if s.priority then 0 else 1, s.turn_opened_at or "", s.id }
	end
	local desktop = here and read.item("attn.desktops", here.desktop)
	return { "settled", if desktop then desktop.order_key else "~", if here then here.order else 0, s.id }
end

local function age(seconds: number): string
	if seconds < 60 then
		return "now"
	elseif seconds < 3600 then
		return math.floor(seconds / 60) .. "m"
	elseif seconds < 86400 then
		return math.floor(seconds / 3600) .. "h"
	end
	return math.floor(seconds / 86400) .. "d"
end

local function row(s, read)
	local here = read.item("attn.placements", s.id)
	local desktop = here and read.item("attn.desktops", here.desktop)
	local asks = read.item("attn.asks", s.id)
	local machine = read.item("attn.machines", s.host or "local")
	local offline = machine ~= nil and machine.reachable == false
	local snoozed = s.turn_snoozed_until and not read.passed(s.turn_snoozed_until)
	local name = if s.label ~= "" then s.label else (s.title or s.agent)
	local parts = {
		ui.box({ w = 8, h = 8, radius = 4, fill = DOT[s.state] or "text-3" }),
		ui.text(name, { size = 13, grow = 1, truncate = true, weight = if s.turn_owed then "semibold" else nil }),
	}
	if s.delegation_role then
		table.insert(parts, ui.text(s.delegation_role.name, { size = 11, color = "text-3" }))
	end
	if s.priority then
		table.insert(parts, ui.text("!", { size = 11, color = "attention", weight = "bold" }))
	end
	if asks and asks.open > 0 then
		table.insert(parts, ui.text(tostring(asks.open), { size = 11, tabular = true, color = "attention" }))
	end
	if desktop then
		table.insert(parts, ui.text(tostring(desktop.slot), { size = 11, tabular = true, color = "text-3" }))
	end
	if snoozed then
		table.insert(parts, ui.text(string.sub(s.turn_snoozed_until, 12, 16), { size = 11, tabular = true, color = "text-3" }))
	elseif s.turn_owed and s.turn_opened_at then
		table.insert(parts, ui.text(age(read.since(s.turn_opened_at)), { size = 11, tabular = true, color = "text-3" }))
	end
	return ui.row({ key = s.id, h = 28, px = 8, gap = 6, align = "center", radius = 6, fill = if s.priority then "selected" else nil, opacity = if offline then 0.5 else 1 }, parts)
end

local HEADS = { crew = "Crew", snoozed = "Snoozed", turns = "Waiting", settled = "Working" }

local sessions
local function head(section: string)
	return ui.row({ key = section, h = 28, px = 8, gap = 6, align = "center", role = "button", label = HEADS[section] or section }, {
		ui.text(HEADS[section] or section, { size = 12, weight = "semibold", color = "text-2", grow = 1 }),
		ui.text(tostring(sessions:count(section)), { size = 11, tabular = true, color = "text-3" }),
	})
end

sessions = kept.list("attn.sessions", { order = order, row = row, head = head })

return {
	render = function()
		return ui.col({ grow = 1 }, {
			ui.text(sessions:count("turns") .. " waiting", { size = 12, color = "text-2" }),
			ui.list({ key = "queue", from = sessions }),
		})
	end,
}
