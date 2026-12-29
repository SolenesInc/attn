--!strict
local ui = require("@rune/ui")
local store = require("@attn/store")
local from_attn = store.of("attn")
local attn = require("@attn/attn")
local shared = require("./worker")

local SECTIONS = {
	{ id = "needs", label = "Needs you" },
	{ id = "working", label = "Working" },
	{ id = "earlier", label = "Earlier" },
}
local SECTION_OF = { asks = "needs", working = "working", done = "earlier", failed = "earlier" }
local DAY_S = 86400

type Group = {
	key: string,
	title: string,
	workers: { shared.Worker }, -- the newest first
	of_a_routine: boolean,
	at: string,
}

type Line = { key: string, draw: () -> any }

local unfolded: { [string]: boolean } = {}
local most = 200
local draws = 0
local can_search = false

local function search_again()
	most = if most == 200 then 199 else 200
end

local function words_searched(): string
	return (string.gsub(attn.text("workers.search"), "^%s*(.-)%s*$", "%1"))
end

local function newest_first(a: shared.Worker, b: shared.Worker): boolean
	return if a.created_at == b.created_at then a.id > b.id else a.created_at > b.created_at
end

local function routines_by_seed(bot: any): { [string]: any }
	local routines: { any } = {}
	for _, automation in from_attn.read.value("automations") or {} do
		if automation.bot == bot.id and automation.session then
			table.insert(routines, automation)
		end
	end
	table.sort(routines, function(a, b)
		return a.id < b.id
	end)
	local by_seed = {}
	for _, routine in routines do
		local found = from_attn.read.seeds({ worker_of = routine.session, first = 200 })
		for _, seed in if found then found.seeds else {} do
			by_seed[seed.id] = routine
		end
	end
	return by_seed
end

-- Names each row of several workers after the bot's request.
local function name_requests(groups: { Group })
	local ids = {}
	for _, group in groups do
		if group.title == "" and #ids < 200 then
			table.insert(ids, group.key)
		end
	end
	if #ids == 0 then
		return
	end
	table.sort(ids)
	local found = from_attn.read.seeds({ ids = ids, first = 200 })
	local titles = {}
	for _, seed in if found then found.seeds else {} do
		titles[seed.id] = seed.title
	end
	for _, group in groups do
		group.title = if group.title == "" then titles[group.key] or "" else group.title
	end
end

-- The newest start while one of them is not done, else the newest end.
local function time_of(workers: { shared.Worker }): string
	local done = shared.group_kind(workers) == "done"
	local newest = ""
	for _, worker in workers do
		local at = if done then worker.closed_at else worker.created_at
		newest = if at > newest then at else newest
	end
	return newest
end

local function groups_of(bot: any, seeds: { any }, searched: boolean): { Group }
	local by_id: { [string]: any } = {}
	for _, seed in seeds do
		by_id[seed.id] = seed
	end
	local routines = routines_by_seed(bot)
	local groups: { [string]: Group } = {}
	for _, seed in seeds do
		local top, is_step = shared.top_of(by_id, seed)
		if not is_step then
			local routine = routines[seed.id]
			local request = top.part_of or top.id
			local key = if searched then seed.id elseif routine then "routine-" .. routine.id else request
			local group = groups[key]
				or { key = key, title = if routine then routine.name else "", workers = {}, of_a_routine = routine ~= nil, at = "" }
			groups[key] = group
			table.insert(group.workers, shared.of(seed))
		end
	end
	local all = {}
	for key, group in groups do
		table.sort(group.workers, newest_first)
		group.at = time_of(group.workers)
		if #group.workers == 1 then
			group.title = group.workers[1].title
		elseif not group.of_a_routine then
			group.title = if by_id[key] then by_id[key].title else ""
		end
		table.insert(all, group)
	end
	table.sort(all, function(a, b)
		return if a.at == b.at then a.key > b.key else a.at > b.at
	end)
	name_requests(all)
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

local function time_label(group: Group): string
	local ago = from_attn.read.since(group.at .. "Z")
	if shared.group_kind(group.workers) ~= "done" then
		local minutes = math.max(1, ago // 60)
		return if minutes < 60
			then minutes .. " min"
			elseif minutes < 1440 then minutes // 60 .. " h"
			else minutes // 1440 .. " d"
	end
	local at = instant(group.at)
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

local function row(key: string, kind: shared.Kind, title: { any }, line: string, time: string, press: any): any
	local props = { key = key, role = "button", focusable = true, gap = 8, px = 16, py = 6, align = "start", hover = "elevated" }
	for prop, value in press do
		props[prop] = value
	end
	return ui.row(props, {
		shared.mark(kind),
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

local function lone(group: Group, bot: any): any
	local worker = group.workers[1]
	local kind, line, time = shared.kind_of(worker), says(worker), time_label(group)
	return row("worker." .. worker.id, kind, { name(worker.title) }, line, time, {
		label = spoken(shared.label(kind), worker.title, line, time),
		onPress = function()
			open(worker, bot)
		end,
	})
end

local function kind_of(group: Group): shared.Kind
	local kind = shared.group_kind(group.workers)
	return if kind == "done" and group.of_a_routine then shared.kind_of(group.workers[1]) else kind
end

local function several(group: Group): any
	local is_open = unfolded[group.key] == true
	local kind, count, time = kind_of(group), shared.count(group.workers), time_label(group)
	local line = if group.of_a_routine then says(group.workers[1]) else ""
	return row("workers." .. group.key, kind, {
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

local function lines_of(groups: { Group }, bot: any): { Line }
	local lines: { Line } = {}
	for _, section in SECTIONS do
		local headed = false
		for _, group in groups do
			if SECTION_OF[kind_of(group)] == section.id then
				if not headed then
					headed = true
					table.insert(lines, {
						key = "workers.head." .. section.id,
						draw = function()
							return ui.row({ px = 16, pt = 12, pb = 4 }, {
								ui.text(section.label, { size = 12, weight = "semibold", color = "text-3", role = "heading" }),
							})
						end,
					})
				end
				if #group.workers == 1 then
					table.insert(lines, {
						key = "worker." .. group.workers[1].id,
						draw = function()
							return lone(group, bot)
						end,
					})
				else
					table.insert(lines, {
						key = "workers." .. group.key,
						draw = function()
							return several(group)
						end,
					})
					for _, worker in if unfolded[group.key] then group.workers else {} do
						table.insert(lines, {
							key = "worker." .. worker.id,
							draw = function()
								return member(worker, bot)
							end,
						})
					end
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
		ui.button({ key = "workers.retry", label = "Retry", onPress = search_again }),
	})
end

local function render(bot: any): any
	local words = words_searched()
	local at_work = from_attn.read.seeds({ worker_of = bot.id, closed = false, search = words, first = most })
	local closed = from_attn.read.seeds({ worker_of = bot.id, closed = true, search = words, first = most })
	local seeds: { any } = {}
	for _, found in { at_work or false, closed or false } :: { any } do
		for _, seed in if found then found.seeds else {} do
			table.insert(seeds, seed)
		end
	end
	local failed = (at_work and at_work.error or closed and closed.error) ~= nil
	local lines = lines_of(groups_of(bot, seeds, words ~= ""), bot)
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
				return lines[i].key
			end,
			renderRow = function(i)
				return lines[i].draw()
			end,
		})
	elseif not failed then
		body = if not at_work or not closed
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
		if failed then failure() else nil,
		body,
	})
end

return { render = render }
