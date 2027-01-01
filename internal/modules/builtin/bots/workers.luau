--!strict
local ui = require("@rune/ui")
local store = require("@attn/store")
local from_attn = store.of("attn")
local attn = require("@attn/attn")
local shared = require("./worker")

local subject = attn.subject() or {}
local NEVER = "9999"

type Answer = { question: string, answer: string, by: string?, reason: string? }

type Worker = shared.Worker & {
	awaited_until: string?,
	answers: { Answer },
}

local open = false
local was_read = false
local all_answers: { [string]: boolean } = {}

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
	return if seed.result.told_at then shared.comparable(seed.result.told_at) else NEVER
end

local function worker_of(seed: any): Worker
	local found: any = shared.of(seed)
	found.awaited_until = if shared.is_closed(seed) then awaited_until(seed) else nil
	found.answers = answers_of_the_bot(seed)
	return found
end

-- The seed of a request that has a seed for each part is the bot's own.
local function workers(): { Worker }
	local seeds = from_attn.read.value("seeds") or {}
	local found: { Worker } = {}
	for _, seed in seeds do
		local top, is_step = shared.top_of(seeds, seed, subject.seed)
		if top.id == subject.seed and seed.agent and seed.agent ~= subject.session and not is_step then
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
	local settled_at = shared.comparable(bot.turn_settled_at)
	for _, worker in all do
		if worker.busy or (worker.awaited_until and settled_at < worker.awaited_until) then
			return false
		end
	end
	return true
end

local function count(all: { Worker }): string
	return shared.count(all, #all, false)
end

-- A worker that asks has a row of its own under the line, so the line shows that others work.
local function kind_of_all(all: { Worker }): shared.Kind
	if #all == 1 then
		return shared.kind_of(all[1])
	end
	return shared.group_kind(all, { "working", "asks", "rests" })
end

local function spoken(kind: shared.Kind, ...: string): string
	local parts = { shared.label(kind) }
	for _, part in { ... } do
		if part ~= "" then
			table.insert(parts, part)
		end
	end
	return table.concat(parts, ", ")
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

local function ink(kind: shared.Kind): string
	return if kind == "failed" then "error" else "text-3"
end

-- A press on the worker opens it. The arrow beside it shows its earlier answers.
local function pressable(worker: Worker, key: string, py: number, children: { any }): any
	local unfolded = all_answers[worker.id] == true
	return ui.row({ align = "start" }, {
		ui.row({
			key = key,
			role = "button",
			label = spoken(shared.kind_of(worker), worker.title, worker.says),
			focusable = true,
			grow = 1,
			shrink = true,
			minW = 0,
			gap = 10,
			px = 12,
			py = py,
			align = "start",
			onPress = function()
				shared.open(worker, subject.session)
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
		ui.row({ h = 17, align = "center" }, { shared.mark(shared.kind_of(worker), true) }),
		ui.text(worker.title, { size = 13, color = "text", w = 190, truncate = true }),
		ui.col({ grow = 1, shrink = true, minW = 0, pt = 1 }, {
			quiet(worker.says, { truncate = true, color = ink(shared.kind_of(worker)) }),
			table.unpack(answered(worker)),
		}),
	})
end

local function lone(worker: Worker, key: string): any
	return box({
		pressable(worker, key, 8, {
			ui.row({ h = 18, align = "center" }, { shared.mark(shared.kind_of(worker)) }),
			ui.col({ grow = 1, shrink = true, minW = 0 }, {
				ui.row({ gap = 10, align = "center" }, {
					name(worker.title),
					quiet(worker.says, { grow = 1, shrink = true, minW = 0, color = ink(shared.kind_of(worker)) }),
				}),
				table.unpack(answered(worker)),
			}),
		}),
	})
end

local function several(all: { Worker }, title: string): any
	local kind = kind_of_all(all)
	local rows = {
		ui.row({
			key = "line.head",
			role = "button",
			label = spoken(kind, title, count(all), if open then "Hide workers" else "Show workers"),
			expanded = open,
			focusable = true,
			gap = 10,
			px = 12,
			py = 8,
			align = "center",
			onPress = toggle,
		}, {
			shared.mark(kind),
			name(title),
			quiet(count(all), { noWrap = true, color = ink(kind) }),
			ui.spacer(),
			ui.row({ gap = 4, align = "center" }, {
				quiet(if open then "Hide workers" else "Show workers", { noWrap = true }),
				ui.icon("chevron-down", { size = "small", color = "text-3", rotate = if open then 180 else 0 }),
			}),
		}),
	}
	for _, worker in all do
		if open or worker.asks then
			table.insert(rows, row(worker))
		end
	end
	return box(rows)
end

local function shrunk(all: { Worker }): any
	local kind = kind_of_all(all)
	local says = if #all == 1 then all[1].title else count(all)
	return ui.row({
		key = "line.head",
		role = "button",
		label = spoken(kind, says),
		expanded = open,
		focusable = true,
		gap = 8,
		align = "center",
		onPress = toggle,
	}, {
		shared.mark(kind),
		quiet(says, { truncate = true, shrink = true, minW = 0, color = ink(kind) }),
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