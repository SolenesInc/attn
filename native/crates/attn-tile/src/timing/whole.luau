--!strict
-- The other mechanism in D4: one function over the whole list, in a worker. The worker keeps its
-- own copy of the data, takes changes, and gives back the whole order.
local data = {}

local function put(path, value)
	local t = data
	for i = 1, #path - 1 do
		local p = path[i]
		local n = t[p]
		if type(n) ~= "table" then
			n = {}
			t[p] = n
		end
		t = n
	end
	t[path[#path]] = value
end

local RANK = { boolean = 0, number = 1, string = 2 }

local function before(a, b): boolean
	local x, y = a.k, b.k
	for i = 1, math.max(#x, #y) do
		local p, q = x[i], y[i]
		if p ~= q then
			if p == nil then
				return true
			elseif q == nil then
				return false
			end
			local tp, tq = type(p), type(q)
			if tp ~= tq then
				return RANK[tp] < RANK[tq]
			elseif tp == "boolean" then
				return not p
			end
			return p < q
		end
	end
	return false
end

local function sorted(items)
	table.sort(items, before)
	local keys = table.create(#items)
	for i, it in items do
		keys[i] = it.id
	end
	return keys
end

local function sessionKey(s, attn, now)
	local settings = attn.settings
	if s.command_terminal or s.automations_queue then
		return nil
	end
	local here = attn.placements[s.id]
	if not here and not (s.hidden and settings.queue_mode_enabled and settings.queue_show_hidden_sessions) then
		return nil
	end
	if s.crew_member and not settings.queue_crew_enabled then
		return { "crew", s.crew_member, s.id }
	end
	if s.parent_session_id and here then
		local parent = attn.placements[s.parent_session_id]
		if parent and parent.desktop == here.desktop then
			return nil
		end
	end
	if s.turn_snoozed_until and s.turn_snoozed_until > now then
		return { "snoozed", s.turn_snoozed_until, s.id }
	end
	if s.turn_owed then
		local machine = attn.machines[s.host or "local"]
		local offline = machine ~= nil and machine.reachable == false
		return { "turns", if offline then 1 else 0, if s.priority then 0 else 1, s.turn_opened_at or "", s.id }
	end
	local desktop = here and attn.desktops[here.desktop]
	return { "settled", if desktop then desktop.order_key else "~", if here then here.order else 0, s.id }
end

local function newest_first(at: string): number
	return -(tonumber((string.gsub(at, "%D", ""))) or 0)
end

local function chatKey(c)
	local at = ""
	for _, m in c.messages do
		if m.at > at then
			at = m.at
		end
	end
	return { if c.muted then "muted" else "chats", newest_first(at), c.id }
end

local function sessions(now)
	local attn = data.attn
	local items = {}
	for id, s in attn.sessions do
		local k = sessionKey(s, attn, now)
		if k then
			table.insert(items, { k = k, id = id })
		end
	end
	return sorted(items)
end

local function chats(open)
	local items = {}
	for id, c in data.glance.chats do
		table.insert(items, { k = chatKey(c), id = id })
	end
	local inside = {}
	for id, m in data.glance.chats[open].messages do
		table.insert(inside, { k = { "messages", newest_first(m.at), m.id }, id = id })
	end
	return { sorted(items), sorted(inside) }
end

return {
	put = put,
	sessions = sessions,
	chats = chats,
	render = function()
		return nil
	end,
}
