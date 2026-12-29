--!strict
local ui = require("@rune/ui")
local store = require("@attn/store")
local from_attn = store.of("attn")
local attn = require("@attn/attn")

local AT_WORK = { launching = true, working = true, pending_approval = true }

-- A finished worker has the first eight fields only. Thousands of them stay in memory, and one field more doubles a table.
export type Worker = {
	id: string,
	agent: string,
	title: string,
	says: string,
	part_of: string?,
	failed: boolean,
	created_at: string,
	closed_at: string,
	busy: boolean?,
	asks: boolean?,
	state: string?,
}

local at_work = from_attn.list("sessions", {
	order = function(session: any): { any }?
		return if AT_WORK[session.state] then { "at_work" } else nil
	end,
})
local asking = from_attn.list("open_asks", {
	order = function(): { any }?
		return { "asking" }
	end,
})

-- The agents that work or ask, which make a worker busy also after its seed is closed.
local function busy_agents(): { [string]: boolean }
	local busy = {}
	for _, list in { at_work, asking } do
		for _, agent in list:keys() do
			busy[agent] = true
		end
	end
	return busy
end

local function comparable(at: string?): string
	return (string.gsub(at or "", "Z$", ""))
end

local function first_line(text: string?): string
	return string.match(text or "", "^%s*([^\n]*)") or ""
end

local function is_closed(seed: any): boolean
	return seed.status == "harvested" or seed.status == "withered"
end

-- What a finished worker keeps of its line: more than a row shows, in a list that holds hundreds.
local LINE_BYTES = 200

local function short(line: string): string
	if #line <= LINE_BYTES then
		return line
	end
	local last = LINE_BYTES
	while bit32.band(string.byte(line, last + 1), 0xC0) == 0x80 do
		last -= 1
	end
	return string.sub(line, 1, last) .. "…"
end

local function at_rest(seed: any): Worker
	return {
		id = seed.id,
		agent = seed.agent,
		title = seed.title,
		says = short(first_line(seed.reason or seed.pulse)),
		part_of = seed.part_of,
		failed = seed.status ~= "harvested",
		created_at = comparable(seed.created_at),
		closed_at = comparable(seed.closed_at or seed.created_at),
	}
end

-- A worker is over once its seed is closed, and also once it was closed itself before that with nothing that wakes it.
local function of(seed: any): Worker
	local worker = at_rest(seed)
	local read = from_attn.read.value
	local state = read("sessions", seed.agent, "state")
	local asks = read("open_asks", seed.agent) ~= nil or state == "pending_approval"
	local stopped = not is_closed(seed) and not state and read("waits", seed.id) == nil
	if not (is_closed(seed) or stopped) or AT_WORK[state] or asks then
		worker.failed = false
		worker.says = first_line(seed.pulse)
		worker.busy = true
		worker.asks = asks
		worker.state = if asks then "waiting_input" else state or "idle"
	end
	return worker
end

-- The highest seed above this one that is in seeds, up to the seed up_to. A seed under one of the same agent is a step
-- of that worker, not a worker, which the second result says.
local function top_of(seeds: { [string]: any }, seed: any, up_to: string?): (any, boolean)
	local at, is_step = seed, false
	while at.id ~= up_to do
		local above = seeds[at.part_of or ""]
		if not above then
			break
		end
		at = above
		is_step = is_step or (at.agent ~= nil and at.agent == seed.agent)
	end
	return at, is_step
end

local function open(worker: Worker, bot_session: string)
	if from_attn.read.value("sessions", worker.agent, "id") then
		attn.run("agent.open", { id = worker.agent, beside = bot_session })
	else
		attn.run("link.open", { url = "attn://session/" .. worker.agent })
	end
end

local LABELS = { working = "Working", rests = "Idle", asks = "Needs you", done = "Done", failed = "Failed" }

-- One that rests waits for a date or for its bot, so it is not over.
export type Kind = "working" | "rests" | "asks" | "done" | "failed"

local function kind_of(worker: Worker): Kind
	if not worker.busy then
		return if worker.failed then "failed" else "done"
	elseif worker.asks then
		return "asks"
	end
	return if AT_WORK[worker.state or ""] then "working" else "rests"
end

local function drawn(kind: Kind, still: boolean): any
	if kind == "working" then
		return if still then ui.dot({ state = "working" }) else ui.busyDots({ key = "busy" })
	elseif kind == "rests" then
		return ui.dot({ state = "idle" })
	elseif kind == "asks" then
		return if still then ui.dot({ state = "waiting_input" }) else ui.askMark({ count = 1, bot = true })
	elseif kind == "done" then
		return ui.icon("check", { size = "small", color = "text-3" })
	end
	return ui.text("×", { size = 18, color = "error" })
end

-- The mark before the title of a worker or of a group. still is for the workers of a group, whose own mark moves.
local function mark(kind: Kind, still: boolean?): any
	return ui.row({ role = "img", label = LABELS[kind], w = 20, h = 20, center = true }, { drawn(kind, still == true) })
end

-- The first of the kinds that one of them has. Only "failed" and "done" say that all are over.
local function group_kind(all: { Worker }, kinds: { Kind }?): Kind
	local found = {}
	for _, worker in all do
		found[kind_of(worker)] = true
	end
	for _, kind in kinds or { "asks", "working", "rests" } :: { Kind } do
		if found[kind] then
			return kind
		end
	end
	return if found.failed then "failed" else "done"
end

local function is_over(kind: Kind): boolean
	return kind == "failed" or kind == "done"
end

-- The runs of a routine share one row for good, so it does not count the failed ones.
local function count(all: { Worker }, in_all: number, of_a_routine: boolean): string
	local done, failed = in_all, 0
	for _, worker in all do
		done -= if worker.busy then 1 else 0
		failed += if worker.failed then 1 else 0
	end
	if done < in_all then
		return done .. " of " .. in_all .. " done"
	elseif failed > 0 and not of_a_routine then
		return failed .. " of " .. in_all .. " failed"
	end
	return in_all .. " workers"
end

return {
	at_rest = at_rest,
	busy_agents = busy_agents,
	comparable = comparable,
	count = count,
	group_kind = group_kind,
	is_closed = is_closed,
	is_over = is_over,
	kind_of = kind_of,
	label = function(kind: Kind): string
		return LABELS[kind]
	end,
	mark = mark,
	of = of,
	open = open,
	top_of = top_of,
}
