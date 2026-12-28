--!strict
local ui = require("@rune/ui")
local store = require("@attn/store")
local from_attn = store.of("attn")
local attn = require("@attn/attn")

local AT_WORK = { launching = true, working = true, pending_approval = true }

export type Worker = {
	id: string,
	agent: string,
	title: string,
	says: string,
	state: string,
	asks: boolean,
	done: boolean,
	failed: boolean,
	created_at: string,
	closed_at: string,
}

local function comparable(at: string?): string
	return (string.gsub(at or "", "Z$", ""))
end

local function first_line(text: string?): string
	return string.match(text or "", "^%s*([^\n]*)") or ""
end

local function is_closed(seed: any): boolean
	return seed.status == "harvested" or seed.status == "withered"
end

-- A worker is over once its seed is closed, and also once it was closed itself before that with nothing that wakes it.
local function of(seed: any): Worker
	local read = from_attn.read.value
	local state = read("sessions", seed.agent, "state")
	local asks = read("open_asks", seed.agent) ~= nil
	local stopped = not is_closed(seed) and not state and read("waits", seed.id) == nil
	local done = (is_closed(seed) or stopped) and not AT_WORK[state] and not asks
	return {
		id = seed.id,
		agent = seed.agent,
		title = seed.title,
		says = first_line(if done then seed.reason or seed.pulse else seed.pulse),
		state = if done then "idle" elseif asks then "waiting_input" else state or "idle",
		asks = asks,
		done = done,
		failed = done and seed.status ~= "harvested",
		created_at = comparable(seed.created_at),
		closed_at = comparable(seed.closed_at or seed.created_at),
	}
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

local LABELS = { working = "Working", asks = "Needs you", done = "Done", failed = "Failed" }

export type Kind = "working" | "asks" | "done" | "failed"

local function kind_of(worker: Worker): Kind
	if worker.done then
		return if worker.failed then "failed" else "done"
	end
	return if worker.asks then "asks" else "working"
end

local function drawn(kind: Kind, still: boolean): any
	if kind == "working" then
		return if still then ui.dot({ state = "working" }) else ui.busyDots({ key = "busy" })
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

local function group_kind(all: { Worker }): Kind
	local kind: Kind = "done"
	for _, worker in all do
		if worker.asks then
			return "asks"
		elseif not worker.done then
			kind = "working"
		end
	end
	return kind
end

local function count(all: { Worker }): string
	local done = 0
	for _, worker in all do
		done += if worker.done then 1 else 0
	end
	return if done < #all then done .. " of " .. #all .. " done" else #all .. " workers"
end

return {
	comparable = comparable,
	count = count,
	group_kind = group_kind,
	is_closed = is_closed,
	kind_of = kind_of,
	label = function(kind: Kind): string
		return LABELS[kind]
	end,
	mark = mark,
	of = of,
	open = open,
	top_of = top_of,
}
