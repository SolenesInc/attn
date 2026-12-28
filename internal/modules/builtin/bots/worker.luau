--!strict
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

return {
	comparable = comparable,
	is_closed = is_closed,
	of = of,
	open = open,
	top_of = top_of,
}
