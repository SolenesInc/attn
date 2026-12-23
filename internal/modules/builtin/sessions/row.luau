--!strict
local ui = require("@rune/ui")
local rules = require("./rules")

local PREFIX = { turn = "queue-turn", working = "queue-settled", snoozed = "queue-snoozed", run = "queue-run" }
local INK = { working = "working", waiting_input = "waiting", pending_approval = "approval", idle = "idle", recoverable = "idle", launching = "text-3" }
local SPOKEN = { waiting_input = "waiting input", pending_approval = "pending approval" }
local MARKS = { search = true, diamond = true, code = true, arrow = true, list = true, bug = true, spark = true, circle = true, layers = true }
local BUILTIN_MARK = { pathfinder = "search", builder = "code", reviewer = "list", orchestrator = "spark", prototyper = "layers" }

local function add(list: { any }, item: any)
	if item then
		table.insert(list, item)
	end
end

local function wash(ink: string, amount: number, radius: number)
	return ui.box({ fill = ink, opacity = amount, radius = radius, pin = { left = 0, right = 0, top = 0, bottom = 0 } })
end

local function says(s, read): string
	return if rules.offline(s, read) then "offline" else rules.harness(s, read) .. " · " .. (SPOKEN[s.state] or s.state)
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

local function role_mark(role, color: string)
	if role == nil then
		return ui.icon("role-chain", { size = "small", color = color })
	end
	local named = (role.icon or "") ~= "" and role.icon or BUILTIN_MARK[role.builtin or ""]
	return if named and MARKS[named] then ui.icon("role-" .. named, { size = "small", color = color })
		else ui.text(string.upper(string.sub(role.name, 1, 1)), { size = 11, weight = "semibold", color = color })
end

local function slot(s, read): string?
	local here = read.value("placements", s.id)
	local desktop = here and read.value("desktops", here.desktop)
	return here and (if desktop and desktop.slot > 0 then tostring(desktop.slot) else "·")
end

local function trailing(s, read, band: string?): string?
	if band == "turn" then
		return s.turn_opened_at and rules.age(read.since(s.turn_opened_at))
	end
	return if band == "snoozed" and s.turn_snoozed_until then read.timeLabel(s.turn_snoozed_until) else nil
end

local function settling(s, read)
	local is = rules.settling(s, read)
	return is and (if is == "held" then { held = true } else { firesAt = s.auto_settle_fires_at })
end

local function key_in(band: string?, id: string): string
	return (PREFIX[band or "working"] or "queue-settled") .. "." .. id
end

local function key_of(s, read): string
	return key_in(rules.band(s, read), s.id)
end

local function agent(s, read, at, does)
	local band = rules.band(s, read)
	local key = key_in(band, s.id)
	local can, away = rules.controls(s, read, band), rules.offline(s, read)
	local peeked, chain = does.peeked(s.id), read.value("chains", s.id)
	return ui.agentRow({
		key = key, id = s.id, name = rules.name_of(s, read), harness = s.agent, state = s.state, offline = away,
		says = says(s, read), help = rules.harness(s, read), priority = s.priority, asks = rules.asks(s, read),
		slot = band ~= "run" and slot(s, read) or nil, trailing = trailing(s, read, band), run = band == "run" and run_of(s) or nil,
		on = if band == "turn" then "well" else nil, inView = rules.active(s, read), atCursor = at.selected,
		ring = peeked and peeked.opened, tint = if peeked and peeked.picked then "accent" elseif away then "error" else nil,
		settling = settling(s, read), chain = chain, settle = can.settle, snooze = can.snooze, unsnooze = can.unsnooze,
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
		onChain = function()
			does.chain(s, key)
		end,
		onChainHover = if chain then function(event)
			does.peek(s, key, event.entered)
		end else nil,
	})
end

return { INK = INK, SPOKEN = SPOKEN, says = says, key_of = key_of, agent = agent, wash = wash, role_mark = role_mark }
