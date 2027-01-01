--!strict
local ui = require("@rune/ui")
local store = require("@attn/store")
local from_attn = store.of("attn")
local attn = require("@attn/attn")

local subject = attn.subject() or {}
local COULD_NOT_START = "It could not start"
local NOT_READ_YET = "It could not start, so it has not read this yet."

type Message = { id: string, from: string, text: string, answer_wanted: boolean, sent_at: string, error: string? }

type Exchange = {
	id: string,
	from: string,
	from_name: string,
	to: string,
	to_name: string,
	group: string?,
	messages: { Message },
	ask: string?,
}

-- What the bot of this chat and the other bot of an exchange have done, for the line.
type Side = {
	exchange: Exchange,
	other: string,
	other_name: string,
	last: Message,
	is_mine: boolean,
	is_answer: boolean,
	has_answered: boolean,
	ask: string?,
}

local open = false

local function my_id(): string?
	for id, bot in from_attn.read.value("bots") or {} do
		if bot.session_id == subject.session then
			return id
		end
	end
	return nil
end

local function session_of(bot: string): string?
	return from_attn.read.value("bots", bot, "session_id")
end

-- The open ask that the other bot put to the user.
local function ask_of(exchange: Exchange, other: string): string?
	if not exchange.ask then
		return nil
	end
	local asker = from_attn.read.value("asks", exchange.ask, "session")
	return if asker and asker == session_of(other) then exchange.ask else nil
end

local function side_of(exchange: Exchange, me: string): Side
	local mine_first = exchange.from == me
	local other = if mine_first then exchange.to else exchange.from
	local awaited: { [string]: number } = {}
	local is_answer, has_answered = false, false
	for _, message in exchange.messages do
		local reader = if message.from == exchange.from then exchange.to else exchange.from
		local wanted = awaited[reader] or 0
		is_answer = not message.answer_wanted and wanted > 0
		if message.answer_wanted then
			awaited[message.from] = (awaited[message.from] or 0) + 1
		elseif is_answer then
			awaited[reader] = wanted - 1
		end
		has_answered = has_answered or (is_answer and message.from == other)
	end
	local last = exchange.messages[#exchange.messages]
	local is_mine = last.from == me
	return {
		exchange = exchange,
		other = other,
		other_name = if mine_first then exchange.to_name else exchange.from_name,
		last = last,
		is_mine = is_mine,
		is_answer = is_answer,
		has_answered = has_answered,
		ask = ask_of(exchange, other),
	}
end

-- The exchange of the line, with those that this chat's bot began in the same turn.
local function sides(): { Side }
	local all = from_attn.read.value("bot_exchanges") or {}
	local me, named = my_id(), all[subject.exchange]
	if not me or not named then
		return {}
	end
	local found: { Side } = {}
	for _, exchange in all do
		if exchange.id == named.id or (named.from == me and named.group and exchange.group == named.group) then
			table.insert(found, side_of(exchange, me))
		end
	end
	table.sort(found, function(a, b)
		local one, two = a.exchange.messages[1], b.exchange.messages[1]
		return if one.sent_at == two.sent_at then one.id < two.id else one.sent_at < two.sent_at
	end)
	return found
end

local function title_of(side: Side): string
	local name, last = side.other_name, side.last
	if side.ask then
		return name .. " asks you"
	elseif not side.is_mine then
		return name .. if last.answer_wanted then " asked" elseif side.is_answer then " answered" else " wrote"
	elseif last.answer_wanted then
		return (if last.error then "No answer from " else "Asked ") .. name
	end
	return (if side.is_answer then "Answered " else "Told ") .. name
end

local function first_line(text: string): string
	return string.match(text, "^%s*([^\n]*)") or ""
end

local function is_undelivered(side: Side): boolean
	return side.is_mine and not side.ask and side.last.error ~= nil
end

local function says(side: Side): string
	if side.ask then
		return from_attn.read.value("asks", side.ask, "subject") or ""
	end
	return if is_undelivered(side) then COULD_NOT_START else first_line(side.last.text)
end

local function has_answered(all: { Side }): string
	local answered = 0
	for _, side in all do
		answered += if side.has_answered then 1 else 0
	end
	return answered .. " of " .. #all .. " have answered"
end

local function is_busy(side: Side): boolean
	local session = session_of(side.other)
	return side.is_mine
		and side.last.answer_wanted
		and not side.ask
		and session ~= nil
		and from_attn.read.value("sessions", session, "state") == "working"
end

local function any_busy(all: { Side }): boolean
	for _, side in all do
		if is_busy(side) then
			return true
		end
	end
	return false
end

local function pictures(all: { Side }, busy: boolean): any
	local drawn = {}
	local edge = if #all > 1 then 1.5 else 0
	for i, side in all do
		drawn[i] = ui.row({
			pad = edge,
			ml = if i > 1 then -5 - 2 * edge else -edge,
			my = -edge,
			radius = 7,
			fill = if #all > 1 then "elevated" else nil,
		}, {
			ui.monogram({ name = side.other_name, size = "small", busy = busy and i == #all, on = "elevated" }),
		})
	end
	return ui.row({ align = "center" }, drawn)
end

local function question(side: Side): any
	return ui.askMark({
		key = "exchange.question",
		count = 1,
		bot = true,
		onPress = function()
			attn.run("asks.show", { id = side.ask })
		end,
	})
end

local function first_asked(all: { Side }): Side?
	for _, side in all do
		if side.ask then
			return side
		end
	end
	return nil
end

local function said(key: string, name: string, at: string?, text: string, color: string): any
	return ui.col({ key = key, gap = 1 }, {
		ui.row({ gap = 7, align = "center" }, {
			ui.text(name, { size = 12, weight = "semibold", color = "text" }),
			if at then ui.text(from_attn.read.timeLabel(at), { size = 12, color = "text-3" }) else nil,
		}),
		ui.text(text, { size = 13, color = color, wrap = true }),
	})
end

-- Every message in the order it was sent. The question that several bots got in the same words stands once.
local function messages(all: { Side }): { any }
	local entries: { { at: string, drawn: any } } = {}
	local asked: { [string]: boolean } = {}
	for _, side in all do
		local exchange = side.exchange
		for i, message in exchange.messages do
			if not (#all > 1 and i == 1 and asked[message.text]) then
				asked[message.text] = asked[message.text] or i == 1
				local name = if message.from == exchange.from then exchange.from_name else exchange.to_name
				table.insert(entries, { at = message.sent_at, drawn = said("exchange." .. message.id, name, message.sent_at, message.text, "text-2") })
			end
			if message.error then
				local reader = if message.from == exchange.from then exchange.to_name else exchange.from_name
				table.insert(entries, { at = message.sent_at .. "~", drawn = said("exchange.error." .. message.id, reader, nil, NOT_READ_YET, "error") })
			end
		end
	end
	table.sort(entries, function(a, b)
		return a.at < b.at
	end)
	local drawn = {}
	for i, entry in entries do
		drawn[i] = entry.drawn
	end
	return drawn
end

return {
	render = function()
		local all = sides()
		if #all == 0 then
			return nil
		end
		local title = if #all > 1 then "Asked " .. #all .. " bots" else title_of(all[1])
		local text = if #all > 1 then has_answered(all) else says(all[1])
		local asks = first_asked(all)
		local busy = any_busy(all)
		local undelivered = #all == 1 and is_undelivered(all[1])
		return ui.col({ key = "exchange", radius = 9, fill = "elevated", border = "border" }, {
			ui.row({
				key = "exchange.head",
				role = "button",
				label = title .. (if busy then ", busy, " else ", ") .. text,
				expanded = open,
				focusable = true,
				gap = 10,
				pl = 10,
				pr = 11,
				py = 8,
				align = "center",
				onPress = function()
					open = not open
				end,
			}, {
				pictures(all, busy),
				ui.text(title, { size = 14, weight = "semibold", color = if undelivered then "error" else "text", noWrap = true }),
				ui.text(if open then "" else text, { size = 13, color = if undelivered then "error" else "text-3", truncate = true, grow = 1, shrink = true, minW = 0 }),
				if asks then question(asks) else nil,
				ui.icon("chevron-down", { size = "small", color = "text-3", rotate = if open then 180 else 0 }),
			}),
			if open then ui.col({ pl = 38, pr = 14, pt = 2, pb = 11, gap = 9 }, messages(all)) else nil,
		})
	end,
}
