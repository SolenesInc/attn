--!strict
local ui = require("@rune/ui")
local store = require("@attn/store")
local from_attn = store.of("attn")
local attn = require("@attn/attn")

local subject = attn.subject() or {}
local AT_WORK = { launching = true, working = true, pending_approval = true }
local NEVER = "9999"
local NEEDS_SOMEBODY = { waiting_input = true, pending_approval = true }

type Answer = { question: string, answer: string, by: string?, reason: string? }

type Worker = {
	id: string,
	agent: string,
	title: string,
	says: string,
	state: string,
	done: boolean,
	awaited_until: string?,
	answers: { Answer },
	created_at: string,
}

local open = false
local was_read = false
local all_answers: { [string]: boolean } = {}

local function comparable(at: string?): string
	return (string.gsub(at or "", "Z$", ""))
end

local function first_line(text: string?): string
	return string.match(text or "", "^%s*([^\n]*)") or ""
end

local function answers_of_the_bot(seed: any): { Answer }
	local given = {}
	for _, answer in seed.answers or {} do
		if answer.by then
			table.insert(given, answer)
		end
	end
	return given
end

-- When the bot told the user what came of a closed seed: NEVER before it did, and nil when that is not the bot's to tell.
local function awaited_until(seed: any): string?
	if not seed.result then
		return NEVER
	elseif seed.result.reader ~= subject.session then
		return nil
	end
	return if seed.result.told_at then comparable(seed.result.told_at) else NEVER
end

-- A worker is over once its seed is closed, and also once it was closed itself before that with nothing that wakes it.
local function worker_of(seed: any): Worker
	local read = from_attn.read.value
	local state = read("sessions", seed.agent, "state")
	local asks = read("open_asks", seed.agent) ~= nil
	local closed = seed.status == "harvested" or seed.status == "withered"
	local stopped = not closed and not state and read("waits", seed.id) == nil
	local done = (closed or stopped) and not AT_WORK[state] and not asks
	return {
		id = seed.id,
		agent = seed.agent,
		title = seed.title,
		says = first_line(if done then seed.reason or seed.pulse else seed.pulse),
		state = if done then "idle" elseif asks then "waiting_input" else state or "idle",
		done = done,
		awaited_until = if closed then awaited_until(seed) else nil,
		answers = answers_of_the_bot(seed),
		created_at = comparable(seed.created_at),
	}
end

-- The seed of a request that has a seed for each part is the bot's own. A seed under one of the same agent is a step of
-- that worker, not a worker.
local function workers(): { Worker }
	local seeds = from_attn.read.value("seeds") or {}
	local found: { Worker } = {}
	for _, seed in seeds do
		local at: any = seed
		local a_step_of_its_own = false
		while at and at.id ~= subject.seed do
			at = seeds[at.part_of or ""]
			a_step_of_its_own = a_step_of_its_own or (at ~= nil and at.agent ~= nil and at.agent == seed.agent)
		end
		if at and seed.agent and seed.agent ~= subject.session and not a_step_of_its_own then
			table.insert(found, worker_of(seed))
		end
	end
	table.sort(found, function(a, b)
		return if a.created_at == b.created_at then a.id < b.id else a.created_at < b.created_at
	end)
	return found
end

-- The first message that the bot sends after it read the last result closes the request.
local function closing_message_read(all: { Worker }): boolean
	local bot = from_attn.read.value("sessions", subject.session) or {}
	local settled_at = comparable(bot.turn_settled_at)
	for _, worker in all do
		if not worker.done or (worker.awaited_until and settled_at < worker.awaited_until) then
			return false
		end
	end
	return true
end

local function count(all: { Worker }): string
	return #all .. " workers"
end

local function dots(all: { Worker }): any
	local strip = {}
	for i, worker in all do
		strip[i] = ui.dot({ key = "line.dot." .. worker.id, state = worker.state })
	end
	return ui.row({ gap = 3, align = "center", wrap = true, shrink = true }, strip)
end

local function show(worker: Worker)
	if from_attn.read.value("sessions", worker.agent, "id") then
		attn.run("agent.open", { id = worker.agent, beside = subject.session })
	else
		attn.run("link.open", { url = "attn://session/" .. worker.agent })
	end
end

local function toggle()
	open = not open
end

local function box(children: { any }): any
	return ui.col({ key = "line", radius = 8, fill = "elevated", border = "border", pb = if #children > 1 then 4 else 0 }, children)
end

local function name(title: string): any
	return ui.text(title, { size = 14, weight = "semibold", color = "text", truncate = true, shrink = true, minW = 0 })
end

local function quiet(text: string, props: { [string]: any }?): any
	local all: { [string]: any } = { size = 12, color = "text-3" }
	for prop, value in props or {} :: any do
		all[prop] = value
	end
	return ui.text(text, all)
end

local function answered(worker: Worker): { any }
	local lines = {}
	for i = #worker.answers, 1, -1 do
		if i < #worker.answers and not all_answers[worker.id] then
			break
		end
		local answer = worker.answers[i]
		table.insert(lines, ui.col({ key = "line.answer." .. worker.id .. "." .. i, pt = 4, gap = 2 }, {
			ui.text("Asked: " .. answer.question, { size = 12, color = "text-2" }),
			ui.text(answer.by .. ": " .. answer.answer, { size = 12, weight = "medium", color = "text" }),
			if answer.reason then quiet(answer.reason) else nil,
		}))
	end
	return lines
end

-- A press on the worker opens it. The arrow beside it shows its earlier answers.
local function pressable(worker: Worker, key: string, py: number, children: { any }): any
	local unfolded = all_answers[worker.id] == true
	return ui.row({ align = "start" }, {
		ui.row({
			key = key,
			role = "button",
			label = worker.title .. if worker.says ~= "" then ", " .. worker.says else "",
			focusable = true,
			grow = 1,
			shrink = true,
			minW = 0,
			gap = 10,
			px = 12,
			py = py,
			align = "start",
			onPress = function()
				show(worker)
			end,
		}, children),
		if #worker.answers > 1
			then ui.row({
				key = "line.earlier." .. worker.id,
				role = "button",
				label = "Earlier answers",
				expanded = unfolded,
				focusable = true,
				px = 12,
				py = py,
				onPress = function()
					all_answers[worker.id] = not unfolded
				end,
			}, {
				ui.row({ h = 18, align = "center" }, {
					ui.icon("chevron-down", { size = "small", color = "text-3", rotate = if unfolded then 180 else 0 }),
				}),
			})
			else nil,
	})
end

local function row(worker: Worker): any
	return pressable(worker, "line.worker." .. worker.id, 6, {
		ui.row({ h = 17, align = "center" }, { ui.dot({ state = worker.state }) }),
		ui.text(worker.title, { size = 13, color = "text", w = 190, truncate = true }),
		ui.col({ grow = 1, shrink = true, minW = 0, pt = 1 }, {
			quiet(worker.says),
			table.unpack(answered(worker)),
		}),
	})
end

local function lone(worker: Worker, key: string): any
	return box({
		pressable(worker, key, 8, {
			ui.row({ h = 18, align = "center" }, { ui.dot({ state = worker.state }) }),
			ui.col({ grow = 1, shrink = true, minW = 0 }, {
				ui.row({ gap = 10, align = "center" }, {
					name(worker.title),
					quiet(worker.says, { grow = 1, shrink = true, minW = 0 }),
				}),
				table.unpack(answered(worker)),
			}),
		}),
	})
end

local function several(all: { Worker }, title: string): any
	local rows = {
		ui.row({
			key = "line.head",
			role = "button",
			label = title .. ", " .. count(all) .. ", " .. if open then "Hide workers" else "Show workers",
			expanded = open,
			focusable = true,
			gap = 10,
			px = 12,
			py = 8,
			align = "center",
			onPress = toggle,
		}, {
			dots(all),
			name(title),
			quiet(count(all), { noWrap = true }),
			ui.spacer(),
			ui.row({ gap = 4, align = "center" }, {
				quiet(if open then "Hide workers" else "Show workers", { noWrap = true }),
				ui.icon("chevron-down", { size = "small", color = "text-3", rotate = if open then 180 else 0 }),
			}),
		}),
	}
	for _, worker in all do
		if open or NEEDS_SOMEBODY[worker.state] then
			table.insert(rows, row(worker))
		end
	end
	return box(rows)
end

local function shrunk(all: { Worker }): any
	local says = if #all == 1 then all[1].title else count(all)
	return ui.row({
		key = "line.head",
		role = "button",
		label = says,
		expanded = open,
		focusable = true,
		gap = 8,
		align = "center",
		onPress = toggle,
	}, {
		dots(all),
		quiet(says, { truncate = true, shrink = true, minW = 0 }),
		ui.icon("chevron-down", { size = "small", color = "text-3", rotate = if open then 0 else -90 }),
	})
end

return {
	render = function()
		local all = workers()
		if #all == 0 then
			return nil
		end
		local read = closing_message_read(all)
		if read and not was_read then
			open = false
		end
		was_read = read
		local title = if #all == 1 then all[1].title else from_attn.read.value("seeds", subject.seed, "title")
		if read and not (open and #all > 1) then
			return ui.col({ gap = 6 }, { shrunk(all), if open then lone(all[1], "line.worker." .. all[1].id) else nil })
		end
		return if #all == 1 then lone(all[1], "line.head") else several(all, title)
	end,
}
