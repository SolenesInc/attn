--!strict
local ui = require("@rune/ui")
local kept = require("@attn/kept")
local attn = require("@attn/attn")

local rules = require("./rules")
local groups = require("./groups")
local row = require("./row")

local FULL = ui.menu ~= nil
local MODULE = "sessions"
local ARM_SECONDS = 4 -- attn's own crew pill stays armed 4 s (sidebar/crew.rs ARM_SECONDS)
local CHOICES = {
	{ "30m", "For 30 minutes", 1800 },
	{ "1h", "For an hour", 3600 },
	{ "2h", "For 2 hours", 7200 },
	{ "4h", "For 4 hours", 14400 },
	{ "8h", "For 8 hours", 28800 },
	{ "tomorrow", "Until tomorrow" },
	{ "saturday", "Until Saturday" },
	{ "monday", "Until Monday" },
}
local ROLE_ICON = {
	crew = "crew-sun", orchestrators = "role-spark", builders = "role-code", pathfinders = "role-search",
	prototypers = "role-layers", ["other-roles"] = "role-list", sessions = "agent",
}

local said: string? = nil

local function plural(n: number, one: string, many: string): string
	return n .. " " .. (if n == 1 then one else many)
end

local function simple()
	local SECTION = { turn = "owed", working = "settled", snoozed = "snoozed" }
	local more_open = false

	local function open(id: string)
		local result = attn.run("open", { id = id })
		said = if result.outcome == "ok" then nil else result.reason
	end

	local sessions = kept.list("attn.sessions", {
		order = function(s, read)
			local section = SECTION[rules.band(s, read) or ""]
			return if section then { section, table.unpack(rules.sort(s, read)) } else nil
		end,
		row = function(s, read, at)
			local here = read.item("attn.placements", s.id)
			local desktop = here and read.item("attn.desktops", here.desktop)
			local band = rules.band(s, read)
			local lead = { row.dot(s) }
			if desktop and desktop.slot and desktop.slot > 0 then
				table.insert(lead, ui.text(tostring(desktop.slot), { size = 10, tabular = true, color = "text-3" }))
			end
			local parts = { ui.row({ gap = 3, align = "center", w = 20 }, lead) }
			local strong = band == "turn" and rules.needs_you(s, read)
			table.insert(parts, ui.text(rules.name_of(s), { size = 13, color = "text", grow = 1, shrink = true, truncate = true, weight = if strong then "semibold" else nil }))
			if s.priority then
				table.insert(parts, ui.text("!", { size = 11, color = "waiting", weight = "bold" }))
			end
			local asks = rules.asks(s, read)
			if asks > 0 then
				table.insert(parts, ui.text(tostring(asks), { size = 11, tabular = true, color = "waiting" }))
			end
			if band == "snoozed" then
				table.insert(parts, ui.text(read.clock(s.turn_snoozed_until), { size = 11, mono = true, color = "text-3" }))
			elseif band == "turn" and s.turn_opened_at then
				table.insert(parts, ui.text(rules.age(read.since(s.turn_opened_at)), { size = 11, mono = true, color = "text-3" }))
			end
			return ui.row({
				key = s.id, h = 28, px = 8, gap = 6, align = "center", radius = 6, hover = "hover",
				fill = if at.selected then "selected" else nil, opacity = if rules.offline(s, read) then 0.5 else 1,
				role = "listitem", label = "Open " .. rules.name_of(s),
				onPress = function()
					open(s.id)
				end,
			}, parts)
		end,
	})

	return {
		render = function()
			local waiting = sessions:count("owed")
			local more = sessions:count("settled") + sessions:count("snoozed")
			local children = {
				ui.row({ key = "head", h = 28, px = 8, gap = 6, align = "center" }, {
					ui.text(if waiting > 0 then waiting .. " waiting" else "Nothing owed", { key = "waiting-head", size = 13, weight = "semibold", color = if waiting > 0 then "waiting" else "text-3", grow = 1 }),
					ui.row({
						key = "more-toggle", h = 24, px = 6, gap = 4, align = "center", radius = 6, hover = "hover", role = "button",
						label = if more_open then "Hide more agents" else "Show every agent in this profile",
						onPress = function()
							more_open = not more_open
						end,
					}, {
						ui.text(if more == 0 then "No more agents" else plural(more, "more agent", "more agents"), { size = 12, color = "text-2" }),
						ui.text(if more_open then "▾" else "▸", { size = 11, color = "text-3" }),
					}),
				}),
			}
			if said then
				table.insert(children, ui.text(said, { key = "said", size = 12, color = "text-2", px = 8, py = 4 }))
			end
			table.insert(children, ui.list({
				key = "agents", from = sessions, sections = if more_open then { "owed", "settled", "snoozed" } else { "owed" },
				onOpen = function(event)
					open(event.key)
				end,
			}))
			return ui.col({ key = "sessions", grow = 1, minH = 0, py = 6 }, children)
		end,
	}
end

if not FULL then
	return simple()
end

local OPEN = "agent.open"
local more_open, finished_open = false, false
local menu: any, renaming: any, armed: any = nil, nil, nil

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
	return kept.read.value(MODULE, ...)
end

local function keys_of(action: string): string?
	return kept.read.value("attn", "keys", action)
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
	heard(attn.run(command, { id = s.id }), if done then done .. " " .. rules.name_of(s, kept.read) else nil)
end

local function keep_open(name: string, on: boolean)
	run(if on then "data.put" else "data.remove", { path = "view/" .. name, value = on or nil })
end

more_open, finished_open = view("view", "open") == true, view("view", "finished") == true
task.defer(function()
	local typed = view("filter", "text")
	if typed then
		attn.setText("queue.filter.field", typed)
	end
end)

local function put(path: string, value: any?)
	if value == nil or next(value) == nil then
		run("data.remove", { path = path })
	else
		run("data.put", { path = path, value = value })
	end
end

local function chosen_roles(read): any?
	local roles = read.value(MODULE, "view", "roles")
	return if roles and next(roles) ~= nil then roles else nil
end

local function shown_by_view(s, read, group: string): boolean
	local roles = chosen_roles(read)
	if group == groups.RUNS or group == groups.FINISHED then
		return true
	elseif roles and not roles[rules.role(s)] then
		return false
	end
	local typed = read.value(MODULE, "filter", "text")
	return not groups.holds_agents(group) or typed == nil or string.find(string.lower(rules.name_of(s, read)), string.lower(typed), 1, true) ~= nil
end

local function open_agent(id: string)
	run(OPEN, { id = id })
end

local function open_menu(kind: string, s, anchor: string)
	menu = { kind = kind, s = s, anchor = anchor, opened = attn.now() }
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
}

local head: (string) -> any
local agents = kept.list("attn.sessions", {
	order = function(s, read)
		local group = groups.of(s, read)
		return if group and shown_by_view(s, read, group) then { group, table.unpack(rules.sort(s, read)) } else nil
	end,
	row = function(s, read, at)
		return row.agent(s, read, at, does)
	end,
	head = function(section)
		return ui.row({ pt = if groups.holds_agents(section) then 16 else 0 }, { head(section) })
	end,
})

local function none()
	return ui.box({})
end

local tally = kept.list("attn.sessions", {
	order = function(s, read)
		local band = rules.band(s, read)
		if band == "turn" and rules.offline(s, read) then
			band = "away"
		end
		return if band == "turn" or band == "away" or band == "working" or band == "snoozed" then { band .. " " .. rules.role(s) } else nil
	end,
	row = none,
})

local turns_on = kept.list("attn.sessions", {
	order = function(s, read)
		local here = rules.band(s, read) == "turn" and not rules.offline(s, read) and read.item("attn.placements", s.id)
		return if here then { here.desktop } else nil
	end,
	row = none,
})

local crew_sessions = kept.list("attn.sessions", {
	order = function(s, read)
		return if rules.member_of(s, read) or s.chief_of_staff then { "crew", s.id } else nil
	end,
	row = none,
})

local desktops = kept.list("attn.desktops", {
	order = function(d)
		if not d.listed then
			return nil
		end
		return if d.slot > 0 then { "slotted", d.slot, d.id } else { "extras", d.order_key, d.id }
	end,
	row = none,
})

local function mark(keys: string?, key: string?)
	return keys and ui.text(keys, { key = key, size = 12, mono = true, color = "muted" })
end

local caret = groups.caret

local function action(key: string, words: string, label: string, keys: string?, press)
	local face = { ui.text(words, { size = 12, color = "text-3" }) }
	add(face, mark(keys))
	return ui.row({ key = key, h = 20, px = 4, gap = 4, align = "center", radius = 5, hover = "hover", role = "button", label = label, help = keys, onPress = press }, face)
end

local function heading(key: string, words: string, trailing: { any }, named: boolean?)
	table.insert(trailing, 1, ui.text(if named then words else string.upper(words), { size = 12, weight = if named then nil else "semibold", mono = not named, tracking = if named then 0 else 1, color = if named then "muted" else "text-3", grow = 1, shrink = true, truncate = true }))
	return ui.row({ key = key, h = 24, px = 4, gap = 6, align = "center", role = "heading", label = words }, trailing)
end

local function waiting_head()
	local roles = chosen_roles(kept.read)
	local first = nil
	for _, s in if roles then agents:items(groups.TURN) else {} do
		first = first or (not rules.offline(s, kept.read) and s or nil)
	end
	local waiting, unreachable = 0, 0
	for _, role in rules.ROLES do
		if not roles or roles[role.key] then
			waiting += tally:count("turn " .. role.key)
			unreachable += tally:count("away " .. role.key)
		end
	end
	local keys = if first then nil else keys_of("session.jumpToWaiting")
	local words, label = {}, {}
	if waiting > 0 then
		table.insert(words, ui.text(tostring(waiting), { size = 15, weight = "semibold", color = "warning" }))
		table.insert(words, ui.text("waiting", { size = 13, weight = "semibold", color = "text" }))
		table.insert(label, waiting .. " waiting")
	end
	if unreachable > 0 then
		table.insert(words, ui.text((if waiting > 0 then "· " else "") .. unreachable .. " unreachable", { size = 13, weight = "semibold", color = "text-3" }))
		table.insert(label, unreachable .. " unreachable")
	end
	if #words == 0 then
		table.insert(words, ui.text("Nothing owed", { size = 13, color = "text-3" }))
	end
	local face = { ui.row({ gap = 4, align = "center", grow = 1, shrink = true, minW = 0 }, words) }
	add(face, mark(keys, "queue.waiting-head.keys"))
	return ui.row({
		key = "queue.waiting-head", h = 24, grow = 1, px = 4, gap = 6, align = "center", radius = 4, role = "button",
		hover = if waiting > 0 then "hover" else nil, disabled = waiting == 0, opacity = if waiting > 0 then 1 else 0.5,
		label = if #label > 0 then table.concat(label, " · ") else "Nothing owed",
		help = says(if first then "Open the oldest turn listed" else "Open the oldest turn", keys),
		onPress = function()
			if first then
				return open_agent(first.id)
			end
			run("session.jumpToWaiting")
		end,
	}, face)
end

local function automations_head()
	local needing = 0
	for _, s in agents:items(groups.RUNS) do
		needing += if rules.run_needs_you(s, kept.read) then 1 else 0
	end
	local trailing = {}
	if needing > 0 then
		table.insert(trailing, ui.row({
			key = "queue.runs.needing", h = 20, px = 8, gap = 4, align = "center", radius = 10, fill = "warning", hover = "hover",
			role = "button", label = needing .. " waiting — open next",
			help = says("Open the oldest automation turn waiting for you", keys_of("session.nextRun")),
			onPress = function()
				run("session.nextRun")
			end,
		}, {
			ui.box({ w = 6, h = 6, radius = 3, fill = "on-primary" }),
			ui.text(needing .. " waiting", { size = 12, color = "on-primary", noWrap = true }),
		}))
	end
	table.insert(trailing, action("queue.runs.all", "all", "Open Automations", nil, function()
		run("automations.toggle")
	end))
	return ui.row({ key = "queue.runs", grow = 1, help = "Runs of automations that stay out of the queue, and the agents they delegate to" }, {
		heading("queue.runs.head", "Automations", trailing),
	})
end

function head(section: string)
	if section == groups.TURN then
		return waiting_head()
	elseif section == groups.RUNS then
		return automations_head()
	elseif section == groups.FINISHED then
		local words = plural(agents:count(section), "finished run", "finished runs")
		return ui.row({
			key = "sidebar.automations.finished", h = 32, grow = 1, px = 8, gap = 8, align = "center", radius = 6,
			hover = "hover", role = "button", label = words,
			onPress = function()
				finished_open = not finished_open
				keep_open("finished", finished_open)
			end,
		}, { caret(finished_open), ui.text(words, { size = 12, color = "text-3", truncate = true, shrink = true }) })
	end
	local folded = view("view", "folded") or {}
	return groups.head(section, agents:count(section), not folded[groups.key(section)], function()
		local now = table.clone(folded)
		now[groups.key(section)] = if now[groups.key(section)] then nil else true
		put("view/folded", now)
	end)
end

local function open_key(event)
	open_agent(event.key)
end

local function critical(): any
	local count = kept.read.value("attn", "notifications", "critical") or 0
	if count == 0 then
		return nil
	end
	local title = kept.read.value("attn", "notifications", "critical_title") or "Critical notification"
	local parts = {
		row.wash("error", 0.07, 6),
		ui.box({ w = 8, h = 8, radius = 4, fill = "error" }),
		ui.text(title, { size = 13, color = "text", grow = 1, shrink = true, truncate = true }),
	}
	if count > 1 then
		table.insert(parts, ui.text(tostring(count), { size = 12, mono = true, color = "error" }))
	end
	return ui.row({
		key = "sidebar.critical", h = 32, px = 12, gap = 8, align = "center", hover = "hover", radius = 6, role = "button",
		label = (if count == 1 then "1 unread critical notification: " else count .. " unread critical notifications, newest: ") .. title .. ". Open notifications.",
		onPress = function()
			run("notifications.toggle")
		end,
	}, parts)
end

local function home_row()
	local here = false
	for _, d in kept.read.value("attn", "desktops") or {} do
		here = here or (d.current and d.home)
	end
	local keys = keys_of("session.goToDashboard")
	local ink = if here then "text" else "text-2"
	local face = { ui.icon("home", { color = ink }), ui.text("Home", { size = 13, color = ink, grow = 1 }) }
	add(face, mark(keys, "sidebar.home.keys"))
	return ui.row({ px = 6, py = 2 }, {
		ui.row({
			key = "sidebar.home", h = 32, px = 8, gap = 8, grow = 1, align = "center", radius = 6, hover = "hover",
			fill = if here then "selected" else nil, role = "button", label = "Home", help = keys,
			onPress = function()
				run("session.goToDashboard")
			end,
		}, face),
	})
end

local function more_button(key: string, name: string, press, ink: string)
	return ui.row({ key = key .. ".actions", w = 24, h = 20, center = true, radius = 4, hover = "hover", role = "button", label = "Actions for " .. name, onPress = press }, {
		ui.text("•••", { size = 14, color = ink }),
	})
end

local LOOKS = {
	current = { fill = "selected", border = "border-hover" },
	elevated = { fill = "elevated", border = "border" },
	quiet = { wash = 0.04 },
	tonal = { wash = 0.06 },
	armed = { wash = 0.14, border = "warning", ink = "warning" },
}

local function surface(face: any, parts: { any }, look: string)
	local it = LOOKS[look]
	face.fill, face.border = it.fill, it.border
	if it.wash then
		table.insert(parts, 1, row.wash(it.ink or "text", it.wash, face.radius))
	end
	return ui.row(face, parts)
end

local function capsule(face: any): any
	face.h, face.px, face.gap, face.align, face.radius = 26, 8, 4, "center", 13
	return face
end

local function tag(words: string, lit: boolean, dot: any?)
	local parts = { ui.text(words, { size = 12, weight = "semibold", mono = true, tracking = 0.8, color = if lit then "text" else "text-3" }) }
	add(parts, dot)
	return surface({ minW = 18, h = 14, px = 4, center = true, radius = 4 }, parts, if lit then "current" else "tonal")
end

local function start(member: string, chief: boolean)
	if chief or (armed and armed.member == member) then
		armed = nil
		return run("crew.start", { member = member })
	end
	local at = attn.now()
	armed = { member = member, at = at }
	task.delay(ARM_SECONDS, function()
		if armed and armed.at == at then
			armed = nil
		end
	end)
end

local SETUP = { unconfigured = "Set up", configuring = "starting…", starting = "starting…" }

local function setup_pill(key: string, name: string, phase: string)
	local busy = phase ~= "unconfigured"
	return surface(capsule({
		key = key, role = "button", label = "Set up " .. name,
		hover = if busy then nil else "hover",
		onPress = if busy then nil else function()
			run("chief.setup")
		end,
	}), {
		ui.box({ w = 8, h = 8, radius = 4, fill = "idle" }),
		ui.text(name, { key = key .. ".name", size = 12, weight = "semibold", color = "text", truncate = true, shrink = true }),
		ui.text(SETUP[phase], { key = key .. ".pill", size = 12, weight = "semibold", color = "brand" }),
	}, "elevated")
end

local function pill(key: string, name: string, s, member: string?, chief: boolean, phase: string?)
	local read = kept.read
	local parts = {}
	local face = capsule({ key = key, hover = "hover" })
	if chief and phase and SETUP[phase] then
		return setup_pill(key, name, phase)
	end
	if s then
		local strong = rules.on_screen(s, read) or rules.needs_you(s, read)
		table.insert(parts, row.lead(s, read, key))
		table.insert(parts, ui.text(name, { key = key .. ".name", size = 12, weight = if strong then "semibold" else nil, color = if strong or s.state == "working" then "text" else "text-2", truncate = true, shrink = true }))
		add(parts, row.asks(s, read, key))
		add(parts, phase == "closing" and ui.text("closing…", { key = key .. ".closing", size = 12, color = "text-3" }))
		table.insert(parts, more_button(key, name, function()
			open_menu("session", s, key .. ".actions")
		end, "text-3"))
		face.role, face.label, face.help = "button", "Open " .. name, rules.harness(s, read)
		face.onPress = function()
			open_agent(s.id)
		end
		return surface(face, parts, if rules.on_screen(s, read) then "current" else "elevated")
	end
	local ready = armed ~= nil and armed.member == member
	local label = "Start " .. name .. (if ready then " — click again to confirm" else "")
	local function press()
		start(member :: string, chief)
	end
	table.insert(parts, ui.text(name, { key = key .. ".name", size = 12, color = if ready then "text" elseif chief then "text-2" else "text-3", truncate = true, shrink = true }))
	if ready then
		table.insert(parts, ui.text("CONFIRM", { key = key .. ".confirm", size = 12, weight = "semibold", mono = true, tracking = 0.8, color = "warning" }))
	end
	table.insert(parts, ui.row({ key = key .. ".start", w = 20, h = 20, center = true, radius = 4, hover = "hover", fill = if ready then "selected" else nil, role = "button", label = label, onPress = press }, {
		ui.icon("crew-sun", { size = "small", color = if ready then "warning" else "muted" }),
	}))
	table.insert(parts, more_button(key, name, function()
		menu = { kind = "member", member = member, name = name, chief = chief, anchor = key .. ".actions" }
	end, "muted"))
	face.role, face.label, face.onPress = "listitem", label, press
	return surface(face, parts, if ready then "armed" else "quiet")
end

local function crew_section(): any
	local read = kept.read
	local roster, pills, covered = {}, {}, {}
	for member, m in read.value("attn", "crew") or {} do
		table.insert(roster, { member = member, m = m })
	end
	table.sort(roster, function(a, b)
		return if a.m.chief ~= b.m.chief then a.m.chief else a.member < b.member
	end)
	local live = {}
	for _, s in crew_sessions:items() do
		live[rules.member_of(s, read) or ""] = live[rules.member_of(s, read) or ""] or s
	end
	for _, it in roster do
		local s = (it.m.session and read.item("attn.sessions", it.m.session)) or live[it.member]
		local name = if it.m.name ~= "" then it.m.name else it.member
		if s then
			covered[s.id] = true
		end
		table.insert(pills, pill("sidebar.crew." .. it.member, name, s, it.member, it.m.chief, it.m.phase))
	end
	for _, s in crew_sessions:items() do
		if not covered[s.id] then
			table.insert(pills, pill("sidebar.crew.session." .. s.id, s.crew_member_name or rules.name_of(s, read), s, nil, false, nil))
		end
	end
	if #pills == 0 then
		return nil
	end
	return ui.col({ key = "sidebar.crew.section" }, {
		heading("sidebar.rule.crew", "Crew", {
			action("sidebar.rule.crew.manage", "manage", "Manage crew", nil, function()
				run("crew.manage")
			end),
		}),
		ui.row({ key = "sidebar.crew", role = "list", label = "Crew", wrap = true, gap = 4, py = 4 }, pills),
	})
end

local function role_chips(by_role, total: number): any
	local present = {}
	for _, role in rules.ROLES do
		add(present, by_role[role.key] > 0 and role)
	end
	if #present <= 1 then
		return nil
	end
	local roles = chosen_roles(kept.read)
	local function chip(key: string, said: string, lit: boolean, face, press)
		return surface(capsule({ key = key, hover = "hover", role = "button", label = said, help = said, selected = lit, onPress = press }), { face }, if lit then "current" else "quiet")
	end
	local chips = {
		chip("queue.chip.all", "All " .. total, roles == nil, ui.text("All", { size = 12, color = if roles == nil then "text" else "text-3" }), function()
			put("view/roles", nil)
		end),
	}
	for _, role in present do
		local lit = roles ~= nil and roles[role.key] ~= nil
		local ink = if lit then "text" else "text-3"
		local icon = ROLE_ICON[role.key]
		local face = if icon then ui.icon(icon, { size = "small", color = ink }) else ui.text(string.sub(role.label, 1, 1), { size = 12, weight = "semibold", color = ink })
		table.insert(chips, chip("queue.chip." .. role.key, role.label .. " " .. by_role[role.key], lit, face, function()
			local chosen, all = {}, true
			for _, other in present do
				if (other.key == role.key) ~= (roles ~= nil and roles[other.key] ~= nil) then
					chosen[other.key] = true
				else
					all = false
				end
			end
			put("view/roles", if all then nil else chosen)
		end))
	end
	return ui.row({ key = "queue.chips", role = "list", label = "Filter by role", wrap = true, gap = 4, py = 4 }, chips)
end

local function agents_toggle(working: number, snoozed: number)
	local more = working + snoozed
	local keys = keys_of("sidebar.agentList")
	local words = if more == 0 then "No more agents" else plural(more, "more agent", "more agents")
	local face = { caret(more_open), ui.text(if more == 0 then "NO MORE AGENTS" else more .. " MORE", { size = 12, weight = "semibold", mono = true, tracking = 1, color = "text-3", shrink = true, truncate = true }) }
	local summary = {}
	add(summary, working > 0 and working .. " working")
	add(summary, snoozed > 0 and snoozed .. " snoozed")
	if not more_open and #summary > 0 then
		table.insert(face, ui.text(table.concat(summary, " · "), { key = "queue.agents-counts", size = 12, color = "text-3", shrink = true, truncate = true }))
	end
	table.insert(face, ui.box({ grow = 1 }))
	add(face, mark(keys, "queue.agents-toggle.keys"))
	return ui.row({
		key = "queue.agents-toggle", h = 24, px = 4, gap = 6, align = "center", radius = 4, hover = "hover",
		role = "button", label = words, help = says("Show every agent in this profile", keys),
		onPress = function()
			more_open = not more_open
			keep_open("open", more_open)
			if more_open then
				return attn.focus("queue.filter.field")
			end
			attn.setText("queue.filter.field", "")
			put("filter/text", nil)
		end,
	}, face)
end

local function filter_field()
	return ui.row({ key = "queue.filter", h = 32, mt = 4, align = "center" }, {
		ui.field({
			key = "queue.filter.field", label = "Filter agents", placeholder = "filter agents", keys = { "Down", "Escape" },
			onChange = function(event)
				run("data.put", { path = "filter/text", value = event.text })
			end,
			onKey = function(event)
				if event.name ~= "Escape" then
					return attn.focus(if agents:count(groups.TURN) > 0 then "queue.turns" else "queue.groups")
				end
				if (view("filter", "text") or "") == "" then
					more_open = false
					keep_open("open", false)
					return
				end
				attn.setText("queue.filter.field", "")
				put("filter/text", nil)
			end,
		}),
	})
end

local function desktop_strip()
	local read = kept.read
	local from, to = read.value("attn", "drag", "from"), read.value("attn", "drag", "to")
	local waiting, asking = {}, {}
	for _, desktop in turns_on:sections() do
		waiting[desktop] = true
	end
	for id in read.value("attn", "asks") or {} do
		local here = read.item("attn.placements", id)
		if here then
			asking[here.desktop] = true
		end
	end
	local chips = {}
	for _, d in desktops:items("slotted") do
		local keys = keys_of("desktop.select" .. d.slot)
		local named = if keys then d.name .. " (" .. keys .. ")" else d.name
		local dot = waiting[d.id] and ui.box({ w = 8, h = 8, radius = 4, fill = "warning", border = "panel", pin = { top = -4, right = -4 } })
		local face = { tag(tostring(d.slot), d.current, dot) }
		table.insert(chips, ui.drop({ key = "queue.desktop-drop." .. d.slot, desktop = d.id }, {
			ui.row({
				key = "queue.desktop." .. d.slot, h = 20, px = 4, center = true, radius = 6, hover = "hover", role = "button",
				fill = if to == d.id then "selected" else nil, opacity = if from == d.id then 0.4 else 1,
				border = if from and from ~= d.id then "brand" else nil,
				label = named .. (if waiting[d.id] then ", has turns waiting" else "") .. (if asking[d.id] then ", has open asks" else ""),
				help = named,
				onPress = function()
					run("desktop.goTo", { id = d.id })
				end,
			}, face),
		}))
	end
	local extras, current, turns, here = desktops:items("extras"), false, false, ""
	for _, d in extras do
		current, turns = current or d.current, turns or waiting[d.id] ~= nil
	end
	if #extras > 0 then
		table.insert(chips, ui.row({
			key = "queue.desktop-extras", h = 20, px = 4, center = true, radius = 6, hover = "hover", role = "button",
			label = plural(#extras, "more desktop", "more desktops") .. " without a shortcut" .. (if turns then ", has turns waiting" else ""),
			onPress = function()
				run("desktop.overview")
			end,
		}, { tag("+" .. #extras, current) }))
	end
	for _, d in read.value("attn", "desktops") or {} do
		here = if d.current then d.name else here
	end
	local strip = {}
	if #chips > 0 then
		table.insert(strip, ui.row({ key = "queue.desktops", role = "group", label = "Desktops", gap = 4, wrap = true }, chips))
	end
	table.insert(strip, heading("queue.desktop-current", here, {
		action("queue.desktop-overview", "overview", "Desktop overview", keys_of("desktop.overview"), function()
			run("desktop.overview")
		end),
	}, true))
	return ui.col({ key = "queue.strip" }, { ui.box({ h = 1, fill = "border" }), ui.col({ px = 6, py = 2 }, strip) })
end

local function popup(key: string, label: string, title: string?, items, note: string?, pick)
	return ui.menu({
		key = key, anchor = menu.anchor, open = true, label = label, title = title, items = items, note = note,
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
	local s, read = menu.s, kept.read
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
	add(items, read.item("attn.placements", s.id) and { key = "move", label = "Move to desktop…", icon = "overview" })
	if bell or next(read.value("attn", "phones") or {}) ~= nil then
		local level = bell and ({ all = "All", attention = "Attention" })[bell.level] or "Muted"
		table.insert(items, { key = "phones", label = "Phone notifications…", icon = if bell and bell.level == "none" then nil else "bell", glyph = "\u{f1f6}", detail = bell and (if bell["until"] then level .. " · " .. read.clock(bell["until"]) else level) })
	end
	table.insert(items, { separator = true })
	table.insert(items, { key = "reload", label = "Reload session", glyph = "↻" })
	local crewed = member and read.value("attn", "crew", member)
	add(items, member and { key = "ask-close", label = "Ask " .. (if crewed and crewed.name ~= "" then crewed.name else name) .. " to close", icon = "moon" })
	add(items, not s.chief_of_staff and { key = "close", label = "Close session", glyph = "×" })
	return popup("session.menu", "Actions for " .. name, nil, items, nil, function(key: string, picked)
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
	local s, read = menu.s, kept.read
	local bell = rules.bell(s, read)
	local soon = { ["mute-1h"] = later(menu.opened, 3600), ["mute-4h"] = later(menu.opened, 14400) }
	local function active(level: string): string?
		return bell and bell.level == level and (if bell["until"] then read.clock(bell["until"]) else "Active") or nil
	end
	local items = {
		{ key = "all", label = "All", detail = active("all") },
		{ key = "attention", label = "Attention only", detail = active("attention") },
		{ key = "mute-1h", label = "Mute 1h", detail = read.clock(soon["mute-1h"]) },
		{ key = "mute-4h", label = "Mute 4h", detail = read.clock(soon["mute-4h"]) },
		{ key = "mute", label = "Mute", detail = active("none") },
		{ separator = true },
	}
	if bell then
		table.insert(items, { key = "reset", label = "Reset" })
		table.insert(items, { separator = true })
	end
	table.insert(items, { key = "back", label = "Back" })
	local levels = { all = "all", attention = "attention", ["mute-1h"] = "none", ["mute-4h"] = "none", mute = "none", reset = "default" }
	return popup("session.menu.phones", "Phone notifications for " .. rules.name_of(s, read), "Phone notifications", items, nil, function(key: string, picked)
		if levels[key] then
			run("session.phoneNotifications", { id = s.id, level = levels[key], ["until"] = soon[key] })
		else
			open_menu("session", s, picked.anchor)
		end
	end)
end

local function snooze_menu()
	local s, waits = menu.s, menu.kind == "wait"
	local name = rules.name_of(s, kept.read)
	local title = if waits then "Wait " .. name .. " until" else "Snooze " .. name
	local items = {}
	for _, choice in CHOICES do
		table.insert(items, { key = choice[1], label = choice[2], detail = choice[3] and kept.read.clock(later(menu.opened, choice[3])) })
	end
	if not waits then
		table.insert(items, { separator = true })
		table.insert(items, { key = "wait", label = "Wait until…" })
	end
	local note = "↑ ↓ choose · ↵ " .. (if waits then "wait" else "snooze") .. " · esc cancel"
	return popup(if waits then "snooze.menu.wait" else "snooze.menu.snooze", title, title, items, note, function(key: string, picked)
		if key == "wait" then
			open_menu("wait", s, picked.anchor)
		else
			run(if waits then "session.wait" else "session.snooze", { id = s.id, ["until"] = key })
		end
	end)
end

local function member_menu()
	local items = {}
	add(items, menu.chief and { key = "route", label = "Harness and model…" })
	table.insert(items, { key = "details", label = if menu.chief then "Edit charter" else "Member details", icon = "chief" })
	add(items, menu.chief and { key = "start", label = "Start " .. menu.name })
	local member = menu.member
	return popup("crew-member-menu", "Actions for " .. menu.name, nil, items, nil, function(key: string)
		run(if key == "route" then "chief.setup" elseif key == "details" then "crew.details" else "crew.start", { member = member })
	end)
end

local function trimmed(text: string): string
	return (string.gsub(text, "^%s*(.-)%s*$", "%1"))
end

local function save_name()
	local it = renaming
	local name = trimmed(it.text)
	if name == trimmed(it.was) then
		renaming = nil
	elseif name == "" and it.s.agent ~= "shell" then
		it.refused = "An agent name cannot be empty; only shell terminals have automatic titles"
	else
		local result = attn.run("session.rename", { id = it.s.id, name = name })
		if result.outcome == "ok" then
			renaming = nil
		else
			it.refused = result.reason or "The daemon did not answer; the name was not saved"
		end
	end
end

local function rename_popover()
	local parts = {
		ui.field({
			key = "session.rename.field", label = "Rename session",
			onChange = function(event)
				renaming.text = event.text
			end,
			onSubmit = function(event)
				renaming.text = event.text
				save_name()
			end,
		}),
	}
	table.insert(parts, 1, ui.text("Rename session", { size = 13, weight = "semibold", role = "heading" }))
	add(parts, renaming.refused and ui.text(renaming.refused, { key = "session.rename.refused", size = 12, color = "error" }))
	table.insert(parts, ui.row({ key = "session.rename.actions", gap = 6, justify = "end" }, {
		ui.button({ label = "Cancel", onPress = function()
			renaming = nil
		end }),
		ui.button({ label = "Save", look = "primary", onPress = save_name }),
	}))
	return ui.popover({
		key = "session.rename", anchor = renaming.anchor, open = true, w = 280, gap = 4, align = "start", label = "Rename session",
		onDismiss = function()
			renaming = nil
		end,
	}, { ui.col({ pad = 12, gap = 12 }, parts) })
end

local MENUS = { session = session_menu, phones = phones_menu, member = member_menu, snooze = snooze_menu, wait = snooze_menu }

local function counts()
	local roles = chosen_roles(kept.read)
	local by_role, total, working, snoozed = {}, 0, 0, 0
	for _, role in rules.ROLES do
		local turn = tally:count("turn " .. role.key) + tally:count("away " .. role.key)
		local work, rest = tally:count("working " .. role.key), tally:count("snoozed " .. role.key)
		by_role[role.key] = turn + work + rest
		total += turn + work + rest
		if not roles or roles[role.key] then
			working, snoozed = working + work, snoozed + rest
		end
	end
	return by_role, total, working, snoozed
end

local function list(key: string, sections: { string }, folded: { string }?)
	return ui.list({ key = key, from = agents, sections = sections, folded = folded, scrollY = false, rowHeight = 32, onOpen = open_key })
end

local GAP = 16 -- attn's sidebar puts Space::S16 between its sections (sidebar/queue_view.rs section_gap)

return {
	render = function()
		local by_role, total, working, snoozed = counts()
		local queue = {}
		local chips = role_chips(by_role, total)
		if chips then
			table.insert(queue, chips)
			table.insert(queue, ui.box({ h = GAP }))
		end
		if agents:count(groups.TURN) > 0 then
			table.insert(queue, ui.well({ key = "queue.waiting-well" }, { list("queue.turns", { groups.TURN }) }))
		else
			table.insert(queue, waiting_head())
		end
		table.insert(queue, ui.box({ h = GAP }))
		table.insert(queue, agents_toggle(working, snoozed))
		if more_open then
			local held = groups.of_agents(agents:sections())
			table.insert(queue, filter_field())
			if #held == 0 then
				table.insert(queue, ui.text("Nobody else.", { key = "queue.empty.working", size = 12, color = "muted", px = 8, py = 6 }))
			end
			table.insert(queue, list("queue.groups", held, groups.folded(held, view("view", "folded"))))
		end
		if agents:count(groups.RUNS) + agents:count(groups.FINISHED) > 0 then
			table.insert(queue, ui.box({ h = GAP }))
			if agents:count(groups.RUNS) == 0 then
				table.insert(queue, automations_head())
			end
			table.insert(queue, list("queue.runs.list", { groups.RUNS, groups.FINISHED }, if finished_open then {} else { groups.FINISHED }))
		end
		local scrolled = {}
		add(scrolled, said and ui.text(said, { key = "said", size = 12, color = "text-2", px = 8, py = 4 }))
		local crew = crew_section()
		if crew then
			table.insert(scrolled, crew)
			table.insert(scrolled, ui.box({ h = GAP }))
		end
		table.insert(scrolled, ui.col({ key = "sidebar.queue", role = "list", label = "Queue" }, queue))
		local column = {}
		add(column, critical())
		table.insert(column, home_row())
		table.insert(column, ui.col({ key = "sidebar.scroll", grow = 1, minH = 0, scrollY = true, px = 6, py = 2 }, scrolled))
		table.insert(column, desktop_strip())
		add(column, menu and MENUS[menu.kind]())
		add(column, renaming and rename_popover())
		return ui.col({ key = "sidebar", grow = 1, minH = 0, role = "region", label = "Sidebar" }, column)
	end,
}
