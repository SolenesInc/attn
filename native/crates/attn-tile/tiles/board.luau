--!strict
-- Board with a physical feel. The script owns the dragged card's motion: on every frame it
-- steps a spring that pulls the card toward the pointer, tilts it by its speed, and after the
-- drop flies it into its slot. The cards that make room are ordinary rows with `layout = true`,
-- which Rune springs to their new places.
local ui = require("@rune/ui")
local tile = require("@attn/tile")

type Card = { id: string, title: string, column: number }

local CARD_H, GAP, PAD = 34, 6, 16
local STEP = CARD_H + GAP
local board = tile.value("board")
local names: { string } = board.columns
local columns: { { Card } } = { {}, {}, {}, {} }
for _, c in board.cards do
	table.insert(columns[c.column], c)
end
local saved = tile.state("columns")
if saved then
	local byId = {}
	for _, col in columns do
		for _, c in col do byId[c.id] = c end
	end
	columns = { {}, {}, {}, {} }
	for ci, ids in saved do
		for _, id in ids do table.insert(columns[ci], byId[id]) end
	end
end

local sel = { col = 1, row = 1 }
local moves = 0
-- The card in the hand: where it started, where the pointer wants it (tx, ty), and where the
-- spring has it (x, y) with its speed. After the drop `held` is false and it flies to 0, 0.
local hand: { id: string, col: number, row: number, tx: number, ty: number, x: number, y: number, vx: number, vy: number, held: boolean }? = nil
local STIFF, DAMP = 380, 26

local function colWidth(): number
	local b = tile.box()
	local w = if b.w > 0 then b.w else 900
	return (w - PAD * 2 - 12 * 3) / 4 + 12
end

local function save()
	local ids = {}
	for ci, col in columns do
		ids[ci] = {}
		for _, c in col do table.insert(ids[ci], c.id) end
	end
	tile.setState("columns", ids)
end

local function move(fromCol: number, fromRow: number, toCol: number, toRow: number)
	local card = table.remove(columns[fromCol], fromRow) :: Card
	toRow = math.clamp(toRow, 1, #columns[toCol] + 1)
	table.insert(columns[toCol], toRow, card)
	sel = { col = toCol, row = toRow }
	if fromCol ~= toCol or fromRow ~= toRow then
		moves += 1
		tile.answer("last_move", { card = card.id, from = names[fromCol], to = names[toCol], position = toRow })
		tile.answer("moves", moves)
		save()
	end
	return toRow
end

-- The slot under the card in the hand: its column, and its row among that column's other cards.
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
		tile.animate(true)
	elseif hand and hand.held and e.phase == "move" then
		hand.tx, hand.ty = e.dx, e.dy
	elseif hand and hand.held and e.phase == "up" then
		local tc, tr = target()
		local from = hand
		-- The card changes slots here, so its offset is re-based on the new slot: it stays where
		-- it is on screen, and the spring then carries it home.
		local placed = move(from.col, from.row, tc, tr)
		from.x -= (tc - from.col) * colWidth()
		from.y -= (placed - from.row) * STEP
		from.col, from.row = tc, placed
		from.tx, from.ty, from.held = 0, 0, false
	end
end

local function onKey(e: any)
	if hand then return end
	local col = columns[sel.col]
	if e.shift then
		if e.name == "Left" and sel.col > 1 then move(sel.col, sel.row, sel.col - 1, sel.row)
		elseif e.name == "Right" and sel.col < 4 then move(sel.col, sel.row, sel.col + 1, sel.row)
		elseif e.name == "Up" then move(sel.col, sel.row, sel.col, sel.row - 1)
		elseif e.name == "Down" then move(sel.col, sel.row, sel.col, sel.row + 1)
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

-- The card in the hand moves through live values, which the spring sets on every frame.
local handAt, handTilt, handShift = ui.live(0, 0), ui.live(0), 0

local function hold(h: any)
	handAt:set(h.x, h.y - handShift)
	handTilt:set(math.clamp(h.vx * 0.012, -7, 7))
end

local function card(c: Card, ci: number, ri: number, shift: number)
	local h = if hand and hand.id == c.id then hand else nil
	local selected = sel.col == ci and sel.row == ri
	if h then
		-- In the hand the card takes no room in its lane (the gap at its target does), so it is a
		-- zero-height row whose face hangs out of it, moved by the spring.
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
			tile.animate(false)
			return false
		end
		-- A spring toward the pointer (or toward the slot after the drop), in two half steps so a
		-- slow frame stays stable.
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
			tile.animate(false)
			return true
		end
		return false
	end,
	render = function(view)
		narrow = tile.box().w > 0 and tile.box().w < 640
		local tc, tr = nil, nil
		if hand and hand.held then
			tc, tr = target()
		end
		local cols = {}
		for ci, col in columns do
			local cards = {}
			local placed = 0 -- cards laid out so far, not counting the one in the hand
			local shift = 0 -- how far the gap pushed the hand's own row down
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
