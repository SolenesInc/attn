--!strict
local rules = require("./rules")
local trees = require("./tree")

local TURN = "turn"
local SNOOZED = "snoozed"

local GROUPS = {
	{ section = "waiting_input", label = "Waiting for input" },
	{ section = "pending_approval", label = "Pending approval" },
	{ section = "failed", label = "Failed" },
	{ section = "launching", label = "Launching" },
	{ section = "working", label = "Working" },
	{ section = "scheduled", label = "Scheduled" },
	{ section = "idle", label = "Idle" },
	{ section = "recoverable", label = "Recoverable" },
	{ section = "unknown", label = "Unknown / error" },
}
local STILL_RUNNING = { "working", "launching", "scheduled", "recoverable" }

local GROUPED: { [string]: boolean } = {}
for _, group in GROUPS do
	GROUPED[group.section] = true
end

local function placed(s, read): boolean
	if s.command_terminal or rules.unlisted(s, read) then
		return false
	end
	return read.value("placements", s.id) ~= nil
		or (s.hidden == true and rules.setting(read, "queue_mode_enabled") and rules.setting(read, "queue_show_hidden_sessions"))
end

local function queues(s, read): boolean
	if not rules.setting(read, "queue_mode_enabled") or not placed(s, read) or s.automations_queue or rules.runs_as_a_bot(s, read) then
		return false
	elseif (s.crew_member or "") ~= "" and not rules.setting(read, "queue_crew_enabled") then
		return false
	end
	local here = read.value("placements", s.id)
	local parent = here and s.parent_session_id and read.value("placements", s.parent_session_id)
	return not (parent and parent.desktop == here.desktop)
end

local function section(s, read): string?
	if read.value("queue", s.id) then
		return TURN
	elseif not placed(s, read) or (trees.open(read) and read.value("queue_tree", s.id)) then
		return nil
	end
	local queued = queues(s, read)
	if rules.snoozed(s, read) and (queued or s.chief_of_staff or not rules.setting(read, "queue_mode_enabled")) then
		return SNOOZED
	elseif queued and s.turn_owed then
		return TURN
	end
	local state = rules.shown_state(s, read)
	return if GROUPED[state] then state else "unknown"
end

local function agent(s, read): { any }?
	local is = section(s, read)
	if is == nil then
		return nil
	elseif is == TURN then
		return { is, if rules.offline(s, read) then 1 else 0, if s.priority then 0 else 1, s.turn_opened_at or "", s.id }
	elseif is == SNOOZED then
		return { is, s.turn_snoozed_until or "", s.id }
	end
	local here = read.value("placements", s.id)
	local desktop = here and read.value("desktops", here.desktop)
	return { is, if desktop then desktop.order_key else "~", s.label or "", s.id }
end

local function follows(s, read): { any }?
	return if queues(s, read) or (s.chief_of_staff and placed(s, read) and rules.setting(read, "queue_mode_enabled")) then { s.id } else nil
end

local function ask(it, read, id: string): { any }?
	if it.snoozed_until and not read.passed(it.snoozed_until) then
		return nil
	end
	local holder = it.session and read.value("sessions", it.session)
	if holder and holder.turn_owed then
		return { 0, holder.turn_opened_at or it.created_at, it.created_at, id }
	end
	return { 1, "", it.created_at, id }
end

local function wait(it, _read, id: string): { any }
	return { it.deadline, id }
end

local function entry(it): { any }
	return { it.place }
end

local function branch(it, _read, id: string): { any }?
	return if trees.hidden(id, it) then nil else { it.at }
end

return { entry = entry, branch = branch, TURN = TURN, SNOOZED = SNOOZED, GROUPS = GROUPS, STILL_RUNNING = STILL_RUNNING, agent = agent, follows = follows, ask = ask, wait = wait }
