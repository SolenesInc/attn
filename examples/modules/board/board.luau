--!strict
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local kept = require("@attn/kept")

type Card = { id: string, title: string, column: number }

local CARD_H, GAP, PAD = 34, 6, 16
local STEP = CARD_H + GAP
local names: { string } = { "Backlog", "Doing", "Review", "Done" }
local initialCards: { Card } = {
	{ id = "c-1", title = "Write the brief", column = 1 },
	{ id = "c-2", title = "Sketch the tile", column = 1 },
	{ id = "c-3", title = "Measure the budgets", column = 1 },
	{ id = "c-4", title = "Draw the board", column = 2 },
	{ id = "c-5", title = "Wire the answers", column = 2 },
	{ id = "c-6", title = "Read the errors", column = 3 },
	{ id = "c-7", title = "Record the tile", column = 3 },
	{ id = "c-8", title = "Plant the plot", column = 4 },
}

local cardsById: { [string]: Card } = {}
local columns: { { Card } } = { {}, {}, {}, {} }
for _, c in initialCards do
	cardsById[c.id] = c
	table.insert(columns[c.column], c)
end

local sel = { col = 1, row = 1 }
local hand: { id: string, col: number, row: number, tx: number, ty: number, x: number, y: number, vx: number, vy: number, held: boolean }? = nil
local STIFF, DAMP = 380, 26
local lastSavedSig = ""

local function orderSignature(ids: { { string } }): string
	local parts = {}
	for ci = 1, #names do
		local col = ids[ci]
		if type(col) == "table" then
			table.insert(parts, table.concat(col, ","))
		else
			table.insert(parts, "")
		end
	end
	return table.concat(parts, "|")
end

local function columnIds(): { { string } }
	local ids: { { string } } = {}
	for ci, col in columns do
		ids[ci] = {}
		for _, c in col do
			table.insert(ids[ci], c.id)
		end
	end
	return ids
end

local function syncSavedOrder()
	if hand ~= nil then
		return
	end
	local saved = kept.read.value("board", "columns", "order")
	if type(saved) ~= "table" then
		return
	end
	local sig = orderSignature(saved)
	if sig == "" or sig == lastSavedSig then
		return
	end
	local nextCols: { { Card } } = { {}, {}, {}, {} }
	local placed: { [string]: boolean } = {}
	for ci = 1, #names do
		local ids = saved[ci]
		if type(ids) == "table" then
			for _, id in ids do
				if type(id) == "string" and cardsById[id] and not placed[id] then
					table.insert(nextCols[ci], cardsById[id])
					placed[id] = true
				end
			end
		end
	end
	for _, c in initialCards do
		if not placed[c.id] then
			table.insert(nextCols[c.column], c)
		end
	end
	columns = nextCols
	lastSavedSig = sig
	sel.row = math.clamp(sel.row, 1, math.max(1, #columns[sel.col]))
end

local function colWidth(): number
	local b = attn.box()
	local w = if b.w > 0 then b.w else 900
	return (w - PAD * 2 - 12 * 3) / 4 + 12
end

local function save()
	local ids = columnIds()
	lastSavedSig = orderSignature(ids)
	attn.run("data.put", { path = "columns/order", value = ids })
end

local function move(fromCol: number, fromRow: number, toCol: number, toRow: number): (number, boolean)
	local card = table.remove(columns[fromCol], fromRow) :: Card
	toRow = math.clamp(toRow, 1, #columns[toCol] + 1)
	table.insert(columns[toCol], toRow, card)
	sel = { col = toCol, row = toRow }
	return toRow, fromCol ~= toCol or fromRow ~= toRow
end

local function target(): (number, number)
	local h = hand :: any
	local col = math.clamp(h.col + math.floor(h.tx / colWidth() + 0.5), 1, 4)
	local others = #columns[col] - (if col == h.col then 1 else 0)
	local row = math.clamp(h.row + math.floor(h.ty / STEP + 0.5), 1, others + 1)
	return col, row
end

local function onDrag(c: Card, ci: number, ri: number, e: any)
	if e.phase == "down" then
		hand = { id = c.id, col = ci, row = ri, tx = 0, ty = 0, x = 0, y = 0, vx = 0, vy = 0, held = true }
		sel = { col = ci, row = ri }
		attn.everyFrame(true)
	elseif hand and hand.held and e.phase == "move" then
		hand.tx, hand.ty = e.dx, e.dy
	elseif hand and hand.held and e.phase == "up" then
		local tc, tr = target()
		local from = hand
		local placed, changed = move(from.col, from.row, tc, tr)
		from.x -= (tc - from.col) * colWidth()
		from.y -= (placed - from.row) * STEP
		from.col, from.row = tc, placed
		from.tx, from.ty, from.held = 0, 0, false
		if changed then
			save()
		end
	end
end

local function onKey(e: any)
	if hand then return end
	local col = columns[sel.col]
	if e.shift then
		local changed = false
		if e.name == "Left" and sel.col > 1 then _, changed = move(sel.col, sel.row, sel.col - 1, sel.row)
		elseif e.name == "Right" and sel.col < 4 then _, changed = move(sel.col, sel.row, sel.col + 1, sel.row)
		elseif e.name == "Up" then _, changed = move(sel.col, sel.row, sel.col, sel.row - 1)
		elseif e.name == "Down" then _, changed = move(sel.col, sel.row, sel.col, sel.row + 1)
		end
		if changed then
			save()
		end
		return
	end
	if e.name == "Up" then sel.row = math.max(1, sel.row - 1)
	elseif e.name == "Down" then sel.row = math.min(#col, sel.row + 1)
	elseif e.name == "Left" then
		sel.col = math.max(1, sel.col - 1)
		sel.row = math.clamp(sel.row, 1, math.max(1, #columns[sel.col]))
	elseif e.name == "Right" then
		sel.col = math.min(4, sel.col + 1)
		sel.row = math.clamp(sel.row, 1, math.max(1, #columns[sel.col]))
	end
end

local narrow = false

local function face(c: Card, lifted: boolean, selected: boolean)
	return ui.row({
		w = "full", h = CARD_H, px = if narrow then 8 else 10, gap = 8, align = "center", radius = 6, enter = "none", exit = "none",
		fill = if lifted then "elevated" else "panel",
		border = if selected then "focus" elseif lifted then "border-hover" else "border-subtle",
		borderWidth = if selected then 2 else 1,
	}, {
		ui.text(c.title, { size = 13, weight = "medium", enter = "none", exit = "none" }),
		ui.spacer(),
		if narrow then nil else ui.text(c.id, { size = 11, color = "text-3", enter = "none", exit = "none" }),
	})
end

local handAt, handTilt, handShift = ui.live(0, 0), ui.live(0), 0

local function hold(h: any)
	handAt:set(h.x, h.y - handShift)
	handTilt:set(math.clamp(h.vx * 0.012, -7, 7))
end

local function card(c: Card, ci: number, ri: number, shift: number)
	local h = if hand and hand.id == c.id then hand else nil
	local selected = sel.col == ci and sel.row == ri
	if h then
		handShift = shift
		hold(h)
		return ui.drag({
			key = c.id, w = "full", h = if h.held then 0 else nil, mb = if h.held then -GAP else nil, raise = true,
			offset = handAt, rotate = handTilt, scale = if h.held then 1.05 else 1.02,
			cursor = "grabbing", enter = "none", exit = "none",
			onDrag = function(e: any) onDrag(c, ci, ri, e) end,
		}, { ui.box({ w = "full", enter = "none", exit = "none" }, { face(c, true, selected) }) })
	end
	return ui.drag({
		key = c.id, w = "full", layout = true, cursor = "grab", enter = "none", exit = "none",
		onDrag = function(e: any) onDrag(c, ci, ri, e) end,
	}, { ui.box({ w = "full", enter = "none", exit = "none" }, { face(c, false, selected) }) })
end

return {
	frame = function(dt: number)
		local h = hand
		if not h then
			attn.everyFrame(false)
			return false
		end
		for _ = 1, 2 do
			local step = dt / 2
			h.vx += (STIFF * (h.tx - h.x) - DAMP * h.vx) * step
			h.vy += (STIFF * (h.ty - h.y) - DAMP * h.vy) * step
			h.x += h.vx * step
			h.y += h.vy * step
		end
		hold(h)
		if not h.held and math.abs(h.x) + math.abs(h.y) < 0.5 and math.abs(h.vx) + math.abs(h.vy) < 4 then
			hand = nil
			attn.everyFrame(false)
			return true
		end
		return false
	end,
	render = function()
		syncSavedOrder()
		narrow = attn.box().w > 0 and attn.box().w < 640
		local tc, tr = nil, nil
		if hand and hand.held then
			tc, tr = target()
		end
		local cols = {}
		for ci, col in columns do
			local cards = {}
			local placed = 0
			local shift = 0
			for ri, c in col do
				local inHand = hand ~= nil and hand.held and hand.id == c.id
				if tc == ci and tr == placed + 1 and not inHand then
					table.insert(cards, ui.box({ key = "gap", w = "full", h = CARD_H, radius = 6, border = "focus", fill = "selected", layout = true, enter = "fade spring:0.15", exit = "none" }))
					tr = nil
				elseif tc == ci and tr == placed + 1 and inHand then
					table.insert(cards, ui.box({ key = "gap", w = "full", h = CARD_H, radius = 6, border = "focus", fill = "selected", layout = true, enter = "fade spring:0.15", exit = "none" }))
					shift = STEP
					tr = nil
				end
				table.insert(cards, card(c, ci, ri, if inHand then shift else 0))
				if not inHand then placed += 1 end
			end
			if tc == ci and tr ~= nil then
				table.insert(cards, ui.box({ key = "gap", w = "full", h = CARD_H, radius = 6, border = "focus", fill = "selected", layout = true, enter = "fade spring:0.15", exit = "none" }))
			end
			table.insert(cols, ui.col({ key = "col-" .. ci, grow = 1, w = 0, h = "full", gap = 8, raise = hand ~= nil and hand.col == ci }, {
				ui.row({ gap = 6, align = "center", px = 4 }, {
					ui.text(names[ci], { size = 12, weight = "semibold", color = "text-2" }),
					ui.text(tostring(#col), { size = 12, color = "text-3", tabular = true }),
				}),
				ui.col({ key = "lane-" .. ci, grow = 1, w = "full", gap = GAP, pad = 6, radius = 8, border = if tc == ci then "focus" else "border-subtle" }, cards),
			}))
		end
		return ui.keys({
			key = "board.keys",
			keys = { { "Left", "select, and with Shift move the card" }, { "Right" }, { "Up" }, { "Down" } },
			onKey = onKey, autofocus = true,
		}, {
			ui.col({ grow = 1, w = "full", h = "full", gap = 10, pad = if narrow then 8 else PAD }, {
				ui.text("Drag a card, or pick one with the arrows and move it with Shift+arrows.", { size = 13, color = "text-2" }),
				ui.row({ grow = 1, w = "full", gap = if narrow then 6 else 12 }, cols),
			}),
		})
	end,
}
