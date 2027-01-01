--!strict
local ROLES = {
	{ key = "crew", label = "Crew" },
	{ key = "orchestrators", label = "Orchestrators" },
	{ key = "builders", label = "Builders" },
	{ key = "pathfinders", label = "Pathfinders" },
	{ key = "prototypers", label = "Prototypers" },
	{ key = "other-roles", label = "Other roles" },
	{ key = "sessions", label = "Sessions" },
}
local BUILTIN_ROLE = { orchestrator = "orchestrators", builder = "builders", pathfinder = "pathfinders", prototyper = "prototypers" }
local LIVE = { launching = true, working = true, scheduled = true, recoverable = true }

local function setting(read, name: string): boolean
	return read.value("settings", name) == "true"
end

local function offline(s, read): boolean
	local machine = read.value("machines", s.host or "local")
	return machine ~= nil and machine.reachable == false
end

local function snoozed(s, read): boolean
	return s.turn_snoozed_until ~= nil and not read.passed(s.turn_snoozed_until)
end

local function crew(s): boolean
	return (s.crew_member or "") ~= ""
end

local function bots_on(read): boolean
	return setting(read, "bots_enabled") and setting(read, "chat_agents_enabled") and setting(read, "modules_enabled")
end

local function unlisted(s, read): boolean
	return (s.routine ~= nil or s.worker_of ~= nil) and bots_on(read)
end

local function runs_as_a_bot(s, read): boolean
	return ((s.bot or "") ~= "" and bots_on(read)) or unlisted(s, read)
end

local function active(s, read): boolean
	local shown = read.value("shown", s.id)
	return shown ~= nil and shown.active == true
end

local function asks(s, read): number
	local open = read.value("open_asks", s.id)
	return if open then open.open else 0
end

local function state(s): string
	return if s.failure and (s.state == "idle" or s.state == "waiting_input") then "failed" else s.state
end

local function needs_you(s, read): boolean
	local is = state(s)
	return is == "waiting_input" or is == "pending_approval" or is == "failed" or asks(s, read) > 0
end

-- An idle bot that brought the user a question waits.
local function shown_state(s, read): string
	local is = state(s)
	local bot = if s.bot and is == "idle" and bots_on(read) then read.value("bots", s.bot) else nil
	return if bot and (bot.open_asks or 0) > 0 then "waiting_input" else is
end

local function replaced(s): boolean
	return s.automation ~= nil and s.automation.superseded == true
end

-- With Queue v2, attn keeps the queue: each agent and each ask with no agent left that needs the person.
local function keeps_queue(read): boolean
	return setting(read, "queue_v2_enabled") and setting(read, "queue_mode_enabled") and read.value("app", "name") ~= nil
end

local function placed(s, read): string?
	if read.value("queue", s.id) then
		return "turn"
	end
	local here = read.value("placements", s.id)
	if s.command_terminal or runs_as_a_bot(s, read) or not (here or (s.hidden and setting(read, "queue_mode_enabled") and setting(read, "queue_show_hidden_sessions"))) then
		return nil
	end
	local resting = snoozed(s, read)
	if crew(s) and not setting(read, "queue_crew_enabled") then
		return if s.automations_queue then nil elseif resting then "snoozed" else "working"
	end
	local parent = here and s.parent_session_id and read.value("placements", s.parent_session_id)
	if parent and parent.desktop == here.desktop then
		return nil
	elseif s.automations_queue then
		return "run"
	end
	return if resting then "snoozed" elseif s.turn_owed then "turn" else "working"
end

local function band(s, read): string?
	local is = placed(s, read)
	return if is == "run" and replaced(s) then nil else is
end

local function run_needs_you(s, read): boolean
	return s.turn_owed == true and not snoozed(s, read) and not offline(s, read)
end

local function run_phase(s, read): number
	if run_needs_you(s, read) or (not snoozed(s, read) and asks(s, read) > 0) then
		return 0
	end
	return if LIVE[s.state] or (offline(s, read) and s.turn_owed) then 1 elseif active(s, read) then 2 else 3
end

local function sort(s, read, is: string?): { any }
	if is == "turn" then
		local entry = read.value("queue", s.id)
		if entry then
			return { 0, entry.place }
		end
		return { 0, if offline(s, read) then 1 else 0, if s.priority then 0 else 1, s.turn_opened_at or "", s.id }
	elseif is == "snoozed" then
		return { 2, s.turn_snoozed_until or "", s.id }
	elseif is == "run" then
		local phase = run_phase(s, read)
		local newest_first = string.gsub(s.state_since or "", "%d", function(digit)
			return tostring(9 - tonumber(digit))
		end)
		return { phase, if phase == 0 then s.turn_opened_at or "~" elseif phase == 3 then newest_first else "", s.id }
	end
	local here = read.value("placements", s.id)
	local desktop = here and read.value("desktops", here.desktop)
	return { 1, if desktop then desktop.order_key else "~", if here then here.order else 0, s.id }
end

local function finished(s, read): boolean
	return run_phase(s, read) == 3
end

local function role(s): string
	if crew(s) or s.chief_of_staff then
		return "crew"
	end
	local delegated = s.delegation_role
	return if delegated == nil then "sessions" else BUILTIN_ROLE[delegated.builtin or ""] or "other-roles"
end

local function harness(s, read): string
	local known = read.value("harnesses", s.agent)
	return if known then known.name else (string.gsub(s.agent, "^%l", string.upper))
end

local function name_of(s, read): string
	if (s.label or "") ~= "" then
		return s.label
	elseif (s.title or "") ~= "" then
		return s.title
	end
	return if read then harness(s, read) else s.agent or s.id
end

local function round(n: number, by: number): number
	return math.floor((n + math.floor(by / 2)) / by)
end

local function age(seconds: number): string
	local minutes = round(seconds, 60)
	local hours = round(minutes, 60)
	return if seconds < 60 then "now" elseif minutes < 60 then minutes .. "m" elseif hours < 24 then hours .. "h" else round(hours, 24) .. "d"
end

local function controls(s, read, is: string?)
	local acts = not offline(s, read) and not snoozed(s, read)
	local queued = setting(read, "queue_mode_enabled") and not s.command_terminal and not runs_as_a_bot(s, read) and not s.automations_queue and (not crew(s) or setting(read, "queue_crew_enabled"))
	local settles = s.turn_owed == true or (s.attention ~= nil and s.attention.verdict == "finished")
	return {
		unsnooze = is == "snoozed" and not offline(s, read),
		snooze = (is == "turn" or is == "working") and acts and queued,
		settle = (is == "turn" or is == "run") and acts and settles and (queued or s.automations_queue == true),
	}
end

local function settling(s, read): string?
	if read.value("shown", s.id) then
		return nil
	elseif (s.auto_settle_fires_at or "") ~= "" then
		return if offline(s, read) then "held" else "counting"
	end
	return if s.auto_settle_held then "held" else nil
end

local function chief(read): string?
	for member, it in read.value("crew") or {} do
		if it.chief then
			return member
		end
	end
	return nil
end

local function member_of(s, read): string?
	return if crew(s) then s.crew_member elseif s.chief_of_staff then chief(read) else nil
end

local function bell(s, read)
	local set = s.push_bell
	return if set and not (set["until"] and read.passed(set["until"])) then set else nil
end

-- The agents of the queue's entries, and for an ask with no agent left its words as a name.
local function entries(queue: { any }, read): { any }
	local named = {}
	for _, entry in queue do
		table.insert(named, entry.session and read.value("sessions", entry.session) or { label = entry.title })
	end
	return named
end

local function since(s, read): string?
	local entry = read.value("queue", s.id)
	return if entry then entry.since else s.turn_opened_at
end

local function owed(turns: { any }, read): (number, number)
	local waiting, unreachable = 0, 0
	for _, s in turns do
		if s.id and offline(s, read) then
			unreachable += 1
		else
			waiting += 1
		end
	end
	return waiting, unreachable
end

return {
	ROLES = ROLES, setting = setting, bots_on = bots_on, unlisted = unlisted, runs_as_a_bot = runs_as_a_bot, offline = offline, snoozed = snoozed, active = active, asks = asks, shown_state = shown_state,
	state = state, needs_you = needs_you, replaced = replaced, placed = placed, band = band, sort = sort, finished = finished, run_needs_you = run_needs_you, role = role,
	harness = harness, name_of = name_of, age = age, controls = controls, settling = settling, chief = chief,
	member_of = member_of, bell = bell, owed = owed, keeps_queue = keeps_queue, entries = entries, since = since,
}
