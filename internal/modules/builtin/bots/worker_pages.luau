--!strict
local store = require("@attn/store")
local from_attn = store.of("attn")
local shared = require("./worker")

local MOST = 200
-- Workers read at a time. A page is full with up to SIZES less too, see ask_anew.
local PAGE = 100
local SIZES = 9
-- Finished workers that the tab holds. A search finds the older ones.
local HELD = 600

type Workers = { [string]: shared.Worker }

export type Found = {
	workers: Workers,
	routine_of: { [string]: any }, -- the routine's id, by worker
	routines: { [any]: any }, -- by id
	totals: { [any]: number }, -- how many workers a routine started, by the routine's id
	waits: boolean, -- attn has not looked yet
	failed: boolean,
	anew: boolean, -- the calls after this one are left out of this render, see find
}

local size, most = PAGE, MOST
local bot_id, words = "", ""
local held: Workers = {}
local held_count = 0
local routine_of: { [string]: any } = {}
-- Where the next page begins, and whether it is being read.
local last: string? = nil
local loading, pages, ended, page_failed = false, false, false, false
local open_before: Workers = {}
-- The workers that left those at work, the last first, and what was asked again.
local left: { shared.Worker } = {}
local asked_again: { string } = {}
local newest_seen: { any } = {}
local awake: Workers = {}
local routines_asked: string? = nil
local found_last: Found? = nil

-- attn looks at once only for an ask that changed, so each time this asks for one less. It starts over after ten, more
-- than can wait for an answer.
local function ask_anew()
	size = if size > PAGE - SIZES then size - 1 else PAGE
	most = if most > MOST - SIZES then most - 1 else MOST
end

local function start_over(bot: string, searched: string)
	bot_id, words = bot, searched
	held, held_count, open_before, awake = {}, 0, {}, {}
	left, asked_again, newest_seen = {}, {}, {}
	last, loading, pages, ended, page_failed = nil, false, false, false, false
	-- An answer of the other size is that of the words before.
	ask_anew()
end

-- Reads all anew when the list shows again.
local function forget()
	start_over("", "")
	routine_of, routines_asked, found_last = {}, nil, nil
end

-- Keeps the seed's worker as finished, also while its agent works or asks. read_again finds those anew each time.
local function hold(seed: any): shared.Worker
	local worker = shared.of(seed)
	held_count += if held[seed.id] then 0 else 1
	held[seed.id] = if worker.busy then shared.at_rest(seed) else worker
	return worker
end

local function routines_of(bot: string): { any }
	local routines: { any } = {}
	for _, automation in from_attn.read.value("automations") or {} do
		if automation.bot == bot and automation.session then
			table.insert(routines, automation)
		end
	end
	table.sort(routines, function(a, b)
		return a.id < b.id
	end)
	return routines
end

local function note_routine(routine: any, seeds: { any })
	for _, seed in seeds do
		routine_of[seed.id] = routine.id
	end
end

-- The screen draws once more after a task.
local function draw_again() end

-- Reads the next page, as the last calls of a render. A page of the bot is taken once the page of each routine reaches
-- as far back, so no worker shows outside its group first.
local function read_page()
	if not loading then
		return
	end
	local page = from_attn.read.seeds({ worker_of = bot_id, closed = true, search = words, first = size, after = last })
	local oldest = page and page.seeds[#page.seeds]
	local whole = page ~= nil and not page.error and (oldest == nil or oldest.id ~= last)
	local failed = page ~= nil and page.error ~= nil
	for _, routine in if words == "" then routines_of(bot_id) else {} do
		local own = from_attn.read.seeds({ worker_of = routine.session, closed = true, first = size, after = last })
		if own then
			note_routine(routine, own.seeds)
			failed = failed or own.error ~= nil
		end
		local reached = own and own.seeds[#own.seeds]
		whole = whole
			and own ~= nil
			and not own.error
			and (oldest == nil or #own.seeds < PAGE - SIZES or reached.created_at <= oldest.created_at)
	end
	if page and whole then
		for _, seed in page.seeds do
			hold(seed)
		end
		last = if oldest then oldest.id else last
		ended = #page.seeds < PAGE - SIZES or held_count + PAGE > HELD
		loading = false
	end
	if whole or failed ~= page_failed then
		page_failed = failed
		task.defer(draw_again)
	end
end

-- How many workers each routine started. It also notes which of the workers are of a routine.
local function totals_of(routines: { any }, ...: Workers): { [any]: number }
	local totals = {}
	if words ~= "" or #routines == 0 then
		return totals
	end
	local unknown = {}
	for _, workers in { ... } do
		for id in workers do
			if not routine_of[id] then
				table.insert(unknown, id)
			end
		end
	end
	table.sort(unknown)
	for _, routine in routines do
		local all = from_attn.read.seeds({ worker_of = routine.session, first = 1 })
		local own = from_attn.read.seeds({ worker_of = routine.session, ids = unknown, first = most })
		totals[routine.id] = if all then all.total else nil
		note_routine(routine, if own then own.seeds else {})
	end
	return totals
end

-- Reads again the workers held that were at work a render before, and those that work again.
local function read_again(open: Workers)
	for id, worker in open_before do
		if not open[id] then
			for place, other in left do
				if other.id == id then
					table.remove(left, place)
					break
				end
			end
			table.insert(left, 1, worker)
		end
	end
	while #left > MOST do
		table.remove(left)
	end
	open_before = if pages then open else {}
	local busy = shared.busy_agents()
	local asked, ids = {}, {}
	local function ask(id: string)
		if not asked[id] and #ids < MOST - SIZES then
			asked[id] = true
			table.insert(ids, id)
		end
	end
	table.clear(awake)
	for id, worker in held do
		if busy[worker.agent] and not open[id] then
			awake[id] = shared.of(worker)
			ask(id)
		end
	end
	for _, worker in left do
		ask(worker.id)
		-- It stays as it was until attn has looked.
		if not held[worker.id] and not open[worker.id] then
			awake[worker.id] = worker
		end
	end
	table.sort(ids)
	asked_again = ids
	local again = from_attn.read.seeds({ ids = ids, first = most })
	for _, seed in if again then again.seeds else {} do
		if asked[seed.id] then
			local worker = hold(seed)
			awake[seed.id] = if worker.busy then worker else nil
		end
	end
end

-- read.seeds gives a call the former answer of its place among the calls. So the calls of a render have one order, and
-- those that depend on the bot, its routines or the words come last and are left out for one render when these change.
local function other_routines(routines: { any }): boolean
	local ids = {}
	for _, routine in routines do
		table.insert(ids, routine.id)
	end
	local before = routines_asked
	routines_asked = table.concat(ids, " ")
	return before ~= nil and before ~= routines_asked
end

local function find(bot: any, searched: string): Found
	local routines = routines_of(bot.id)
	local others = other_routines(routines)
	local other_bot = bot.id ~= bot_id
	local anew = other_bot or searched ~= words or others
	if other_bot or searched ~= words then
		start_over(bot.id, searched)
	end
	local at_work = from_attn.read.seeds({ worker_of = bot.id, closed = false, search = words, first = most })
	local newest = from_attn.read.seeds({ worker_of = bot.id, closed = true, search = words, first = size })
	if anew then
		from_attn.read.seeds({ ids = asked_again, first = most })
		task.defer(draw_again)
		local before = if other_bot then nil else found_last
		return {
			workers = if before then before.workers else {},
			routine_of = routine_of,
			routines = if before then before.routines else {},
			totals = if before then before.totals else {},
			waits = before == nil,
			failed = false,
			anew = true,
		}
	end
	local open: Workers = {}
	for _, seed in if at_work then at_work.seeds else {} do
		open[seed.id] = shared.of(seed)
	end
	local shown: Workers = {}
	for _, seed in if newest then newest.seeds else {} do
		shown[seed.id] = if pages then hold(seed) else shared.of(seed)
	end
	read_again(open)
	local totals = totals_of(routines, open, shown)
	if pages then
		for id, worker in held do
			shown[id] = shown[id] or worker
		end
		for id, worker in awake do
			shown[id] = worker
		end
	elseif newest then
		last = if #newest.seeds == size and newest.total > size then newest.seeds[size].id else nil
		newest_seen = newest.seeds
	end
	for id, worker in open do
		shown[id] = worker
	end
	local by_id = {}
	for _, routine in routines do
		by_id[routine.id] = routine
	end
	local found = {
		workers = shown,
		routine_of = routine_of,
		routines = by_id,
		totals = totals,
		waits = not at_work or not newest,
		failed = page_failed or (at_work and at_work.error or newest and newest.error) ~= nil,
		anew = false,
	}
	found_last = found
	return found
end

return {
	find = find,
	forget = forget,
	read_page = read_page,
	read_on = function()
		if not last or ended then
			return
		end
		-- The next page begins after these, also when a newer worker starts meanwhile.
		for _, seed in newest_seen do
			hold(seed)
		end
		newest_seen = {}
		loading, pages = true, true
	end,
	can_read_on = function(): boolean
		return last ~= nil and not ended and not loading
	end,
	search_again = ask_anew,
}
