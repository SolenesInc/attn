--!strict
local ui = require("@rune/ui")
local store = require("@attn/store")
local from_attn = store.of("attn")
local attn = require("@attn/attn")

local rules = require("./rules")
local groups = require("./groups")
local row = require("./row")
local desktops = require("./desktops")
local trees = require("./tree")

local UNMATCHED = "~ "
local ROLE_ICON = {
	crew = "crew-sun", orchestrators = "role-spark", builders = "role-code", pathfinders = "role-search",
	prototypers = "role-layers", ["other-roles"] = "role-list", sessions = "agent",
}

local HERE = attn.drawing()
local said: string? = nil

local function plural(n: number, one: string, many: string): string
	return n .. " " .. (if n == 1 then one else many)
end

local OPEN = "agent.open"
local menu: any, renaming: any = nil, nil

local function base_section(section: string): string
	return if string.sub(section, 1, #UNMATCHED) == UNMATCHED then string.sub(section, #UNMATCHED + 1) else section
end

local function on_desktop(read): boolean
	return read.value("app", "name") ~= nil
end

local function add(list: { any }, item: any)
	if item then
		table.insert(list, item)
	end
end

local function later(from: string, seconds: number): string
	local y, m, d, hh, mm, ss = string.match(from, "^(%d+)-(%d+)-(%d+)T(%d+):(%d+):(%d+)")
	local at = os.time({ year = tonumber(y), month = tonumber(m), day = tonumber(d), hour = tonumber(hh), min = tonumber(mm), sec = tonumber(ss) })
	return os.date("!%Y-%m-%dT%H:%M:%SZ", at + seconds)
end

local function view(...: string)
	return store.read.value(...)
end

local function keys_of(action: string): string?
	return from_attn.read.value("keys", action)
end

local function says(does: string, keys: string?): string
	return if keys then does .. " (" .. keys .. ")" else does
end

local function heard(result, done: string?)
	said = if result.outcome == "ok" then done else (result.reason or "attn did not answer")
end

local function run(command: string, args: any?)
	heard(attn.run(command, args), nil)
end

local function on(command: string, s, done: string?)
	heard(attn.run(command, { id = s.id }), if done then done .. " " .. rules.name_of(s, from_attn.read) else nil)
end

local function keep(name: string, key: string, value: any?)
	said = nil
	if value == nil then
		store.remove(name, key)
	else
		store.put(name, key, value)
	end
end

local function is_open(list: string): boolean
	return view("lists", list) == true
end

local function toggle(list: string)
	keep("lists", list, if is_open(list) then nil else true)
end

local function chosen_roles(): any?
	return store.read.value("view", "roles")
end

local function holds(text: string?, typed: string): boolean
	return text ~= nil and string.find(string.lower(text), typed, 1, true) ~= nil
end

local function matches(s, read, typed: string): boolean
	return holds(rules.name_of(s, read), typed)
		or holds(s.seed_id, typed)
		or (s.seed_id ~= nil and holds(read.value("seeds", s.seed_id, "step_slug"), typed))
end

local function section_for(s, read, group: string): string?
	if groups.holds_agents(group) then
		local typed = store.read.value("filter", "text")
		if typed ~= nil and not matches(s, read, string.lower(typed)) then
			return nil
		end
	end
	local roles = chosen_roles()
	if group == groups.RUNS or group == groups.FINISHED or not roles or roles[rules.role(s)] then
		return group
	end
	return UNMATCHED .. group
end

-- Whether one of the agents of a row of the tree has a role that the person chose.
local function branch_chosen(key: string, entry, read): boolean
	local roles = chosen_roles()
	if not roles then
		return true
	end
	local function chosen(id: string): boolean
		local s = read.value("queue", id) and read.value("sessions", id)
		return s ~= nil and roles[rules.role(s)] == true
	end
	if chosen(key) then
		return true
	end
	for _, id in entry.below do
		if chosen(id) then
			return true
		end
	end
	return false
end

-- Whether the tree shows the agent above one that waits, so that no other list does.
local function stands_above(s, read): boolean
	local entry = trees.open(read) and read.value("queue_tree", s.id)
	if not entry or entry.waits then
		return false
	end
	local roles = chosen_roles()
	return branch_chosen(s.id, entry, read) or not (roles and roles[rules.role(s)])
end

local function open_agent(id: string)
	run(OPEN, { id = id })
end

local function open_menu(kind: string, s, anchor: string)
	menu = { kind = kind, s = s, anchor = anchor, opened = attn.now() }
end

local function trimmed(text: string): string
	return (string.gsub(text, "^%s*(.-)%s*$", "%1"))
end

local function open_oldest_ask(s)
	local oldest: any = nil
	for id, ask in from_attn.read.value("asks") or {} do
		if ask.session == s.id and (oldest == nil or ask.created_at < oldest.at) then
			oldest = { id = id, at = ask.created_at }
		end
	end
	run("asks.show", { id = oldest and oldest.id })
end

local does = {
	open = function(s)
		open_agent(s.id)
	end,
	settle = function(s)
		on("session.settle", s, "Settled")
	end,
	unsnooze = function(s)
		on("session.unsnooze", s, "Unsnoozed")
	end,
	snooze = function(s, anchor: string)
		open_menu("snooze", s, anchor)
	end,
	actions = function(s, anchor: string)
		open_menu("session", s, anchor)
	end,
	ask = open_oldest_ask,
}

local head: (string) -> any
local agents = from_attn.list("sessions", {
	order = function(s, read)
		local band = rules.band(s, read)
		local group = groups.of(s, read, band)
		local section = group and not stands_above(s, read) and section_for(s, read, group)
		return if section then { section, table.unpack(rules.sort(s, read, band)) } else nil
	end,
	row = function(s, read, at)
		if not on_desktop(read) then
			local name = rules.name_of(s, read)
			return ui.listRow({
				key = s.id, title = name, label = "Open " .. name, atCursor = at.selected,
				lead = { dot = rules.state(s), offline = rules.offline(s, read) },
			})
		end
		return row.agent(s, read, at, does)
	end,
	head = function(section)
		if not on_desktop(from_attn.read) then
			return ui.box({})
		end
		local gap = groups.holds_agents(base_section(section)) and ui.gap("section")
		return ui.col({}, { gap or ui.box({}), head(section) })
	end,
})

local ASK = "ask"
local queued = from_attn.list("queue", {
	order = function(entry, read)
		local section = if chosen_roles() then UNMATCHED .. groups.TURN else groups.TURN
		if entry.session then
			local s = read.value("sessions", entry.session)
			section = s and section_for(s, read, groups.TURN)
		end
		return if section then { section, entry.place } else nil
	end,
	row = function(entry, read, at)
		local s = entry.session and read.value("sessions", entry.session)
		return if s then row.agent(s, read, at, does) else row.ask(at.key, entry, read, at)
	end,
	head = function(section)
		return head(section)
	end,
})

local branches: any
branches = from_attn.list("queue_tree", {
	order = function(entry, read, key)
		return if trees.hidden(key, entry) then nil else { if branch_chosen(key, entry, read) then groups.TURN else UNMATCHED .. groups.TURN, entry.at }
	end,
	row = function(entry, read, at)
		local section = if branch_chosen(at.key, entry, read) then groups.TURN else UNMATCHED .. groups.TURN
		local stands = trees.stands(at.key, branches, section, read)
		local queue_entry = read.value("queue", at.key)
		local s = queue_entry and queue_entry.session and read.value("sessions", at.key)
		if s then
			return row.agent(s, read, at, does, stands)
		elseif queue_entry then
			return row.ask(at.key, queue_entry, read, at)
		end
		return row.above(at.key, entry, read, at, stands)
	end,
	head = function(section)
		return head(section)
	end,
})

local function turns()
	return if rules.keeps_queue(from_attn.read) then queued else agents
end

local function shown_turns()
	return if trees.open(from_attn.read) then branches else turns()
end

local function none()
	return ui.box({})
end

local asks_left = from_attn.list("queue", {
	order = function(entry)
		return if entry.session then nil else { ASK, entry.place }
	end,
	row = none,
})

local tally = from_attn.list("sessions", {
	order = function(s, read)
		local band = rules.band(s, read)
		if band == "turn" and rules.offline(s, read) then
			band = "away"
		elseif stands_above(s, read) then
			band = if band then "above" else nil
		end
		return if band == "turn" or band == "away" or band == "above" or band == "working" or band == "snoozed" then { band .. " " .. rules.role(s) } else nil
	end,
	row = none,
})

local turns_on = from_attn.list("sessions", { order = desktops.waiting_on, row = none })

local crew_sessions = from_attn.list("sessions", {
	order = function(s, read)
		return if rules.member_of(s, read) or s.chief_of_staff then { "crew", s.id } else nil
	end,
	row = none,
})

local function role_state()
	local raw = chosen_roles()
	local by_role, present, total, matched = {}, {}, asks_left:count(ASK), 0
	for _, role in rules.ROLES do
		local turn = tally:count("turn " .. role.key) + tally:count("away " .. role.key)
		local work, rest = tally:count("working " .. role.key), tally:count("snoozed " .. role.key)
		local count = turn + work + rest + tally:count("above " .. role.key)
		by_role[role.key] = count
		total += count
		if count > 0 then
			table.insert(present, role)
			if raw and raw[role.key] then
				matched += 1
			end
		end
	end
	local active: any = nil
	if raw and #present > 1 and matched > 0 and matched < #present then
		active = {}
		for _, role in present do
			if raw[role.key] then
				active[role.key] = true
			end
		end
	end
	local prefix = if raw and matched == 0 then UNMATCHED else ""
	local working, snoozed = 0, 0
	for _, role in rules.ROLES do
		if not active or active[role.key] then
			working += tally:count("working " .. role.key)
			snoozed += tally:count("snoozed " .. role.key)
		end
	end
	return by_role, present, total, active, prefix, working, snoozed
end

local bots = from_attn.list("bots", {
	order = function(b)
		return { "bots", b.index }
	end,
	row = function(b, read, at)
		local s = read.value("sessions", b.session_id)
		return ui.botRow({
			key = "sidebar.bot." .. b.id, name = b.name, subtitle = b.last_line or b.description,
			state = if s then rules.state(s) else "idle", running = b.running, asks = b.open_asks,
			lastLineAt = if b.last_line then b.last_line_at else nil, unread = b.unread,
			inView = s ~= nil and rules.active(s, read), atCursor = at.selected,
		})
	end,
})

local desktop_list = from_attn.list("desktops", { order = desktops.order, row = none })

local function waiting_head()
	local _, _, _, roles, prefix = role_state()
	local first = nil
	local listed = if roles then turns():items(prefix .. groups.TURN) else {}
	if rules.keeps_queue(from_attn.read) then
		listed = rules.entries(listed, from_attn.read)
	end
	for _, s in listed do
		first = first or (not rules.offline(s, from_attn.read) and s or nil)
	end
	local waiting, unreachable = if roles then 0 else asks_left:count(ASK), 0
	for _, role in rules.ROLES do
		if not roles or roles[role.key] then
			waiting += tally:count("turn " .. role.key)
			unreachable += tally:count("away " .. role.key)
		end
	end
	local keys = if first then nil else keys_of("session.jumpToWaiting")
	local words, label = {}, {}
	if waiting > 0 then
		table.insert(words, { text = waiting, type = "heading", color = "warning" })
		table.insert(words, { text = "waiting", type = "name" })
		table.insert(label, waiting .. " waiting")
	end
	if unreachable > 0 then
		add(words, waiting > 0 and { text = "·", type = "name", color = "text-3" })
		table.insert(words, { text = unreachable .. " unreachable", type = "name", color = "text-3" })
		table.insert(label, unreachable .. " unreachable")
	end
	if #words == 0 then
		table.insert(words, { text = "Nothing owed", type = "body", color = "text-3" })
	end
	local fold: any = nil
	if rules.keeps_queue(from_attn.read) and trees.grows(branches, from_attn.read) then
		local folded = not trees.open(from_attn.read)
		fold = { key = "fold", words = if folded then "Expand" else "Fold", label = if folded then "Show waiting agents as a tree" else "Show only waiting agents" }
	end
	return ui.head({
		key = "queue.waiting-head", name = words, label = if #label > 0 then table.concat(label, " · ") else "Nothing owed",
		on = if #label > 0 then "well" else nil, keys = keys, disabled = waiting == 0,
		action = fold,
		onAction = function()
			run("queue.fold")
		end,
		description = says(if first then "Open the oldest turn listed" else "Open the oldest turn", keys),
		onPress = function()
			if first then
				return open_agent(first.id)
			end
			run("session.jumpToWaiting")
		end,
	})
end

local function automations_head()
	local needing = 0
	for _, s in agents:items(groups.RUNS) do
		needing += if rules.run_needs_you(s, from_attn.read) then 1 else 0
	end
	local waiting = needing > 0 and ui.pill({
		key = "queue.runs.needing", tone = "warning", dot = true, text = needing .. " waiting", label = needing .. " waiting — open next",
		help = says("Open the oldest automation turn waiting for you", keys_of("session.nextRun")),
		onPress = function()
			run("session.nextRun")
		end,
	})
	return ui.head({
		key = "queue.runs", name = "Automations", section = true, heading = true,
		help = "Runs of automations that stay out of the queue, and the agents they delegate to",
		action = { key = "all", words = "all", label = "Open Automations" },
		onAction = function()
			run("automations.toggle")
		end,
	}, { waiting or nil })
end

function head(section: string)
	local base = base_section(section)
	if base == groups.TURN then
		return waiting_head()
	elseif base == groups.RUNS then
		return automations_head()
	elseif base == groups.FINISHED then
		local words = plural(agents:count(section), "finished run", "finished runs")
		return ui.foldRow({
			key = "sidebar.automations.finished", label = words, open = is_open("finished"),
			onPress = function()
				toggle("finished")
			end,
		})
	end
	local folded = view("view", "folded") or {}
	return groups.head(base, agents:count(section), not folded[groups.key(base)], function()
		local now = table.clone(folded)
		now[groups.key(base)] = if now[groups.key(base)] then nil else true
		keep("view", "folded", if next(now) then now else nil)
	end)
end

local function open_key(event)
	local entry = from_attn.read.value("queue", event.key)
	if entry and not entry.session then
		return run("asks.show", { id = event.key })
	end
	open_agent(event.key)
end

local function open_branch(event)
	local entry = from_attn.read.value("queue_tree", event.key)
	if entry and entry.run then
		attn.focus("queue.turns/" .. entry.line)
		return run("queue.run", { id = entry.run })
	end
	open_key(event)
end

local function critical(): any
	local count = from_attn.read.value("notifications", "critical") or 0
	if count == 0 then
		return nil
	end
	local title = from_attn.read.value("notifications", "critical_title") or "Critical notification"
	local many = count > 1 and count or nil
	return ui.listRow({
		key = "sidebar.critical", title = title, lead = { dot = "error" }, tint = "error", value = many,
		label = (if many then many .. " unread critical notifications, newest: " else "1 unread critical notification: ") .. title .. ". Open notifications.",
		onPress = function()
			run("notifications.toggle")
		end,
	}, { many and ui.words(many, { type = "mono", color = "error" }) or nil })
end

local function home_row()
	local here, keys = from_attn.read.value("app", "home_open") == true, keys_of("session.goToDashboard")
	return ui.column({ key = "sidebar.home.column" }, {
		ui.listRow({
			key = "sidebar.home", title = "Home", lead = { icon = "home" }, quiet = true, keys = keys, description = keys,
			current = here, value = if here then "current" else nil,
			onPress = function()
				run("session.goToDashboard")
			end,
		}),
	})
end

local SETS_UP = { unconfigured = true, configuring = true, starting = true }

local function setup_pill(key: string, m)
	return ui.crewPill({
		key = key, kind = "setup", member = m.id, name = m.name, chief = true, phase = m.phase, busy = m.busy, harness = m.harness,
		onPress = function()
			run("chief.setup")
		end,
	})
end

local function active_pill(key: string, name: string, s, m: any?)
	local read = from_attn.read
	return ui.crewPill({
		key = key, kind = "active", member = m and m.id, id = s.id, name = name, chief = m and m.chief, harness = s.agent, state = rules.state(s),
		offline = rules.offline(s, read), says = row.says(s, read), help = rules.harness(s, read), asks = rules.asks(s, read),
		closing = m and m.phase == "closing", current = rules.active(s, read),
		onPress = function()
			open_agent(s.id)
		end,
		onActions = function(event)
			open_menu("session", s, event.anchor)
		end,
		onAsk = function()
			open_oldest_ask(s)
		end,
	})
end

local function resting_pill(key: string, m)
	local name = if m.name ~= "" then m.name else string.upper(string.sub(m.id, 1, 1)) .. string.sub(m.id, 2)
	return ui.crewPill({
		key = key, kind = "resting", member = m.id, name = name, chief = m.chief,
		onStart = function()
			run("crew.start", { member = m.id })
		end,
		onActions = function(event)
			menu = { kind = "member", member = m.id, name = name, anchor = event.anchor }
		end,
	})
end

local function bots_section(): any
	local read = from_attn.read
	if not rules.bots_on(read) then
		return nil
	end
	local making, any_bots = read.value("bot_maker", "open") == true, bots:count("bots") > 0
	return ui.col({ key = "sidebar.bots.section" }, {
		ui.head({
			key = "sidebar.rule.bots", name = "Bots", section = true, heading = true,
			control = { key = "add", glyph = "+", label = "Make a bot", tone = if any_bots then nil else "accent", selected = making },
			onControl = function()
				run(if making then "bot.cancel" else "bot.new")
			end,
		}),
		making and HERE == "sidebar" and ui.nameCard({
			key = "sidebar.bots", label = "Bot name", placeholder = "Name", action = "Make", returnFocus = "sidebar.rule.bots.add",
			error = read.value("bot_maker", "error"), busy = read.value("bot_maker", "busy") == true,
			onSubmit = function(event)
				attn.run("bot.new", { name = event.text })
			end,
			onCancel = function()
				run("bot.cancel")
			end,
		}) or nil,
		any_bots and ui.list({
			key = "sidebar.bots.list", label = "Bots", from = bots, scrollY = false, rowHeight = 55,
			onOpen = function(event)
				local bot = read.value("bots", event.key)
				if bot then
					open_agent(bot.session_id)
				end
			end,
		}) or nil,
	})
end

local function crew_section(): any
	local read = from_attn.read
	local roster, pills, covered = {}, {}, {}
	for _, m in read.value("crew") or {} do
		table.insert(roster, m)
	end
	table.sort(roster, function(a, b)
		return if a.chief ~= b.chief then a.chief else a.id < b.id
	end)
	local live = {}
	for _, s in crew_sessions:items() do
		live[rules.member_of(s, read) or ""] = live[rules.member_of(s, read) or ""] or s
	end
	for _, m in roster do
		local s = (m.session and read.value("sessions", m.session)) or live[m.id]
		local key = "sidebar.crew." .. m.id
		if s then
			covered[s.id] = true
		end
		if m.chief and SETS_UP[m.phase] then
			table.insert(pills, setup_pill(key, m))
		elseif s then
			table.insert(pills, active_pill(key, if m.name ~= "" then m.name else rules.name_of(s, read), s, m))
		else
			table.insert(pills, resting_pill(key, m))
		end
	end
	for _, s in crew_sessions:items() do
		if not covered[s.id] then
			table.insert(pills, active_pill("sidebar.crew.session." .. s.id, s.crew_member_name or rules.name_of(s, read), s, nil))
		end
	end
	if #pills == 0 then
		return nil
	end
	return ui.col({ key = "sidebar.crew.section" }, {
		ui.head({
			key = "sidebar.rule.crew", name = "Crew", section = true, heading = true,
			action = { key = "manage", words = "manage", label = "Manage crew" },
			onAction = function()
				run("crew.manage")
			end,
		}),
		ui.pillStrip({ key = "sidebar.crew", label = "Crew" }, pills),
	})
end

local function role_chips(by_role, present, total: number, roles: any?): any
	if #present <= 1 then
		return nil
	end
	local function chip(key: string, said: string, lit: boolean, face: { icon: string?, text: string? }, press)
		return ui.pill({ key = key, label = said, help = said, look = if lit then "current" else "quiet", icon = face.icon, text = face.text, onPress = press })
	end
	local chips = {
		chip("queue.chip.all", "All " .. total, roles == nil, { text = "All" }, function()
			keep("view", "roles", nil)
		end),
	}
	for _, role in present do
		local lit = roles ~= nil and roles[role.key] ~= nil
		table.insert(chips, chip("queue.chip." .. role.key, role.label .. " " .. by_role[role.key], lit, { icon = ROLE_ICON[role.key] }, function()
			local chosen, all = {}, true
			for _, other in present do
				if (other.key == role.key) ~= (roles ~= nil and roles[other.key] ~= nil) then
					chosen[other.key] = true
				else
					all = false
				end
			end
			keep("view", "roles", if all or next(chosen) == nil then nil else chosen)
		end))
	end
	return ui.pillStrip({ key = "queue.chips", label = "Filter by role" }, chips)
end

local searches_on_the_way = 0

local function keep_search(text: string?)
	searches_on_the_way += 1
	keep("filter", "text", if text == "" then nil else text)
	searches_on_the_way -= 1
end

local function kept_search(): string
	return view("filter", "text") or ""
end

local function field_differs(): boolean
	return searches_on_the_way == 0 and attn.text("queue.filter.field") ~= kept_search()
end

local function show_kept_search()
	if field_differs() then
		task.defer(function()
			if field_differs() then
				attn.setText("queue.filter.field", kept_search())
			end
		end)
	end
end

local function toggle_agent_list()
	if is_open("agents") then
		attn.setText("queue.filter.field", "")
		toggle("agents")
		keep_search(nil)
	else
		attn.focus("queue.filter.field")
		toggle("agents")
	end
end

local function agents_toggle(working: number, snoozed: number, more_open: boolean)
	local more, summary, keys = working + snoozed, {}, keys_of("sidebar.agentList")
	add(summary, working > 0 and working .. " working")
	add(summary, snoozed > 0 and snoozed .. " snoozed")
	local counts = not more_open and #summary > 0
		and ui.words(table.concat(summary, " · "), { key = "queue.agents-counts", type = "small", color = "text-3", shrink = true, truncate = true, minW = 0 })
	return ui.head({
		key = "queue.agents-toggle", section = true, open = more_open, keys = keys, description = says("Show every agent in this profile", keys),
		name = if more == 0 then "No more agents" else more .. " more", label = if more == 0 then "No more agents" else plural(more, "more agent", "more agents"),
		onPress = toggle_agent_list,
	}, { counts or nil })
end

local function step_back()
	if kept_search() == "" then
		return keep("lists", "agents", nil)
	end
	attn.setText("queue.filter.field", "")
	attn.focus("queue.filter.field")
	keep_search(nil)
end

local function queue_key(turn_section: string)
	return function(event)
		if event.name ~= "Escape" then
			return attn.focus(if turns():count(turn_section) > 0 then "queue.turns" else "queue.groups")
		end
		step_back()
	end
end

local function filter_field(turn_section: string)
	show_kept_search()
	return ui.row({ key = "queue.filter", h = 32, mt = 4, align = "center" }, {
		ui.field({
			key = "queue.filter.field", look = "search", label = "Filter agents", placeholder = "filter agents", keys = { "Down", "Escape" },
			onChange = function(event)
				keep_search(event.text)
			end,
			onKey = queue_key(turn_section),
		}),
	})
end

local function word_char(text: string): boolean
	return utf8.len(text) == 1 and (text:byte() >= 128 or text:match("^%w") ~= nil)
end

local function queue_part(queue, turn_section: string, more_open: boolean)
	if not more_open then
		return ui.col({ key = "sidebar.queue", role = "list", label = "Queue" }, queue)
	end
	return ui.keys({
		key = "sidebar.queue",
		keys = { { "Down", "go to the agents" }, { "Escape", "clear the filter or close the list" } },
		onKey = queue_key(turn_section),
		onText = function(event)
			if event.paste or not word_char(event.text) then
				return
			end
			attn.appendText("queue.filter.field", event.text)
			attn.focus("queue.filter.field")
			keep_search(attn.text("queue.filter.field"))
		end,
	}, { ui.col({ role = "list", label = "Queue" }, queue) })
end

local function desktop_strip()
	local here = ""
	for _, d in from_attn.read.value("desktops") or {} do
		here = if d.current then d.name else here
	end
	return ui.chipStrip({
		key = "queue.strip", name = here, label = "Desktops",
		action = { key = "overview", words = "overview", label = "Desktop overview", keys = keys_of("desktop.overview") },
		onAction = function()
			run("desktop.overview")
		end,
	}, desktops.chips({
		at = "queue.desktop", slotted = desktop_list:items("slotted"), extras = desktop_list:items("extras"), run = run,
		waiting = function(id: string)
			return turns_on:count(id)
		end,
	}))
end

-- attn's own: session_menu.rs at 216, crew.rs at 200
local WIDE_MENU, MEMBER_MENU = 216, 200

local function popup(key: string, width: number?, label: string, title: string?, items, pick)
	return ui.menu({
		key = key, anchor = menu.anchor, open = true, width = width, label = label, title = title, items = items,
		onPick = function(event)
			local picked = menu
			menu = nil
			pick(event.key, picked)
		end,
		onDismiss = function()
			menu = nil
		end,
	})
end

local function session_menu()
	local s, read = menu.s, from_attn.read
	local name, member = rules.name_of(s, read), rules.member_of(s, read)
	local chief = member ~= nil and member == rules.chief(read)
	local bell = rules.bell(s, read)
	local items = {}
	add(items, chief and { key = "route", label = "Harness and model…" })
	if member then
		table.insert(items, { key = "member-details", label = if chief then "Edit charter" else "Member details", icon = "chief" })
		table.insert(items, { separator = true })
	end
	table.insert(items, { key = "priority", label = if s.priority then "Unmark priority" else "Mark priority", icon = "flag" })
	table.insert(items, { key = "rename", label = "Rename session", icon = "pencil" })
	add(items, read.value("placements", s.id) and { key = "move", label = "Move to desktop…", icon = "overview" })
	if bell or next(read.value("phones") or {}) ~= nil then
		local level = bell and ({ all = "All", attention = "Attention" })[bell.level] or "Muted"
		table.insert(items, { key = "phones", label = "Phone notifications…", icon = if bell and bell.level == "none" then nil else "bell", glyph = "\u{f1f6}", detail = bell and (if bell["until"] then level .. " · " .. read.timeLabel(bell["until"]) else level) })
	end
	table.insert(items, { separator = true })
	table.insert(items, { key = "reload", label = "Reload session", glyph = "↻" })
	local crewed = member and read.value("crew", member)
	add(items, member and { key = "ask-close", label = "Ask " .. (if crewed and crewed.name ~= "" then crewed.name else name) .. " to close", icon = "moon" })
	add(items, not s.chief_of_staff and { key = "close", label = "Close session", glyph = "×" })
	return popup("session.menu", nil, "Actions for " .. name, nil, items, function(key: string, picked)
		if key == "route" then
			run("chief.setup")
		elseif key == "member-details" then
			run("crew.details", { member = member })
		elseif key == "priority" then
			run("session.priority", { id = s.id, on = not s.priority })
		elseif key == "rename" then
			renaming = { s = s, anchor = picked.anchor, was = s.label or "", text = s.label or "" }
			attn.setText("session.rename.field", renaming.text)
			attn.focus("session.rename.field")
		elseif key == "move" then
			run("desktop.moveTo", { id = s.id })
		elseif key == "phones" then
			open_menu("phones", s, picked.anchor)
		elseif key == "ask-close" then
			run("crew.close", { member = member })
		else
			on(if key == "reload" then "session.reload" else "session.close", s, nil)
		end
	end)
end

local function phones_menu()
	local s, read = menu.s, from_attn.read
	local bell = rules.bell(s, read)
	local soon = { ["mute-1h"] = later(menu.opened, 3600), ["mute-4h"] = later(menu.opened, 14400) }
	local function active(level: string): string?
		return bell and bell.level == level and (if bell["until"] then read.timeLabel(bell["until"]) else "Active") or nil
	end
	local items = {
		{ key = "all", label = "All", detail = active("all") },
		{ key = "attention", label = "Attention only", detail = active("attention") },
		{ key = "mute-1h", label = "Mute 1h", detail = read.timeLabel(soon["mute-1h"]) },
		{ key = "mute-4h", label = "Mute 4h", detail = read.timeLabel(soon["mute-4h"]) },
		{ key = "mute", label = "Mute", detail = active("none") },
		{ separator = true },
	}
	if bell then
		table.insert(items, { key = "reset", label = "Reset" })
		table.insert(items, { separator = true })
	end
	table.insert(items, { key = "back", label = "Back" })
	local levels = { all = "all", attention = "attention", ["mute-1h"] = "none", ["mute-4h"] = "none", mute = "none", reset = "default" }
	return popup("session.menu.phones", WIDE_MENU, "Phone notifications for " .. rules.name_of(s, read), string.upper("Phone notifications"), items, function(key: string, picked)
		if levels[key] then
			run("session.phoneNotifications", { id = s.id, level = levels[key], ["until"] = soon[key] })
		else
			open_menu("session", s, picked.anchor)
		end
	end)
end

local function snooze_menu()
	local s, waits = menu.s, menu.kind == "wait"
	return ui.snoozeMenu({
		key = "snooze.menu", anchor = menu.anchor, open = true, name = rules.name_of(s, from_attn.read), wait = waits,
		onPick = function(event)
			menu = nil
			run(if waits then "session.wait" else "session.snooze", { id = s.id, ["until"] = event["until"] })
		end,
		onWait = function()
			open_menu("wait", s, menu.anchor)
		end,
		onDismiss = function()
			menu = nil
		end,
	})
end

local function member_menu()
	local m, name = from_attn.read.value("crew", menu.member) or {}, menu.name
	local items = {}
	add(items, m.chief and { key = "route", label = "Harness and model…" })
	table.insert(items, { key = "details", label = if m.chief then "Edit charter" else "Member details", icon = "chief" })
	add(items, m.chief and m.harness and { key = "start", label = "Start " .. name })
	local member = menu.member
	return popup("crew-member-menu", MEMBER_MENU, "Actions for " .. name, m.launch_desktop, items, function(key: string)
		run(if key == "route" then "chief.setup" elseif key == "details" then "crew.details" else "crew.start", { member = member })
	end)
end

local function save_name()
	local it = renaming
	if it.saving then
		return
	end
	local name = trimmed(it.text)
	if name == trimmed(it.was) then
		renaming = nil
	elseif name == "" and it.s.agent ~= "shell" then
		it.refused = "An agent name cannot be empty; only shell terminals have automatic titles"
	else
		it.saving = true
		local result = attn.run("session.rename", { id = it.s.id, name = name })
		it.saving = false
		if result.outcome ~= "ok" then
			it.refused = result.reason or "The daemon did not answer; the name was not saved"
		elseif renaming == it then
			renaming = nil
		end
	end
end

local function rename_popover()
	local it = renaming
	local function cancel()
		renaming = nil
	end
	return ui.popover({
		key = "session.rename", anchor = it.anchor, open = true, align = "end", gap = 4, title = "Rename session", returnFocus = true,
		actions = { { key = "cancel", label = "Cancel", disabled = it.saving }, { key = "save", label = "Save", look = "primary", disabled = it.saving } },
		onAction = function(event)
			if event.key == "save" then
				return save_name()
			end
			cancel()
		end,
		onDismiss = cancel,
	}, {
		ui.field({
			key = "session.rename.field", label = "Rename session", failed = it.refused ~= nil,
			onChange = function(event)
				it.text = event.text
			end,
			onSubmit = function(event)
				it.text = event.text
				save_name()
			end,
		}),
		it.refused and ui.refusal(it.refused, { key = "session.rename.refused" }) or nil,
	})
end

local MENUS = { session = session_menu, phones = phones_menu, member = member_menu, snooze = snooze_menu, wait = snooze_menu }

local function let_go_of_gone()
	local read = from_attn.read
	local of = menu and menu.s and read.value("sessions", menu.s.id)
	if menu and menu.s and (not of or ((menu.kind == "snooze" or menu.kind == "wait") and rules.offline(of, read))) then
		menu = nil
	end
	if renaming and not read.value("sessions", renaming.s.id) then
		renaming = nil
	end
end

local function held_agent_sections(prefix: string): ({ string }, { string })
	local matching = {}
	for _, section in agents:sections() do
		local is_unmatched = string.sub(section, 1, #UNMATCHED) == UNMATCHED
		if (prefix == UNMATCHED) == is_unmatched then
			table.insert(matching, base_section(section))
		end
	end
	local base_held = groups.of_agents(matching)
	if prefix == "" then
		return base_held, base_held
	end
	local prefixed = {}
	for _, section in base_held do
		table.insert(prefixed, prefix .. section)
	end
	return prefixed, base_held
end

local function list(key: string, sections: { string }, folded: { string }?, from: any?)
	return ui.list({ key = key, from = from or agents, sections = sections, folded = folded, scrollY = false, rowHeight = 32, onOpen = if from == branches then open_branch else open_key })
end

return {
	action = function(id: string)
		if id == "sidebar.agentList" then
			toggle_agent_list()
		end
	end,
	render = function()
		local by_role, present, total, active, prefix, working, snoozed = role_state()
		local turn_section = prefix .. groups.TURN
		if not on_desktop(from_attn.read) then
			local waiting, held, more = agents:count(turn_section), held_agent_sections(prefix), 0
			for _, section in held do
				more += agents:count(section)
			end
			local more_open = is_open("agents")
			local header = { ui.text(waiting .. " waiting", { key = "waiting-head", size = 13, weight = "semibold", color = if waiting > 0 then "warning" else "text-2", grow = 1 }) }
			if more > 0 then
				table.insert(header, ui.row({
					key = "more-toggle", h = 24, px = 6, gap = 4, align = "center", radius = 6, hover = "hover", role = "button",
					label = if more_open then "Hide " .. plural(more, "more agent", "more agents") else plural(more, "more agent", "more agents"),
					onPress = function()
						toggle("agents")
					end,
				}, { ui.text(more .. " more", { size = 12, color = "text-3" }) }))
			end
			local sections = { turn_section }
			if more_open then
				for _, section in held do
					table.insert(sections, section)
				end
			end
			local children = { ui.row({ px = 10, pb = 6, align = "center" }, header) }
			add(children, said and ui.text(said, { key = "said", size = 12, color = "text-2", px = 10, pb = 4 }))
			table.insert(children, ui.list({ key = "agents", from = agents, sections = sections, rowHeight = 32, onOpen = open_key }))
			return ui.col({ key = "sessions", grow = 1, minH = 0, py = 6 }, children)
		end
		let_go_of_gone()
		local more_open, finished_open = is_open("agents"), is_open("finished")
		local queue = {}
		local chips = role_chips(by_role, present, total, active)
		if chips then
			table.insert(queue, chips)
			table.insert(queue, ui.gap("section"))
		end
		if turns():count(turn_section) > 0 then
			table.insert(queue, ui.well({ key = "queue.waiting-well" }, { list("queue.turns", { turn_section }, nil, shown_turns()) }))
		else
			table.insert(queue, waiting_head())
		end
		table.insert(queue, ui.gap("section"))
		table.insert(queue, agents_toggle(working, snoozed, more_open))
		if more_open then
			local held, base_held = held_agent_sections(prefix)
			table.insert(queue, filter_field(turn_section))
			if #held == 0 then
				table.insert(queue, ui.gap("section"))
				table.insert(queue, ui.note("Nobody else.", { key = "queue.empty.working" }))
			end
			local folded_base = groups.folded(base_held, view("view", "folded"))
			local folded = if prefix == "" then folded_base else {}
			if prefix ~= "" then
				for _, section in folded_base do
					table.insert(folded, prefix .. section)
				end
			end
			table.insert(queue, list("queue.groups", held, folded))
		end
		if agents:count(groups.RUNS) + agents:count(groups.FINISHED) > 0 then
			table.insert(queue, ui.gap("section"))
			if agents:count(groups.RUNS) == 0 then
				table.insert(queue, automations_head())
			end
			table.insert(queue, list("queue.runs.list", { groups.RUNS, groups.FINISHED }, if finished_open then {} else { groups.FINISHED }))
		end
		local scrolled = {}
		add(scrolled, said and ui.text(said, { key = "said", size = 12, color = "text-2", px = 8, py = 4 }))
		local bots_part = bots_section()
		if bots_part then
			table.insert(scrolled, bots_part)
			table.insert(scrolled, ui.gap("section"))
		end
		local crew = crew_section()
		if crew then
			table.insert(scrolled, crew)
			table.insert(scrolled, ui.gap("section"))
		end
		table.insert(scrolled, queue_part(queue, turn_section, more_open))
		local column = {}
		add(column, critical())
		table.insert(column, home_row())
		table.insert(column, ui.column({ key = "sidebar.scroll", scroll = true }, scrolled))
		table.insert(column, desktop_strip())
		add(column, menu and MENUS[menu.kind]())
		add(column, renaming and rename_popover())
		return ui.col({ key = "sidebar", grow = 1, minH = 0, role = "region", label = "Sidebar" }, column)
	end,
}
