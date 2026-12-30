--!strict
--- Fingers and pens on the board. One draws, or moves what it grabs. When there is nothing to do either to, it moves
--- the view, and a tap picks. Two fingers move and zoom the view.

export type Touch = { finger: any, phase: string, x: number, y: number, pen: boolean }
type View = { zoom: number, x: number, y: number }
export type Board = {
	view: () -> View,
	look: (View) -> (),
	--- Whether a finger or pen that lands here draws, or moves what it grabs. The board starts it.
	takes: (Touch) -> boolean,
	move: (Touch) -> (),
	up: (Touch) -> (),
	cancel: () -> (),
	tap: (Touch) -> (),
}

local STILL = 8

return function(board: Board)
	local hands: { Touch } = {}
	local doing: string? = nil
	local was: { view: View, x: number, y: number, wide: number, moved: boolean }

	local function spread(): (number, number, number)
		local a, b = hands[1], hands[2]
		return (a.x + b.x) / 2, (a.y + b.y) / 2, math.max(math.sqrt((a.x - b.x) ^ 2 + (a.y - b.y) ^ 2), 20)
	end

	--- Puts what was under the fingers as they landed at (x, y).
	local function carry(x: number, y: number, by: number)
		local zoom = math.clamp(was.view.zoom * by, 0.1, 6)
		board.look({ zoom = zoom, x = was.x / was.view.zoom + was.view.x - x / zoom, y = was.y / was.view.zoom + was.view.y - y / zoom })
	end

	local function land(e: Touch)
		table.insert(hands, e)
		if #hands == 1 then
			doing = if board.takes(e) then "draws" else "looks"
			was = { view = board.view(), x = e.x, y = e.y, wide = 0, moved = false }
		elseif #hands == 2 and doing ~= "spent" then
			if doing == "draws" then
				board.cancel()
			end
			doing = "pinches"
			local x, y, wide = spread()
			was = { view = board.view(), x = x, y = y, wide = wide, moved = true }
		end
	end

	return function(e: Touch)
		if e.phase == "down" then
			land(e)
			return
		end
		local at: number? = nil
		for i, hand in hands do
			at = if hand.finger == e.finger then i else at
		end
		if not at then
			return
		end
		hands[at] = e
		local ended, cancelled = e.phase ~= "move", e.phase == "cancel"
		if doing == "pinches" and at <= 2 then
			if cancelled then
				board.look(was.view)
			else
				local x, y, wide = spread()
				carry(x, y, wide / was.wide)
			end
		elseif doing == "looks" then
			was.moved = was.moved or math.abs(e.x - was.x) + math.abs(e.y - was.y) > STILL
			if cancelled then
				board.look(was.view)
			elseif was.moved then
				carry(e.x, e.y, 1)
			elseif ended then
				board.tap(e)
			end
		elseif doing == "draws" then
			if cancelled then
				board.cancel()
			else
				board.move(e)
				if ended then
					board.up(e)
				end
			end
		end
		if ended then
			table.remove(hands, at)
			doing = if #hands == 0 then nil else "spent"
		end
	end
end
