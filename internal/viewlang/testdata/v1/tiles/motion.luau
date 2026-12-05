--!strict
-- Motion showcase. Declared motion (Rune runs it): the row-to-detail flight (`matched`), the
-- staggered entrances (`enter`), and rows that slide when the order changes (`layout`).
-- Script-driven motion (this file steps it in `frame`): the rolling number, which renders while
-- it rolls, and a ring of real buttons that orbit through `ui.live` values, which move with no
-- render, each still pressable.
local ui = require("@rune/ui")
local tile = require("@attn/tile")

local agents = {
	{ id = "a1", name = "Planner", score = 72, note = "Splits the work into seeds and orders them." },
	{ id = "a2", name = "Builder", score = 55, note = "Implements one seed and proves it works." },
	{ id = "a3", name = "Reviewer", score = 91, note = "Reads the change against its plan." },
	{ id = "a4", name = "Prototyper", score = 38, note = "Builds options so a choice can be made by trying." },
	{ id = "a5", name = "Pathfinder", score = 64, note = "Investigates until the next step is clear." },
	{ id = "a6", name = "Orchestrator", score = 80, note = "Delegates, advises and judges completion." },
}
local open: string? = nil
local shownRows = 0 -- rows entered so far: the stagger adds one every 60 ms
local staggering: thread? = nil

-- The rolling number: `shown` chases `target` on a spring, one step a frame.
local target, shown, speed = 1284, 1284, 0
-- The orbit: six buttons on a ring, turned by the script on every frame.
local orbiting = true
local angle = 0
local pressed = 0
local t = 0
local R = 78
local chipAt, chipScale, chipTurn = {}, {}, {}
for i = 1, 6 do
	chipAt[i], chipScale[i], chipTurn[i] = ui.live(0, 0), ui.live(1), ui.live(0)
end

local function place()
	for i = 1, 6 do
		local a = angle + (i - 1) / 6 * math.pi * 2
		chipAt[i]:set(math.cos(a) * R, math.sin(a) * R * 0.8)
		chipScale[i]:set(1 + 0.08 * math.sin(t * 3 + i))
		chipTurn[i]:set(math.sin(a) * 8)
	end
end

local function wake()
	tile.animate(orbiting or math.abs(target - shown) > 0.5 or math.abs(speed) > 1)
end

local function stagger()
	if staggering then task.cancel(staggering) end
	shownRows = 0
	staggering = task.spawn(function()
		for i = 1, #agents do
			task.wait(0.06)
			shownRows = i
		end
		staggering = nil
	end)
end

local function shuffle()
	for _, a in agents do
		a.score = math.random(10, 99)
	end
	table.sort(agents, function(a, b) return a.score > b.score end)
end

local function bump(by: number)
	target += by
	wake()
end

local function row(a: any)
	return ui.row({
		key = a.id, layout = true, matched = "agent-" .. a.id, h = 36, px = 12, gap = 10, align = "center", radius = 6,
		fill = "panel", hover = "selected", cursor = "pointer", enter = "fade slide-up:14 spring:0.35:0.2",
		onPress = function() open = a.id end,
	}, {
		ui.text(a.name, { size = 13, weight = "medium" }),
		ui.spacer(),
		ui.box({ w = 110, h = 6, radius = 3, fill = "border-subtle" }, {
			ui.box({ w = `{a.score}%`, h = 6, radius = 3, fill = "accent", layout = true }),
		}),
		ui.text(tostring(a.score), { size = 12, color = "text-2", tabular = true, w = 24 }),
	})
end

local function detail(a: any)
	return ui.col({
		key = "detail", matched = "agent-" .. a.id, grow = 1, pad = 16, gap = 10, radius = 10, fill = "elevated", border = "border", cursor = "pointer",
		onPress = function() open = nil end,
	}, {
		ui.text(a.name, { size = 20, weight = "semibold" }),
		ui.text(a.note, { size = 13, color = "text-2" }),
		ui.text(`Score {a.score}. Press Escape or click to go back.`, { size = 12, color = "text-3" }),
	})
end

local function digits(): any
	local text = tostring(math.floor(shown + 0.5))
	-- Each digit sits in its own box and dips by how fast the number is moving.
	local out = {}
	local dip = math.clamp(speed * 0.004, -6, 6)
	for i = 1, #text do
		table.insert(out, ui.text(string.sub(text, i, i), { key = "d" .. (#text - i), size = 34, weight = "semibold", tabular = true, offset = { y = dip * ((i % 2) * 2 - 1) } }))
	end
	return ui.row({ gap = 1, align = "center", h = 48 }, out)
end

local function orbit(): any
	local chips = {}
	for i = 1, 6 do
		table.insert(chips, ui.box({ key = "chip-" .. i, pin = { left = 100 - 36, top = 100 - 14 }, offset = chipAt[i], scale = chipScale[i], rotate = chipTurn[i] }, {
			ui.button({ label = `+{i * 10}`, look = if i % 2 == 0 then "primary" else nil, onPress = function()
				pressed += 1
				bump(i * 10)
			end }),
		}))
	end
	table.insert(chips, ui.text(`{pressed} pressed`, { pin = { left = 0, top = 92, right = 0 }, size = 12, color = "text-3", textAlign = "center" }))
	return ui.box({ w = 200, h = 200 }, chips)
end

stagger()
place()
wake()

return {
	frame = function(dt: number)
		t += dt
		if orbiting then angle += dt * 0.9 end
		place()
		-- The number: a spring from `shown` to `target`.
		local rolling = shown ~= target or speed ~= 0
		if rolling then
			speed += ((target - shown) * 90 - speed * 17) * dt
			shown += speed * dt
			if math.abs(target - shown) < 0.5 and math.abs(speed) < 1 then
				shown, speed = target, 0
			end
		end
		wake()
		return rolling
	end,
	render = function(view)
		local list = {}
		local shownAgent: any = nil
		for i, a in agents do
			if a.id == open then shownAgent = a end
			if i <= shownRows then table.insert(list, row(a)) end
		end
		return ui.keys({
			keys = { { "s", "shuffle" }, { "e", "replay entrances" }, { "n", "roll the number" }, { "o", "orbit on or off" }, { "Escape", "close" } },
			onKey = function(e: any)
				if e.name == "s" then shuffle()
				elseif e.name == "e" then stagger()
				elseif e.name == "n" then bump(math.random(-400, 900))
				elseif e.name == "o" then orbiting = not orbiting; wake()
				elseif e.name == "Escape" then open = nil
				end
			end,
			autofocus = true,
		}, {
			ui.row({ grow = 1, w = "full", h = "full", pad = 16, gap = 20 }, {
				ui.col({ w = 340, gap = 8 }, {
					ui.row({ gap = 8, align = "center" }, {
						ui.button({ label = "Shuffle", onPress = shuffle }),
						ui.button({ label = "Replay entrances", onPress = stagger }),
					}),
					if shownAgent then detail(shownAgent) else ui.col({ gap = 6 }, list),
				}),
				ui.col({ grow = 1, gap = 14, align = "center" }, {
					ui.text("A number the script rolls", { size = 12, color = "text-3" }),
					digits(),
					ui.row({ gap = 8 }, {
						ui.button({ label = "Roll", look = "primary", onPress = function() bump(math.random(-400, 900)) end }),
						ui.button({ label = "+1", onPress = function() bump(1) end }),
					}),
					ui.text("Buttons the script moves on every frame", { size = 12, color = "text-3", mt = 10 }),
					orbit(),
					ui.switch({ name = "orbit", label = "Orbit", on = orbiting, onToggle = function() orbiting = not orbiting; wake() end }),
				}),
			}),
		})
	end,
}
