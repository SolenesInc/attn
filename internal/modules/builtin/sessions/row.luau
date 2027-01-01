--!strict
local ui = require("@rune/ui")
local rules = require("./rules")
local trees = require("./tree")

local PREFIX = { turn = "queue-turn", working = "queue-settled", snoozed = "queue-snoozed", run = "queue-run" }
local SPOKEN = { waiting_input = "waiting input", pending_approval = "pending approval" }

local function add(list: { any }, item: any)
	if item then
		table.insert(list, item)
	end
end

local function says(s, read): string
	return if rules.offline(s, read) then "offline" else rules.harness(s, read) .. " · " .. (SPOKEN[rules.state(s)] or rules.state(s))
end

local function run_of(s)
	local automation = s.automation
	if automation == nil then
		return nil
	end
	local pr = automation.pull_request
	local said = { "Automation: " .. automation.definition_name }
	add(said, automation.superseded and "Superseded session")
	add(said, pr and pr.repository .. "#" .. pr.number)
	add(said, pr and pr.title ~= "" and pr.title)
	return { definition = automation.definition_name, number = pr and pr.number, label = table.concat(said, " · ") }
end

local function slot(s, read): string?
	local here = read.value("placements", s.id)
	local desktop = here and read.value("desktops", here.desktop)
	return here and (if desktop and desktop.slot > 0 then tostring(desktop.slot) else "·")
end

local function trailing(s, read, band: string?): string?
	if band == "turn" then
		local since = rules.since(s, read)
		return since and rules.age(read.since(since))
	end
	return if band == "snoozed" and s.turn_snoozed_until then read.timeLabel(s.turn_snoozed_until) else nil
end

local function settling(s, read)
	local is = rules.settling(s, read)
	return is and (if is == "held" then { held = true } else { firesAt = s.auto_settle_fires_at })
end

local function agent(s, read, at, does, tree: any?)
	local band = rules.band(s, read)
	local can, away = rules.controls(s, read, band), rules.offline(s, read)
	return ui.agentRow({
		key = (PREFIX[band or "working"] or "queue-settled") .. "." .. s.id, id = s.id, name = rules.name_of(s, read), harness = s.agent, state = rules.state(s), offline = away,
		says = says(s, read), help = rules.harness(s, read), priority = s.priority, asks = rules.asks(s, read),
		slot = band ~= "run" and slot(s, read) or nil, trailing = trailing(s, read, band), strong = band == "turn" and rules.keeps_queue(read), subtitle = if tree and tree.from then "from " .. tree.from else nil, tree = tree, run = band == "run" and run_of(s) or nil,
		on = if band == "turn" then "well" else nil, inView = rules.active(s, read), atCursor = at.selected,
		tint = if away then "error" else nil,
		settling = settling(s, read), chain = read.value("chains", s.id), settle = can.settle, snooze = can.snooze, unsnooze = can.unsnooze,
		onSettle = function()
			does.settle(s)
		end,
		onSnooze = function(event)
			does.snooze(s, event.anchor)
		end,
		onUnsnooze = function()
			does.unsnooze(s)
		end,
		onActions = function(event)
			does.actions(s, event.anchor)
		end,
		onAsk = function()
			does.ask(s)
		end,
	})
end

local function ask(id: string, entry, read, at)
	return ui.listRow({
		key = "queue-ask." .. id, title = entry.title, strong = true, label = "Open " .. entry.title,
		lead = { icon = "asks" }, on = "well", atCursor = at.selected,
	}, { ui.words(rules.age(read.since(entry.since)), { type = "mono", color = "dimmed" }) })
end

-- A thin line for agents that wait for nothing, above one that waits.
local function above(id: string, entry, read, at, tree)
	return ui.listRow({
		key = "queue-above." .. id, title = entry.name, label = trees.said(entry), thin = true, expanded = entry.open,
		on = "well", inView = trees.on_screen(id, entry, read), atCursor = at.selected, tree = tree,
	}, { ui.words(entry.said, { type = "small", color = "dimmed" }) })
end

return { above = above, says = says, agent = agent, ask = ask }
