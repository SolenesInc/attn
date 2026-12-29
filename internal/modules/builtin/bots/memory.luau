--!strict
local ui = require("@rune/ui")
local attn = require("@attn/attn")

type Form = { fact: number?, version: number?, saving: boolean, refused: string? }

local view_only = attn.viewOnly()
local shown: number? = nil
local form: Form? = nil
local busy = false
local refused: string? = nil

type Quote = { words: string, at: string }

type Fact = {
	fact: number,
	version: number,
	text: string,
	quote: Quote?,
	doubt: Quote?,
	saved_at: string,
	before: { any },
}

-- The texts that a fact had before, newest first, without what a revert took back.
local function texts_before(versions: { any }): { any }
	local before, at = {}, versions[1]
	while at do
		local earlier = versions[#versions - (at.restored_from or at.version - 1) + 1]
		if earlier and earlier.text ~= at.text then
			table.insert(before, earlier)
		end
		at = earlier
	end
	return before
end

-- The facts that are not removed.
local function facts_of(memory: { any }): { Fact }
	local facts: { Fact } = {}
	for _, held in memory do
		local newest = held.versions[1]
		if not newest.removed then
			table.insert(facts, {
				fact = held.fact,
				version = newest.version,
				text = newest.text,
				quote = newest.quote,
				doubt = newest.doubt,
				saved_at = newest.saved_at,
				before = texts_before(held.versions),
			})
		end
	end
	return facts
end

local function open(fact: number?)
	shown, form, refused = fact, nil, nil
end

local function close_form()
	form = nil
	attn.focus("memory.keys")
end

local function open_form(fact: Fact?)
	form = { fact = fact and fact.fact, version = fact and fact.version, saving = false, refused = nil }
	attn.setText("memory.text", if fact then fact.text else "")
	attn.focus("memory.text")
end

local function save(bot: any)
	local open_now = form
	if not open_now or open_now.saving then
		return
	end
	open_now.saving, open_now.refused = true, nil
	local answer = attn.run("memory.set", {
		bot = bot.id,
		fact = open_now.fact,
		version = open_now.version,
		text = attn.text("memory.text"),
	})
	open_now.saving = false
	if answer.outcome ~= "ok" then
		open_now.refused = answer.reason or "attn could not save this."
	elseif form == open_now then
		close_form()
	end
end

local function change(command: string, bot: any, fact: Fact)
	if busy then
		return
	end
	busy, refused = true, nil
	local answer = attn.run(command, { bot = bot.id, fact = fact.fact, version = fact.version })
	busy = false
	refused = if answer.outcome == "ok" then nil else answer.reason or "attn could not change this."
end

local MONTHS = { "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec" }

local function day_of(at: string): string
	local month, day = string.match(at, "^%d+-(%d+)-(%d+)")
	return if month and day then tonumber(day) .. " " .. MONTHS[tonumber(month) :: number] else ""
end

local function refusal(key: string, text: string?)
	return if text then ui.text(text, { key = key, size = 12, color = "error", role = "status", wrap = true }) else nil
end

local function said(key: string, version: any, color: string)
	local quote = version.quote
	local words = if quote
		then "You said “" .. quote.words .. "” · " .. day_of(quote.at)
		else "You wrote this here · " .. day_of(version.saved_at)
	return ui.text(words, { key = key, size = 12, color = color, wrap = true })
end

local function draw_form(bot: any, open_now: Form)
	return ui.col({ key = "memory.form", gap = 8, py = 8, px = 6 }, {
		ui.field({
			key = "memory.text",
			label = "What to remember",
			onSubmit = function()
				save(bot)
			end,
		}),
		refusal("memory.form.refused", open_now.refused),
		ui.row({ gap = 8, align = "center" }, {
			ui.button({
				key = "memory.save",
				label = "Save",
				look = "primary",
				disabled = open_now.saving,
				onPress = function()
					save(bot)
				end,
			}),
			ui.button({ key = "memory.cancel", label = "Cancel", onPress = close_form }),
		}),
	})
end

local function details(bot: any, fact: Fact)
	local parts: { any } = {}
	for i, before in fact.before do
		table.insert(
			parts,
			ui.col({ key = "memory.before." .. i, gap = 2 }, {
				ui.rich({ "Before: ", { text = before.text, strike = true } }, { size = 13, color = "text-2", wrap = true }),
				said("memory.before.said." .. i, before, "text-3"),
			})
		)
	end
	if not view_only then
		table.insert(
			parts,
			ui.row({ gap = 8, align = "center" }, {
				if fact.doubt
					then ui.button({
						key = "memory.keep",
						label = "Still right",
						disabled = busy,
						onPress = function()
							change("memory.keep", bot, fact)
						end,
					})
					else nil,
				ui.button({
					key = "memory.edit",
					label = "Edit",
					onPress = function()
						open_form(fact)
					end,
				}),
				ui.spacer(),
				ui.button({
					key = "memory.remove",
					label = "Remove",
					look = "danger",
					disabled = busy,
					onPress = function()
						change("memory.remove", bot, fact)
					end,
				}),
			})
		)
	end
	table.insert(parts, refusal("memory.refused", refused))
	return ui.col({ key = "memory.details", gap = 10, px = 6, pb = 12 }, parts)
end

local function fact_row(bot: any, fact: Fact)
	local key = "memory." .. fact.fact
	local unfolded = shown == fact.fact
	local editing = unfolded and form
	return ui.col({ key = key }, {
		if editing
			then draw_form(bot, editing)
			else ui.row({
				key = key .. ".open",
				role = "button",
				label = fact.text,
				expanded = unfolded,
				gap = 10,
				align = "center",
				px = 6,
				py = 9,
				onPress = function()
					open(if unfolded then nil else fact.fact)
				end,
			}, {
				ui.col({ grow = 1, shrink = true, minW = 0, gap = 3 }, {
					ui.text(fact.text, { key = key .. ".text", size = 14, wrap = true }),
					said(key .. ".said", fact, "text-2"),
					if fact.doubt
						then ui.text(
							"Not sure: later you said “" .. fact.doubt.words .. "” · " .. day_of(fact.doubt.at),
							{ key = key .. ".doubt", size = 12, color = "warning", wrap = true }
						)
						else nil,
				}),
				ui.icon("chevron-down", { size = "small", color = "muted", rotate = if unfolded then 0 else -90 }),
			}),
		if unfolded and not editing then details(bot, fact) else nil,
		ui.box({ key = key .. ".rule", h = 1, fill = "border-subtle" }),
	})
end

return {
	show = open,
	render = function(bot: any)
		local parts: { any } = {}
		local facts = bot.memory and facts_of(bot.memory)
		if facts and #facts == 0 and not form then
			table.insert(parts, ui.text("Nothing remembered yet.", { key = "memory.none", size = 13, color = "text-2" }))
		elseif facts then
			local rows: { any } = {}
			for _, fact in facts do
				table.insert(rows, fact_row(bot, fact))
			end
			table.insert(parts, ui.col({ key = "memory.list", role = "list", label = "Memory" }, rows))
		end
		if form and not form.fact then
			table.insert(parts, draw_form(bot, form))
		elseif not view_only then
			table.insert(
				parts,
				ui.row({}, {
					ui.button({
						key = "memory.new",
						label = "+ Add",
						onPress = function()
							shown = nil
							open_form(nil)
						end,
					}),
				})
			)
		end
		return ui.keys({
			key = "memory.keys",
			grow = 1,
			minH = 0,
			keys = { { "Escape", "Back" } },
			onKey = function()
				if form then
					close_form()
				else
					open(nil)
				end
			end,
		}, {
			ui.col({ key = "memory.body", px = 14, py = 16, gap = 12, scrollY = true, grow = 1, minH = 0 }, parts),
		})
	end,
}
