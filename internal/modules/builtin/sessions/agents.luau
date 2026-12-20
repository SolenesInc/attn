--!strict
local DOT = {
	working = "working",
	waiting_input = "waiting",
	needs_approval = "approval",
	pending_approval = "approval",
	idle = "idle",
	launching = "text-2",
}

local function setting(read, name: string): boolean
	return read.value("attn", "settings", name) == "true"
end

local function snoozed(s, read): boolean
	return s.turn_snoozed_until ~= nil and not read.passed(s.turn_snoozed_until)
end

local function offline(s, read): boolean
	local machine = read.item("attn.machines", s.host or "local")
	return machine ~= nil and machine.reachable == false
end

local function order(s, read)
	if s.command_terminal or s.automations_queue then
		return nil
	end
	local here = read.item("attn.placements", s.id)
	if not here and not (s.hidden and setting(read, "queue_mode_enabled") and setting(read, "queue_show_hidden_sessions")) then
		return nil
	end
	if s.crew_member and s.crew_member ~= "" and not setting(read, "queue_crew_enabled") then
		return nil
	end
	if s.parent_session_id and here then
		local parent = read.item("attn.placements", s.parent_session_id)
		if parent and parent.desktop == here.desktop then
			return nil
		end
	end
	if snoozed(s, read) then
		return { "snoozed", s.turn_snoozed_until, s.id }
	end
	if s.turn_owed then
		return { "owed", if offline(s, read) then 1 else 0, if s.priority then 0 else 1, s.turn_opened_at or "", s.id }
	end
	local desktop = here and read.item("attn.desktops", here.desktop)
	return { "settled", if desktop then desktop.order_key else "~", if here then here.order else 0, s.id }
end

local function name_of(s): string
	if s.label and s.label ~= "" then
		return s.label
	end
	return s.title or s.agent or s.id
end

local function round(n: number, by: number): number
	return math.floor((n + math.floor(by / 2)) / by)
end

local function age(seconds: number): string
	if seconds < 60 then
		return "now"
	end
	local minutes = round(seconds, 60)
	if minutes < 60 then
		return minutes .. "m"
	end
	local hours = round(minutes, 60)
	if hours < 24 then
		return hours .. "h"
	end
	return round(hours, 24) .. "d"
end

return {
	DOT = DOT,
	age = age,
	setting = setting,
	snoozed = snoozed,
	offline = offline,
	order = order,
	name_of = name_of,
}
