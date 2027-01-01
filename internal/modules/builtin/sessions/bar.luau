--!strict
local ui = require("@rune/ui")
local store = require("@attn/store")
local from_attn = store.of("attn")
local attn = require("@attn/attn")

local rules = require("./rules")
local desktops = require("./desktops")

local NAMED = 3
-- attn's own: BADGE_OVERHANG in desktop_chip.rs
local BADGE_ROOM = 6
local STEPS_OF_AN_OLDER_APP = { runs = 30, desktops = 50 }
local host_steps = attn.barSteps or STEPS_OF_AN_OLDER_APP
local GATHERS, NO_DESKTOPS = host_steps.runs, host_steps.desktops
local said: string? = nil

local function run(command: string, args: any?)
	local result = attn.run(command, args)
	said = if result.outcome == "ok" then nil else result.reason
end

local function none()
	return ui.box({})
end

local turns = from_attn.list("sessions", {
	order = function(s, read)
		return if rules.band(s, read) == "turn" then { "owed", table.unpack(rules.sort(s, read, "turn")) } else nil
	end,
	row = none,
})

local queued = from_attn.list("queue", {
	order = function(entry)
		return { "owed", entry.place }
	end,
	row = none,
})

local runs = from_attn.list("sessions", {
	order = function(s, read)
		if rules.placed(s, read) ~= "run" then
			return nil
		end
		return { if rules.replaced(s) then "replaced" else "newest", s.id }
	end,
	row = none,
})

local turns_on = from_attn.list("sessions", { order = desktops.waiting_on, row = none })
local desktop_list = from_attn.list("desktops", { order = desktops.order, row = none })

local function pill()
	local read = from_attn.read
	local owed = if rules.keeps_queue(read) then rules.entries(queued:items("owed"), read) else turns:items("owed")
	local waiting, unreachable = rules.owed(owed, read)
	local names = {}
	for i = 1, math.min(NAMED, #owed) do
		table.insert(names, rules.name_of(owed[i], read))
	end
	return ui.waitingPill({ key = "sessions-bar.pill", waiting = waiting, unreachable = unreachable, names = names, more = #owed - #names })
end

local function runs_chip()
	local read = from_attn.read
	local needing, of, automations = 0, {}, 0
	for _, section in { "newest", "replaced" } do
		for _, s in runs:items(section) do
			local needs = rules.run_needs_you(s, read)
			needing += if needs then 1 else 0
			if needs or section == "newest" then
				local definition = read.value("runs", s.id, "definition") or 0
				automations += if of[definition] then 0 else 1
				of[definition] = true
			end
		end
	end
	return ui.runsChip({
		key = "sessions-bar.runs", automations = automations, runs = runs:count("newest"), needing = needing,
		keys = read.value("keys", "session.nextRun"),
	})
end

return {
	render = function()
		local read = from_attn.read
		local slotted, extras = desktop_list:items("slotted"), desktop_list:items("extras")
		local slots, others = {}, 0
		for i, d in slotted do
			slots[i] = d.slot
			others += if d.current then 0 else 1
		end
		local steps: { any } = { { at = NO_DESKTOPS, hides = { "sessions-bar.desktops" } } }
		if others > 0 and others + #extras > 1 then
			table.insert(steps, GATHERS)
		end
		local step = attn.giveWay({ holds = { slots, #extras, others, said or "" }, at = steps })
		local chips = desktops.chips({
			at = "sessions-bar.desktop", bar = true, slotted = slotted, extras = extras, crowded = step >= GATHERS, run = run,
			waiting = function(id: string)
				return turns_on:count(id)
			end,
		})
		table.insert(chips, ui.box({ w = BADGE_ROOM }))
		local parts = {
			pill(),
			ui.criticalNotice({
				key = "sessions-bar.critical", count = read.value("notifications", "critical"),
				title = read.value("notifications", "critical_title"),
			}),
			ui.screen({ key = "shelf", place = "shelf" }),
			runs_chip(),
		}
		if step < NO_DESKTOPS then
			table.insert(parts, ui.row({ key = "sessions-bar.desktops", gap = 4, align = "center", role = "group", label = "Desktops" }, chips))
		end
		if said then
			table.insert(parts, ui.words(said, { key = "sessions-bar.said", type = "small", color = "text-2" }))
		end
		table.insert(parts, none())
		return ui.row({ key = "sessions-bar", grow = 1, gap = 4, align = "center", role = "group", label = "Queue bar" }, parts)
	end,
}
