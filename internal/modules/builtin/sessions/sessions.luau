--!strict
local ui = require("@rune/ui")
local store = require("@attn/store")
local from_attn = store.of("attn")
local attn = require("@attn/attn")

local rules = require("./rules")
local groups = require("./groups")
local row = require("./row")

local UNMATCHED = "~ "
local ARM_SECONDS = 4 -- attn's own crew pill stays armed 4 s (sidebar/crew.rs ARM_SECONDS)
local PEEK_W = 400 -- attn's own chain peek stands 400 wide (desktop/chain.rs CHAIN_W)
local PEEK_CLOSES = 0.12 -- attn's own row peek closes 0.12 s after the pointer leaves (desktop/header_pop.rs delays)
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

local HERE = attn.drawing()
local said: string? = nil

local function plural(n: number, one: string, many: string): string
	return n .. " " .. (if n == 1 then one else many)
end

local OPEN = "agent.open"
local menu: any, renaming: any, armed: any, peek_turn = nil, nil, nil, 0
local chained: any = nil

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

local function set(name: string, key: string, value: any?)
	if value == nil then
		store.remove(name, HERE, key)
	else
		store.put(name, HERE, key, value)
	end
end

local function keep_view(key: string, value: any?)
	said = nil
	if value == nil then
		store.remove("view", key)
	else
		store.put("view", key, value)
	end
end

local function keep(name: string, key: string, value: any?)
	said = nil
	set(name, key, value)
end

local function is_open(list: string): boolean
	return view("lists", HERE, list) == true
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
		local typed = store.read.value("filter", HERE, "text")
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

local function open_agent(id: string)
	run(OPEN, { id = id })
end

local function open_menu(kind: string, s, anchor: string)
	menu = { kind = kind, s = s, anchor = anchor, opened = attn.now() }
end

local function trimmed(text: string): string
	return (string.gsub(text, "^%s*(.-)%s*$", "%1"))
end

local function peeked(): any?
	return view("peek", HERE, "open")
end

local function mark_row(mark: string, was: string?, now: string?)
	if was == now then
		return
	end
	if was then
		store.remove("peek", HERE, "rows", was, mark)
	end
	if now then
		store.put("peek", HERE, "rows", now, mark, true)
	end
end

local function pick(id: string?)
	mark_row("picked", view("peek", HERE, "picked"), id)
	set("peek", "picked", id)
end

local function show_peek(now: any?)
	local was = peeked()
	mark_row("opened", was and was.id, now and now.id)
	set("peek", "open", now)
	pick(now and now.id)
end

local function peek_stays()
	peek_turn += 1
end

local function peek_soon_closes()
	peek_turn += 1
	local turn = peek_turn
	task.delay(PEEK_CLOSES, function()
		local peek = peeked()
		if peek_turn == turn and peek and not peek.pinned then
			show_peek(nil)
		end
	end)
end

local function chain_links(read, focus_id: string)
	local links, seen = {}, {}
	local function add_live(s)
		if s == nil or seen[s.id] then
			return
		end
		seen[s.id] = true
		table.insert(links, { id = s.id, up = s.dispatcher_session_id, by = s.dispatcher, role = s.delegation_role, live = s })
	end
	for _, s in if chained then chained:items("chain") else {} do
		add_live(s)
	end
	add_live(read.value("sessions", focus_id))
	local at = 1
	while at <= #links do
		local up = links[at].up
		if up and not seen[up] then
			add_live(read.value("sessions", up))
		end
		at += 1
	end
	local live_count = #links
	for idx = 1, live_count do
		for _, above in links[idx].live.closed_dispatchers or {} do
			if not seen[above.entry.id] then
				seen[above.entry.id] = true
				table.insert(links, { id = above.entry.id, up = above.dispatcher_session_id, by = above.dispatcher, role = above.delegation_role, closed = above.entry })
			end
		end
	end
	return links
end

local function chain_tree(id: string, read)
	local by_id, below = {}, {}
	for _, link in chain_links(read, id) do
		by_id[link.id] = link
		if link.up then
			below[link.up] = below[link.up] or {}
			table.insert(below[link.up], link)
		end
	end
	local root, passed = by_id[id], {}
	if root == nil then
		return {}, nil
	end
	while root.up and not passed[root.up] and by_id[root.up] do
		passed[root.id] = true
		root = by_id[root.up]
	end
	local missing = if root.up and by_id[root.up] == nil then root.up else nil
	local earlier = nil
	if missing or (root.up == nil and root.live and rules.party_dispatched(root.live)) then
		local by = root.by
		earlier = if by and string.sub(by.ref, 1, 7) == "member:" and (by.name or "") ~= "" then by.name else "Earlier session"
	end
	local tops, pending, rows, seen = if missing then below[missing] else { root }, {}, {}, {}
	for at = #tops, 1, -1 do
		table.insert(pending, { tops[at], 0 })
	end
	while #pending > 0 do
		local link, depth = table.unpack(table.remove(pending))
		if not seen[link.id] then
			seen[link.id] = true
			table.insert(rows, { link = link, depth = depth })
			local under = below[link.id] or {}
			for at = #under, 1, -1 do
				table.insert(pending, { under[at], depth + 1 })
			end
		end
	end
	return rows, earlier
end

local function held(at: string?): string?
	if (at or "") == "" then
		return nil
	end
	local seconds = math.max(from_attn.read.since(at :: string), 0)
	return if seconds < 60 then nil
		elseif seconds < 3600 then math.floor(seconds / 60) .. "m"
		elseif seconds < 86400 then math.floor(seconds / 3600) .. "h"
		else math.floor(seconds / 86400) .. "d"
end

local function needs_of(s, read)
	if s.state == "pending_approval" then
		return { said = "wants approval", ink = "approval" }
	elseif s.turn_owed == true and not (s.turn_snoozed_until and not read.passed(s.turn_snoozed_until)) then
		return { said = "waiting for you", ink = "waiting" }
	end
	local open = rules.asks(s, read)
	return if open > 0 then { said = if open == 1 then "1 ask" else open .. " asks", ink = "waiting", asks = true } else nil
end

local function link_name(link, read): string
	if link.live then
		return rules.name_of(link.live, read)
	end
	local entry = link.closed
	local crewed = entry.member_key and read.value("crew", entry.member_key)
	local title = if crewed and crewed.name ~= "" then crewed.name elseif (entry.member_name or "") ~= "" then entry.member_name else entry.label
	return if title == "" then "untitled session" else title
end

local function joined(parts: { string? }): string
	local kept_parts = {}
	for at = 1, 4 do
		add(kept_parts, parts[at])
	end
	return table.concat(kept_parts, " · ")
end

local function role_ink(role): string
	return if role and role.builtin == "orchestrator" then "accent" else "text-3"
end

local function cap(said: string)
	return ui.row({ px = 4, radius = 4, border = "border" }, { ui.text(said, { size = 12, mono = true, color = "text-2", role = "none" }) })
end

local MODIFIERS = { ["⌃"] = true, ["⌥"] = true, ["⇧"] = true, ["⌘"] = true }

local function caps_of(keys: string): { string }
	if string.find(keys, "+", 1, true) then
		return string.split(keys, "+")
	end
	local caps, rest = {}, ""
	for _, code in utf8.codes(keys) do
		local c = utf8.char(code)
		if rest == "" and MODIFIERS[c] then
			table.insert(caps, c)
		else
			rest ..= c
		end
	end
	add(caps, rest ~= "" and rest)
	return caps
end

local function keys_hint(caps: { string }, what: string)
	local faces = {}
	for _, said in caps do
		table.insert(faces, cap(said))
	end
	return ui.row({ gap = 6, align = "center", role = "group", label = table.concat(caps, " ") .. " " .. what }, {
		ui.row({ gap = 2, align = "center" }, faces),
		ui.text(what, { size = 12, color = "text-3", truncate = true, shrink = true, role = "none" }),
	})
end

local function pill(key: string, said: string, ink: string)
	return ui.box({ h = 20, px = 6, radius = 10, align = "center" }, {
		row.wash(ink, 0.14, 10),
		ui.text(said, { key = key, size = 12, weight = "semibold", color = ink, noWrap = true }),
	})
end

local function pr_status(pr): (string, string)
	local ci, review, merge = pr.ci_status, pr.review_status, pr.mergeable_state
	if pr.state == "merged" then
		return "merged", "accent"
	elseif merge == "dirty" then
		return "conflicts", "error"
	elseif ci == "failure" then
		return "checks failed", "error"
	elseif review == "changes_requested" then
		return "changes requested", "warning"
	elseif ci == "pending" then
		return "checks running", "warning"
	elseif pr.state == "draft" then
		return "draft", "text-3"
	elseif review == "approved" then
		return if merge == "clean" or merge == "has_hooks" then "ready to merge" else "approved", "success"
	elseif review == "pending" then
		return "in review", "text-3"
	elseif ci == "success" then
		return "checks passed", "success"
	end
	return "open", "text-3"
end

local function goes(link, read)
	local s = link.live
	local found = {}
	if s == nil then
		return found
	end
	if (s.seed_id or "") ~= "" then
		local seed = read.value("seeds", s.seed_id)
		local named = if seed and seed.step_slug ~= "" then seed.step_slug elseif seed and seed.title ~= "" then seed.title else s.seed_id
		table.insert(found, { letter = "s", label = "Seed " .. named, said = named, mark = ui.icon("garden", { size = "small", color = "text-3" }) })
	end
	local pr = nil
	for _, it in s.pull_requests or {} do
		local rank = if it.state == "merged" then 1 elseif it.state == "closed" then 2 else 0
		local best = pr and (if pr.state == "merged" then 1 elseif pr.state == "closed" then 2 else 0)
		if pr == nil or rank < best or (rank == best and it.created_at > pr.created_at) then
			pr = it
		end
	end
	if pr and pr.state ~= "closed" then
		local repo = string.match(pr.repository, "([^/]+)/*$") or pr.repository
		local said, ink = pr_status(pr)
		table.insert(found, { letter = "p", label = "Open pull request " .. repo .. "#" .. pr.number .. " on GitHub, " .. said, said = "#" .. pr.number, mark = ui.box({ w = 6, h = 6, radius = 3, fill = ink }), press = function()
			run("link.open", { url = pr.url })
		end })
	end
	return found
end

local function go_button(key: string, go, pinned: boolean)
	if not go.press then
		return ui.row({
			key = key .. "." .. go.letter, h = 26, gap = 4, pr = 4, align = "center", shrink = true, minW = 0,
			role = "group", label = go.label,
		}, {
			go.mark,
			ui.text(go.said, { size = 12, color = "text-2", truncate = true, shrink = true }),
		})
	end
	local face = {}
	add(face, pinned and cap(string.upper(go.letter)))
	table.insert(face, go.mark)
	table.insert(face, ui.text(go.said, { size = 12, weight = "semibold", color = "text", truncate = true, shrink = true }))
	return ui.row({
		key = key .. "." .. go.letter, h = 26, px = 8, gap = 6, align = "center", radius = 6, fill = "button",
		hover = "hover", shrink = true, minW = 0,
		role = "button", label = go.label, onPress = go.press,
	}, face)
end

local function routes(read): boolean
	if not (rules.setting(read, "delegation_routing_enabled") and rules.setting(read, "repository_resolver_enabled")) then
		return false
	end
	for host in read.value("machines") or {} do
		if host ~= "local" then
			return true
		end
	end
	return false
end

local function routing_line(key: string, s, read)
	local to, routing, source = s.delegates_to, nil, "the global choice"
	if to and to.set_on == s.id then
		routing, source = to.routing, "set on this agent"
	elseif to then
		local above = read.value("sessions", to.set_on)
		routing, source = to.routing, "inherited from " .. (if above then rules.name_of(above, read) else "an agent above it")
	else
		routing = trimmed(read.value("settings", "delegation.routing") or "")
		routing = if routing == "" then "here" else routing
	end
	return ui.row({ key = key .. ".routing", gap = 6, align = "center", role = "group", label = "Delegates to " .. routing .. ", " .. source }, {
		ui.text("Delegates to", { size = 12, color = "text-2" }),
		ui.row({ px = 6, radius = 4, border = "border" }, { ui.text(string.upper(routing), { size = 12, weight = "semibold", mono = true, color = "text-2" }) }),
		ui.text(source, { size = 12, color = "text-3", truncate = true, shrink = true }),
	})
end

local function who(key: string, link, read)
	local s, face, about, said, ink, mark = link.live, nil, nil, nil, "text-3", nil
	if s then
		local state_ink = row.INK[s.state] or "text-3"
		face = if rules.setting(read, "sidebar_harness_logos_enabled") then ui.logo({ harness = s.agent, state = s.state }) else ui.box({ w = 8, h = 8, radius = 4, fill = state_ink })
		about = joined({ s.delegation_role and s.delegation_role.name, rules.harness(s, read) })
		local needs = needs_of(s, read)
		said, ink = if needs and not needs.asks then needs.said else row.SPOKEN[s.state] or s.state, if needs and not needs.asks then needs.ink else state_ink
		local since = held(s.state_since)
		said = if since then said .. " " .. since else said
		mark = s.delegation_role and row.role_mark(s.delegation_role, role_ink(s.delegation_role))
	else
		local entry = link.closed
		local harness = read.value("harnesses", entry.agent)
		face = ui.box({ w = 8, h = 8, radius = 4, border = "muted" })
		about = joined({ link.role and link.role.name, if harness then harness.name else entry.agent, entry.id })
		local since = held(entry.closed_at)
		said = if since then "closed " .. since else "closed"
		mark = link.role and row.role_mark(link.role, "text-3")
	end
	local meta = {}
	add(meta, mark)
	table.insert(meta, ui.text(about, { size = 12, color = "text-3", truncate = true, shrink = true }))
	return ui.row({ gap = 8, align = "start", minW = 0 }, {
		ui.row({ w = 18, h = 18, align = "center" }, { face }),
		ui.col({ grow = 1, minW = 0, gap = 4 }, {
			ui.text(link_name(link, read), { key = key .. ".name", size = 13, weight = "semibold", color = "text", wrap = true }),
			ui.row({ key = key .. ".about", gap = 4, align = "center", minW = 0 }, meta),
		}),
		ui.text(said, { key = key .. ".state", size = 12, color = ink, noWrap = true }),
	})
end

local function details(surface: string, rows, picked: number, pinned: boolean, read)
	local key = surface .. ".picked"
	local parts, routed, leads = {}, false, false
	local function steady(part: (string, any) -> any?)
		local shown, some = {}, false
		for at, it in rows do
			local made = part(if at == picked then key else surface .. ".room." .. at, it.link)
			some = some or made ~= nil
			table.insert(shown, if at == picked then 1 else #shown + 1, made or ui.box({}))
		end
		add(parts, some and ui.steady({}, shown))
	end
	for _, it in rows do
		routed = routed or (it.link.live ~= nil and it.link.live.agent ~= "shell")
		leads = leads or #goes(it.link, read) > 0
	end
	steady(function(room, link)
		return who(room, link, read)
	end)
	if routed and routes(read) then
		steady(function(room, link)
			local s = link.live
			return if s and s.agent ~= "shell" then routing_line(room, s, read) else nil
		end)
	end
	steady(function(room, link)
		local doing = if link.live then link.live.activity elseif link.closed then link.closed.branch else nil
		return if doing and trimmed(doing) ~= "" then ui.text(doing, { key = room .. ".doing", size = 13, color = "text-2", wrap = true, maxLines = 2 }) else nil
	end)
	local buttons = {}
	for _, go in goes(rows[picked].link, read) do
		table.insert(buttons, go_button(key, go, pinned))
	end
	add(parts, leads and ui.row({ key = key .. ".goes", h = 26, gap = 4, align = "center", minW = 0 }, buttons))
	return ui.col({ key = key, gap = 8, minW = 0 }, parts)
end

local function tree_lines(depths: { number }, at: number, picked: boolean)
	local depth = depths[at]
	local function goes_on(level: number): boolean
		for later = at + 1, #depths do
			if depths[later] < level then
				return false
			elseif depths[later] == level then
				return true
			end
		end
		return false
	end
	local function under_lead(level: number): number
		return 8 + 12 * level + 7.5
	end
	local lines = {}
	if depth == 0 then
		return lines
	end
	for level = 1, depth - 1 do
		add(lines, goes_on(level) and ui.box({ w = 1, h = 32, fill = "border-hover", pin = { left = under_lead(level - 1), top = 0 } }))
	end
	local turn = under_lead(depth - 1)
	table.insert(lines, ui.box({ w = 1, h = if goes_on(depth) then 32 else 16, fill = "border-hover", pin = { left = turn, top = 0 } }))
	table.insert(lines, ui.box({ w = under_lead(depth) - 4 - 2 - turn, h = 1, fill = "border-hover", pin = { left = turn, top = 16 } }))
	return lines
end

local function select_agent(id: string)
	show_peek(nil)
	open_agent(id)
end

local function tree_row(surface: string, of: string, rows, depths, at: number, picked: boolean, read)
	local item = rows[at]
	local link = item.link
	local key = surface .. ".agent." .. (at - 1)
	local name = link_name(link, read)
	local shown = name
	for up = at - 1, 1, -1 do
		if depths[up] < depths[at] then
			local above = link_name(rows[up].link, read)
			local rest = if string.sub(name, 1, #above) == above then string.sub(name, #above + 1) else ""
			shown = if utf8.len(rest) > 1 and string.find(rest, "^[-_/]") then rest else name
			break
		end
	end
	local parts = tree_lines(depths, at, picked)
	if picked then
		table.insert(parts, row.wash("accent", 0.12, 6))
		table.insert(parts, ui.box({ w = 2, h = 16, radius = 1, fill = "brand", pin = { left = 0, top = 8 } }))
	end
	local s, label, aside, mark = link.live, nil, nil, nil
	if s then
		local current = s.id == of
		label = name .. " · " .. (if s.delegation_role then s.delegation_role.name else rules.harness(s, read)) .. (if current then " · current" else "")
		table.insert(parts, ui.box({ w = 8, h = 8, radius = 4, fill = row.INK[s.state] or "text-3" }))
		table.insert(parts, ui.text(shown, { key = key .. ".title", size = 13, weight = if picked then "semibold" else nil, color = "text", truncate = true, shrink = true, grow = 1 }))
		add(parts, current and not picked and ui.row({ h = 18, px = 6, radius = 4, border = "accent", align = "center" }, {
			ui.text("HERE", { key = key .. ".here", label = "here", size = 12, weight = "semibold", mono = true, color = "accent" }),
		}))
		local needs = needs_of(s, read)
		add(parts, needs and pill(key .. ".needs", needs.said, needs.ink))
		mark = s.delegation_role and row.role_mark(s.delegation_role, role_ink(s.delegation_role))
	else
		local since = held(link.closed.closed_at)
		local closed = if since then "closed " .. since else "closed"
		local harness = read.value("harnesses", link.closed.agent)
		label = name .. " · " .. (if link.role then link.role.name elseif harness then harness.name else link.closed.agent) .. " · " .. closed
		table.insert(parts, ui.box({ w = 8, h = 8, radius = 4, border = "muted" }))
		table.insert(parts, ui.text(shown, { key = key .. ".title", size = 13, weight = if picked then "semibold" else nil, color = if picked then "text" else "text-2", truncate = true, shrink = true, grow = 1 }))
		aside = ui.text(closed, { size = 12, color = "text-3", noWrap = true })
		mark = link.role and row.role_mark(link.role, "text-3")
	end
	add(parts, aside)
	table.insert(parts, ui.row({ w = 16, center = true }, { mark }))
	return ui.box({
		key = key, h = 32, pl = 8 + 12 * item.depth + 8, pr = 8, gap = 8, align = "center", radius = 6, hover = "hover",
		role = "listitem", label = label, selected = picked,
		onHover = function(event)
			if event.entered and peeked() then
				pick(link.id)
			end
		end,
		onPress = s and function()
			select_agent(s.id)
		end,
	}, parts)
end

local VIM = { h = "left", j = "down", k = "up", l = "right" }

local function picked_at(rows, of: string): number
	local picked, current = view("peek", HERE, "picked"), 1
	for at, it in rows do
		if it.link.id == picked then
			return at
		end
		current = if it.link.id == of then at else current
	end
	return current
end

local function peek_key(event)
	local peek = peeked()
	if peek == nil then
		return
	end
	local read = from_attn.read
	local rows = chain_tree(peek.id, read)
	if #rows == 0 then
		return
	end
	local depths = {}
	for at, it in rows do
		depths[at] = it.depth
	end
	local at = picked_at(rows, peek.id)
	local to = at
	local name = string.lower(event.name)
	name = (rules.setting(read, "vim_mode_enabled") and VIM[name]) or name
	if name == "up" then
		to = math.max(at - 1, 1)
	elseif name == "down" then
		to = math.min(at + 1, #rows)
	elseif name == "home" then
		to = 1
	elseif name == "end" then
		to = #rows
	elseif name == "left" then
		for up = at - 1, 1, -1 do
			if depths[up] < depths[at] then
				to = up
				break
			end
		end
	elseif name == "right" then
		to = if depths[at + 1] == depths[at] + 1 then at + 1 else at
	elseif name == "enter" then
		local live = rows[at].link.live
		if live then
			return select_agent(live.id)
		end
	else
		for _, go in goes(rows[at].link, read) do
			if go.letter == name and go.press then
				show_peek(nil)
				return go.press()
			end
		end
	end
	pick(rows[to].link.id)
end

local function row_of(id: string, read): string
	local s = read.value("sessions", id)
	local group = s and groups.of(s, read, rules.band(s, read))
	local list = if group == groups.TURN then "queue.turns"
		elseif group == groups.RUNS or group == groups.FINISHED then "queue.runs.list"
		else "queue.groups"
	return list .. "/" .. id
end

local function peek_popover(peek)
	local read = from_attn.read
	local surface = peek.row .. ".chain.popover"
	local rows, earlier = chain_tree(peek.id, read)
	if #rows == 0 then
		return nil
	end
	local depths, need = {}, 0
	for at, it in rows do
		depths[at] = it.depth
		need += if it.link.live and needs_of(it.link.live, read) then 1 else 0
	end
	local picked = picked_at(rows, peek.id)
	local lone = #rows == 1
	local sections = { ui.col({ px = 12, gap = 12 }, { details(surface, rows, picked, peek.pinned == true, read) }) }
	local body = {}
	add(body, earlier and ui.text("Started by " .. earlier .. ", which attn cannot show.", { key = surface .. ".earlier", size = 12, color = "text-3" }))
	if not lone then
		local tree = {}
		for at = 1, #rows do
			table.insert(tree, tree_row(surface, peek.id, rows, depths, at, at == picked, read))
		end
		table.insert(body, ui.col({ key = surface .. ".agents", role = "list", label = "Agents in delegation chain" }, tree))
	end
	if #body > 0 then
		table.insert(sections, ui.col({ px = 12 }, { ui.box({ h = 1, fill = "border" }) }))
		table.insert(sections, ui.col({ key = surface .. ".body", px = 12, gap = 12 }, body))
	end
	local hints = {}
	if peek.pinned then
		if not lone then
			local caps = { "↑", "↓", "←", "→" }
			if rules.setting(read, "vim_mode_enabled") then
				for _, letter in { "h", "j", "k", "l" } do
					table.insert(caps, letter)
				end
			end
			table.insert(hints, keys_hint(caps, "move"))
		end
		add(hints, rows[picked].link.live and keys_hint({ "↵" }, "open"))
	else
		local keys = keys_of("session.details")
		add(hints, keys and keys_hint(caps_of(keys), "use the keyboard"))
	end
	if #hints > 0 or need > 0 then
		table.insert(hints, ui.spacer())
		add(hints, need > 0 and ui.text(need .. " need you", { key = surface .. ".needs", size = 12, color = "waiting", noWrap = true }))
		table.insert(sections, ui.col({ px = 12, gap = 12 }, {
			ui.box({ h = 1, fill = "border" }),
			ui.row({ key = surface .. ".actions", gap = 12, align = "center" }, hints),
		}))
	end
	local face = ui.col({ py = 12, gap = 12, minW = 0 }, sections)
	if peek.pinned then
		local bound = { { "Up", "previous agent" }, { "Down", "next agent" }, { "Home", "first agent" }, { "End", "last agent" }, { "Left", "its dispatcher" }, { "Right", "its first delegate" }, { "Enter", "open the agent" }, { "p", "open its pull request" } }
		if rules.setting(read, "vim_mode_enabled") then
			for letter, arrow in VIM do
				table.insert(bound, { letter, arrow })
			end
		end
		face = ui.keys({ key = surface .. ".keys", keys = bound, onKey = peek_key }, { face })
	end
	return ui.popover({
		key = surface, anchor = row_of(peek.id, read), open = true, side = "right", align = "start", gap = 4, w = PEEK_W, label = "Delegation chain",
		onHover = function(event)
			if event.entered then
				peek_stays()
			else
				peek_soon_closes()
			end
		end,
		onDismiss = if peek.pinned then function()
			show_peek(nil)
		end else nil,
	}, { face })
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
	peeked = function(id: string): { opened: true?, picked: true? }?
		return store.read.value("peek", HERE, "rows", id)
	end,
	peek = function(s, row_key: string, entered: boolean)
		local peek = peeked()
		if peek and peek.pinned then
			return
		elseif entered then
			peek_stays()
			if not (peek and peek.row == row_key) then
				show_peek({ id = s.id, row = row_key })
			end
		elseif peek and peek.row == row_key then
			peek_soon_closes()
		end
	end,
	chain = function(s, row_key: string)
		peek_stays()
		local peek = peeked()
		if peek and peek.pinned and peek.row == row_key then
			show_peek(nil)
		else
			show_peek({ id = s.id, row = row_key, pinned = true })
			attn.focus(row_key .. ".chain.popover.keys")
		end
	end,
}

local head: (string) -> any
local agents = from_attn.list("sessions", {
	order = function(s, read)
		local band = rules.band(s, read)
		local group = groups.of(s, read, band)
		local section = group and section_for(s, read, group)
		return if section then { section, table.unpack(rules.sort(s, read, band)) } else nil
	end,
	row = function(s, read, at)
		if not on_desktop(read) then
			local name = rules.name_of(s, read)
			return ui.row({
				key = s.id, h = 28, px = 8, gap = 6, align = "center", radius = 6, hover = "hover",
				fill = if at.selected then "selected" else nil, role = "listitem", label = "Open " .. name,
				onPress = function()
					open_agent(s.id)
				end,
			}, { row.dot(s, read), ui.text(name, { size = 13, color = "text", truncate = true, shrink = true }) })
		end
		return row.agent(s, read, at, does)
	end,
	head = function(section)
		if not on_desktop(from_attn.read) then
			return ui.box({})
		end
		return ui.row({ pt = if groups.holds_agents(base_section(section)) then 16 else 0 }, { head(section) })
	end,
})

local function none()
	return ui.box({})
end

local tally = from_attn.list("sessions", {
	order = function(s, read)
		local band = rules.band(s, read)
		if band == "turn" and rules.offline(s, read) then
			band = "away"
		end
		return if band == "turn" or band == "away" or band == "working" or band == "snoozed" then { band .. " " .. rules.role(s) } else nil
	end,
	row = none,
})

local turns_on = from_attn.list("sessions", {
	order = function(s, read)
		local here = rules.band(s, read) == "turn" and not rules.offline(s, read) and read.value("placements", s.id)
		return if here then { here.desktop } else nil
	end,
	row = none,
})

local crew_sessions = from_attn.list("sessions", {
	order = function(s, read)
		return if rules.member_of(s, read) or s.chief_of_staff then { "crew", s.id } else nil
	end,
	row = none,
})

chained = from_attn.list("sessions", {
	order = function(s)
		local in_chain = s.dispatcher_session_id ~= nil
			or (s.dispatcher ~= nil and s.dispatcher ~= "")
			or s.delegation_role ~= nil
			or s.party_dispatched == true
			or (s.closed_dispatchers ~= nil and #s.closed_dispatchers > 0)
		return if in_chain then { "chain", s.id } else nil
	end,
	row = none,
})

local function role_state()
	local raw = chosen_roles()
	local by_role, present, total, matched = {}, {}, 0, 0
	for _, role in rules.ROLES do
		local turn = tally:count("turn " .. role.key) + tally:count("away " .. role.key)
		local work, rest = tally:count("working " .. role.key), tally:count("snoozed " .. role.key)
		local count = turn + work + rest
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

local desktops = from_attn.list("desktops", {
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
	local _, _, _, roles, prefix = role_state()
	local first = nil
	for _, s in if roles then agents:items(prefix .. groups.TURN) else {} do
		first = first or (not rules.offline(s, from_attn.read) and s or nil)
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
		needing += if rules.run_needs_you(s, from_attn.read) then 1 else 0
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
	local base = base_section(section)
	if base == groups.TURN then
		return waiting_head()
	elseif base == groups.RUNS then
		return automations_head()
	elseif base == groups.FINISHED then
		local words = plural(agents:count(section), "finished run", "finished runs")
		return ui.row({
			key = "sidebar.automations.finished", h = 32, grow = 1, px = 8, gap = 8, align = "center", radius = 6,
			hover = "hover", role = "button", label = words,
			onPress = function()
				toggle("finished")
			end,
		}, { caret(is_open("finished")), ui.text(words, { size = 12, color = "text-3", truncate = true, shrink = true }) })
	end
	local folded = view("view", "folded") or {}
	return groups.head(base, agents:count(section), not folded[groups.key(base)], function()
		local now = table.clone(folded)
		now[groups.key(base)] = if now[groups.key(base)] then nil else true
		keep_view("folded", if next(now) then now else nil)
	end)
end

local function open_key(event)
	open_agent(event.key)
end

local function critical(): any
	local count = from_attn.read.value("notifications", "critical") or 0
	if count == 0 then
		return nil
	end
	local title = from_attn.read.value("notifications", "critical_title") or "Critical notification"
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
	for _, d in from_attn.read.value("desktops") or {} do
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
	local read = from_attn.read
	local parts = {}
	local face = capsule({ key = key, hover = "hover" })
	if chief and phase and SETUP[phase] then
		return setup_pill(key, name, phase)
	end
	if s then
		local strong = rules.active(s, read) or rules.needs_you(s, read)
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
		return surface(face, parts, if rules.active(s, read) then "current" else "elevated")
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
	local read = from_attn.read
	local roster, pills, covered = {}, {}, {}
	for member, m in read.value("crew") or {} do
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
		local s = (it.m.session and read.value("sessions", it.m.session)) or live[it.member]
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

local function role_chips(by_role, present, total: number, roles: any?): any
	if #present <= 1 then
		return nil
	end
	local function chip(key: string, said: string, lit: boolean, face, press)
		return surface(capsule({ key = key, hover = "hover", role = "button", label = said, help = said, selected = lit, onPress = press }), { face }, if lit then "current" else "quiet")
	end
	local chips = {
		chip("queue.chip.all", "All " .. total, roles == nil, ui.text("All", { size = 12, color = if roles == nil then "text" else "text-3" }), function()
			keep_view("roles", nil)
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
			keep_view("roles", if all or next(chosen) == nil then nil else chosen)
		end))
	end
	return ui.row({ key = "queue.chips", role = "list", label = "Filter by role", wrap = true, gap = 4, py = 4 }, chips)
end

local function agents_toggle(working: number, snoozed: number, more_open: boolean)
	local more = working + snoozed
	local words = if more == 0 then "No more agents" else plural(more, "more agent", "more agents")
	local face = { caret(more_open), ui.text(if more == 0 then "NO MORE AGENTS" else more .. " MORE", { size = 12, weight = "semibold", mono = true, tracking = 1, color = "text-3", shrink = true, truncate = true }) }
	local summary = {}
	add(summary, working > 0 and working .. " working")
	add(summary, snoozed > 0 and snoozed .. " snoozed")
	if not more_open and #summary > 0 then
		table.insert(face, ui.text(table.concat(summary, " · "), { key = "queue.agents-counts", size = 12, color = "text-3", shrink = true, truncate = true }))
	end
	table.insert(face, ui.box({ grow = 1 }))
	return ui.row({
		key = "queue.agents-toggle", h = 24, px = 4, gap = 6, align = "center", radius = 4, hover = "hover",
		role = "button", label = words, help = "Show every agent in this profile",
		onPress = function()
			toggle("agents")
			if more_open then
				attn.setText("queue.filter.field", "")
				keep("filter", "text", nil)
			else
				attn.focus("queue.filter.field")
			end
		end,
	}, face)
end

local function step_back()
	if (view("filter", HERE, "text") or "") == "" then
		return keep("lists", "agents", nil)
	end
	attn.setText("queue.filter.field", "")
	attn.focus("queue.filter.field")
	keep("filter", "text", nil)
end

local function filter_field(turn_section: string)
	return ui.row({ key = "queue.filter", h = 32, mt = 4, align = "center" }, {
		ui.field({
			key = "queue.filter.field", label = "Filter agents", placeholder = "filter agents", keys = { "Down", "Escape" },
			onChange = function(event)
				keep("filter", "text", event.text)
			end,
			onKey = function(event)
				if event.name ~= "Escape" then
					return attn.focus(if agents:count(turn_section) > 0 then "queue.turns" else "queue.groups")
				end
				step_back()
			end,
		}),
	})
end

local function word_char(text: string): boolean
	return utf8.len(text) == 1 and (text:byte() >= 128 or text:match("^%w") ~= nil)
end

local function typing(key: string, child, more_open: boolean)
	if not more_open then
		return child
	end
	return ui.keys({
		key = key .. ".typing",
		keys = { { "Escape", "clear the filter or close the list" } },
		onKey = step_back,
		onText = function(event)
			if event.paste or not word_char(event.text) then
				return
			end
			attn.appendText("queue.filter.field", event.text)
			attn.focus("queue.filter.field")
			keep("filter", "text", attn.text("queue.filter.field"))
		end,
	}, { child })
end

local function desktop_strip()
	local read = from_attn.read
	local from, to = read.value("drag", "from"), read.value("drag", "to")
	local waiting, asking = {}, {}
	for _, desktop in turns_on:sections() do
		waiting[desktop] = true
	end
	for id in read.value("open_asks") or {} do
		local here = read.value("placements", id)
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
	for _, d in read.value("desktops") or {} do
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

-- attn's own: session_menu.rs and snooze.rs at 216, crew.rs at 200
local WIDE_MENU, MEMBER_MENU = 216, 200

local function popup(key: string, width: number?, label: string, title: string?, items, note: string?, pick)
	return ui.menu({
		key = key, anchor = menu.anchor, open = true, width = width, label = label, title = title, items = items, note = note,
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
	return popup("session.menu", nil, "Actions for " .. name, nil, items, nil, function(key: string, picked)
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
	return popup("session.menu.phones", WIDE_MENU, "Phone notifications for " .. rules.name_of(s, read), "Phone notifications", items, nil, function(key: string, picked)
		if levels[key] then
			run("session.phoneNotifications", { id = s.id, level = levels[key], ["until"] = soon[key] })
		else
			open_menu("session", s, picked.anchor)
		end
	end)
end

local function snooze_menu()
	local s, waits = menu.s, menu.kind == "wait"
	local name = rules.name_of(s, from_attn.read)
	local title = if waits then "Wait " .. name .. " until" else "Snooze " .. name
	local items = {}
	for _, choice in CHOICES do
		table.insert(items, { key = choice[1], label = choice[2], detail = choice[3] and from_attn.read.timeLabel(later(menu.opened, choice[3])) })
	end
	if not waits then
		table.insert(items, { separator = true })
		table.insert(items, { key = "wait", label = "Wait until…" })
	end
	local note = "↑ ↓ choose · ↵ " .. (if waits then "wait" else "snooze") .. " · esc cancel"
	return popup(if waits then "snooze.menu.wait" else "snooze.menu.snooze", WIDE_MENU, title, title, items, note, function(key: string, picked)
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
	return popup("crew-member-menu", MEMBER_MENU, "Actions for " .. menu.name, nil, items, nil, function(key: string)
		run(if key == "route" then "chief.setup" elseif key == "details" then "crew.details" else "crew.start", { member = member })
	end)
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

local function list(key: string, sections: { string }, folded: { string }?)
	return ui.list({ key = key, from = agents, sections = sections, folded = folded, scrollY = false, rowHeight = 32, onOpen = open_key })
end

local kept_filter = view("filter", HERE, "text")
if kept_filter then
	task.defer(function()
		if attn.text("queue.filter.field") == "" then
			attn.setText("queue.filter.field", kept_filter)
		end
	end)
end

local GAP = 16 -- attn's sidebar puts Space::S16 between its sections (sidebar/queue_view.rs section_gap)

return {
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
			table.insert(children, ui.list({ key = "agents", from = agents, sections = sections, onOpen = open_key }))
			return ui.col({ key = "sessions", grow = 1, minH = 0, py = 6 }, children)
		end
		local more_open, finished_open = is_open("agents"), is_open("finished")
		local queue = {}
		local chips = role_chips(by_role, present, total, active)
		if chips then
			table.insert(queue, chips)
			table.insert(queue, ui.box({ h = GAP }))
		end
		if agents:count(turn_section) > 0 then
			table.insert(queue, ui.well({ key = "queue.waiting-well" }, { typing("queue.turns", list("queue.turns", { turn_section }), more_open) }))
		else
			table.insert(queue, waiting_head())
		end
		table.insert(queue, ui.box({ h = GAP }))
		table.insert(queue, agents_toggle(working, snoozed, more_open))
		if more_open then
			local held, base_held = held_agent_sections(prefix)
			table.insert(queue, filter_field(turn_section))
			if #held == 0 then
				table.insert(queue, ui.text("Nobody else.", { key = "queue.empty.working", size = 12, color = "muted", px = 8, py = 6 }))
			end
			local folded_base = groups.folded(base_held, view("view", "folded"))
			local folded = if prefix == "" then folded_base else {}
			if prefix ~= "" then
				for _, section in folded_base do
					table.insert(folded, prefix .. section)
				end
			end
			table.insert(queue, typing("queue.groups", list("queue.groups", held, folded), more_open))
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
		local peek = peeked()
		add(column, peek and peek_popover(peek))
		return ui.col({ key = "sidebar", grow = 1, minH = 0, role = "region", label = "Sidebar" }, column)
	end,
}
