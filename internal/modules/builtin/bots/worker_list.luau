--!strict
local ui = require("@rune/ui")
local store = require("@attn/store")
local from_attn = store.of("attn")
local attn = require("@attn/attn")
local pages = require("./worker_pages")
local shared = require("./worker")

local SECTIONS = {
	{ id = "needs", label = "Needs you" },
	{ id = "working", label = "Working" },
	{ id = "earlier", label = "Earlier" },
}
local SECTION_OF = { asks = "needs", working = "working", rests = "working", done = "earlier", failed = "earlier" }
local DAY_S = 86400

type Group = {
	key: string,
	title: string,
	workers: { shared.Worker }, -- the newest first
	of_a_routine: boolean,
	in_all: number, -- how many workers it has, also those not read yet
	at: string,
}

local unfolded: { [string]: boolean } = {}
local request_titles: { [string]: string } = {}
local draws = 0
local can_search = false
local last_in_sight = 0
-- The next older workers load when fewer lines than these are left below.
local LINES_AHEAD = 20

local function words_searched(): string
	return (string.gsub(attn.text("workers.search"), "^%s*(.-)%s*$", "%1"))
end

local function newest_first(a: shared.Worker, b: shared.Worker): boolean
	return if a.created_at == b.created_at then a.id > b.id else a.created_at > b.created_at
end

-- Names each group after the bot's request.
local function name_requests(entries: { any }, asks: boolean)
	local ids = {}
	for _, entry in entries do
		if entry.workers and entry.title == "" and not request_titles[entry.key] and #ids < 200 then
			table.insert(ids, entry.key)
		end
	end
	-- An ask for none keeps its place among the calls, see pages.find.
	if asks then
		table.sort(ids)
		local found = from_attn.read.seeds({ ids = ids, first = 200 })
		for _, seed in if found then found.seeds else {} do
			request_titles[seed.id] = seed.title
		end
	end
	for _, entry in entries do
		if entry.workers and entry.title == "" then
			entry.title = request_titles[entry.key] or ""
		end
	end
end

-- The newest start while one of them is not done, else the newest end.
local function time_of(workers: { shared.Worker }): string
	local done = shared.is_over(shared.group_kind(workers))
	local newest = ""
	for _, worker in workers do
		local at = if done then worker.closed_at else worker.created_at
		newest = if at > newest then at else newest
	end
	return newest
end

local function at_of(entry: any): string
	return if entry.workers then entry.at elseif entry.busy then entry.created_at else entry.closed_at
end

local function key_of(entry: any): string
	return entry.key or entry.id
end

-- The groups, and the workers that stand alone. A worker alone has no group around it, which saves memory for thousands.
local function entries_of(found: pages.Found, searched: boolean): { any }
	local entries: { [string]: any } = {}
	for id, worker in found.workers do
		local routine = if searched then nil else found.routines[found.routine_of[id]]
		local in_all = if routine then found.totals[routine.id] or 1 else 1
		local top = shared.top_of(found.workers, worker)
		local key = if searched then id elseif routine then "routine-" .. routine.id else top.part_of or top.id
		local entry = entries[key]
		if not entry and in_all == 1 then
			entries[key] = worker
		elseif not entry or not entry.workers then
			entries[key] = {
				key = key,
				title = if routine then routine.name else "",
				workers = if entry then { entry, worker } else { worker },
				of_a_routine = routine ~= nil,
				in_all = in_all,
				at = "",
			}
		else
			table.insert(entry.workers, worker)
		end
	end
	local all = {}
	for key, entry in entries do
		if entry.workers then
			table.sort(entry.workers, newest_first)
			entry.at = time_of(entry.workers)
			entry.in_all = math.max(entry.in_all, #entry.workers)
			if not entry.of_a_routine and found.workers[key] then
				entry.title = found.workers[key].title
			end
		end
		table.insert(all, entry)
	end
	table.sort(all, function(a, b)
		local a_at, b_at = at_of(a), at_of(b)
		return if a_at == b_at then key_of(a) > key_of(b) else a_at > b_at
	end)
	name_requests(all, not found.anew)
	return all
end

local function instant(at: string): number
	local year, month, day, hour, minute, second = string.match(at, "^(%d+)-(%d+)-(%d+)T(%d+):(%d+):(%d+)")
	return os.time({
		year = tonumber(year) :: number,
		month = tonumber(month) :: number,
		day = tonumber(day) :: number,
		hour = tonumber(hour),
		min = tonumber(minute),
		sec = tonumber(second),
	})
end

local function time_label(from: string, done: boolean): string
	local ago = from_attn.read.since(from .. "Z")
	if not done then
		local minutes = math.max(1, ago // 60)
		return if minutes < 60
			then minutes .. " min"
			elseif minutes < 1440 then minutes // 60 .. " h"
			else minutes // 1440 .. " d"
	end
	local at = instant(from)
	local now = at + ago
	local function day(when: number): string
		return os.date("%Y-%m-%d", when)
	end
	if day(at) == day(now) then
		return os.date("%H:%M", at)
	elseif day(at) == day(now - DAY_S) then
		return "Yesterday"
	end
	local format = if os.date("%Y", at) == os.date("%Y", now) then "%b %d" else "%b %d, %Y"
	return (string.gsub(os.date(format, at), " 0", " "))
end

local function oldest_ask(worker: shared.Worker): (string?, any?)
	local id: string?, oldest: any? = nil, nil
	for each, ask in from_attn.read.value("asks") or {} do
		if ask.session == worker.agent and (not oldest or ask.created_at < oldest.created_at) then
			id, oldest = each, ask
		end
	end
	return id, oldest
end

local function says(worker: shared.Worker): string
	if worker.asks then
		local _, ask = oldest_ask(worker)
		return if ask then ask.subject else worker.says
	end
	return worker.says
end

local function open(worker: shared.Worker, bot: any)
	local ask = if worker.asks then oldest_ask(worker) else nil
	if ask then
		attn.run("asks.show", { id = ask })
	else
		shared.open(worker, bot.session_id)
	end
end

local function quiet(text: string, props: { [string]: any }?): any
	local all: { [string]: any } = { size = 12, color = "text-3" }
	for prop, value in props or {} :: any do
		all[prop] = value
	end
	return ui.text(text, all)
end

local function spoken(...: string): string
	local parts = {}
	for _, part in { ... } do
		if part ~= "" then
			table.insert(parts, part)
		end
	end
	return table.concat(parts, ", ")
end

local function row(key: string, mark: any, title: { any }, line: string, time: string, press: any): any
	local props = { key = key, role = "button", focusable = true, gap = 8, px = 16, py = 6, align = "start", hover = "elevated" }
	for prop, value in press do
		props[prop] = value
	end
	return ui.row(props, {
		mark,
		ui.col({ grow = 1, shrink = true, minW = 0, gap = 1 }, {
			ui.row({ gap = 8, align = "center" }, title),
			if line ~= "" then quiet(line, { truncate = true }) else nil,
		}),
		quiet(time, { noWrap = true, lineHeight = 20 }),
	})
end

local function name(title: string): any
	return ui.text(title, { size = 14, weight = "medium", color = "text", truncate = true, shrink = true, minW = 0 })
end

local function lone(worker: shared.Worker, bot: any): any
	local kind, line, time = shared.kind_of(worker), says(worker), time_label(at_of(worker), not worker.busy)
	return row("worker." .. worker.id, shared.mark(kind), { name(worker.title) }, line, time, {
		label = spoken(shared.label(kind), worker.title, line, time),
		onPress = function()
			open(worker, bot)
		end,
	})
end

local function kind_of(entry: any): shared.Kind
	if not entry.workers then
		return shared.kind_of(entry)
	end
	local group: Group = entry
	local kind = shared.group_kind(group.workers)
	return if group.of_a_routine and shared.is_over(kind) then shared.kind_of(group.workers[1]) else kind
end

local function several(group: Group): any
	local is_open = unfolded[group.key] == true
	local kind = kind_of(group)
	local count = shared.count(group.workers, group.in_all, group.of_a_routine)
	local time = time_label(group.at, shared.is_over(kind))
	local line = if group.of_a_routine then says(group.workers[1]) else ""
	return row("workers." .. group.key, shared.mark(kind), {
		name(group.title),
		quiet(count, { noWrap = true }),
		ui.icon("chevron-down", { size = "small", color = "text-3", rotate = if is_open then 180 else 0 }),
	}, line, time, {
		label = spoken(shared.label(kind), group.title, count, line, time),
		expanded = is_open,
		onPress = function()
			unfolded[group.key] = not is_open
		end,
	})
end

local function member(worker: shared.Worker, bot: any): any
	local kind, line = shared.kind_of(worker), says(worker)
	return ui.row({
		key = "worker." .. worker.id,
		role = "button",
		label = spoken(shared.label(kind), worker.title, line),
		focusable = true,
		gap = 8,
		pl = 44,
		pr = 16,
		py = 4,
		align = "center",
		hover = "elevated",
		onPress = function()
			open(worker, bot)
		end,
	}, {
		shared.mark(kind, true),
		ui.text(worker.title, { size = 13, color = "text", w = 160, truncate = true }),
		quiet(line, { grow = 1, shrink = true, minW = 0, truncate = true }),
	})
end

local function heading(section: any): any
	return ui.row({ px = 16, pt = 12, pb = 4 }, {
		ui.text(section.label, { size = 12, weight = "semibold", color = "text-3", role = "heading" }),
	})
end

local function line_key(line: any): string
	if line.heading then
		return line.key
	elseif line.workers then
		return "workers." .. line.key
	end
	return "worker." .. (line.member or line).id
end

local function draw_line(line: any, bot: any): any
	if line.heading then
		return heading(line.heading)
	elseif line.workers then
		return several(line)
	elseif line.member then
		return member(line.member, bot)
	end
	return lone(line, bot)
end

local function lines_of(entries: { any }): { any }
	local lines = {}
	for _, section in SECTIONS do
		local headed = false
		for _, entry in entries do
			if SECTION_OF[kind_of(entry)] == section.id then
				if not headed then
					headed = true
					-- The list keeps its first line in place. That one has the same key always, so a list at its top stays there.
					table.insert(lines, { heading = section, key = "workers.head" .. (if #lines > 0 then "." .. section.id else "") })
				end
				table.insert(lines, entry)
				for _, worker in if entry.workers and unfolded[entry.key] then entry.workers else {} do
					table.insert(lines, { member = worker })
				end
			end
		end
	end
	return lines
end

local function note(key: string, text: string): any
	return ui.row({ px = 16, py = 12 }, { ui.text(text, { key = key, size = 13, color = "text-2", role = "status" }) })
end

local function failure(): any
	return ui.row({ key = "workers.failed", px = 16, py = 12, gap = 10, align = "center" }, {
		ui.text("Could not load workers.", { size = 13, color = "error", role = "status" }),
		ui.button({ key = "workers.retry", label = "Retry", onPress = pages.search_again }),
	})
end

local function wants_older(lines: number): boolean
	return pages.can_read_on() and last_in_sight + LINES_AHEAD > lines
end

local function render(bot: any): any
	local words = words_searched()
	local found = pages.find(bot, words)
	last_in_sight = if found.anew then 0 else last_in_sight
	local lines = lines_of(entries_of(found, words ~= ""))
	if not found.anew then
		pages.read_page()
	end
	-- A page can fold into the lines there are, and then no line comes in sight that asks for the next.
	if wants_older(#lines) then
		task.defer(pages.read_on)
	end
	draws += 1
	can_search = can_search or #lines > 0 or words ~= ""
	local body
	if #lines > 0 then
		body = ui.virtualList({
			key = "workers.list",
			grow = 1,
			count = #lines,
			estimatedRowHeight = 48,
			version = draws,
			rowKey = function(i)
				return line_key(lines[i])
			end,
			renderRow = function(i)
				return draw_line(lines[i], bot)
			end,
			onVisibleRows = function(rows)
				last_in_sight = rows.last
				if wants_older(#lines) then
					pages.read_on()
				end
			end,
		})
	elseif not found.failed then
		body = if found.waits
			then note("workers.loading", "Loading workers…")
			elseif can_search then note("workers.none", "No matching workers.")
			else note("workers.none", "No workers yet.")
	end
	return ui.col({ key = "workers.body", grow = 1, minH = 0 }, {
		if can_search
			then ui.col({ px = 16, pt = 12, pb = 2 }, {
				ui.field({ key = "workers.search", look = "search", label = "Search workers", placeholder = "Search workers" }),
			})
			else nil,
		if found.failed then failure() else nil,
		body,
	})
end

return {
	render = render,
	closed = function()
		last_in_sight = 0
		table.clear(request_titles)
		pages.forget()
	end,
}
