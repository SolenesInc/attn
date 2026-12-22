--!strict
-- Driftlight: an original arcade game. 240 motes drift over the field: 40 sparks to gather and
-- 200 embers to avoid. Space sends a pulse that throws embers back.
-- Everything on the field is drawn by this script on a canvas, once a frame. The canvas paints
-- again on its own, so a frame returns false unless the header above it changed.
local ui = require("@rune/ui")
local tile = require("@attn/tile")

local cv = tile.canvas("field")

local N, SPARKS = 240, 40
local REC = 24 -- a mote: x, y, vx, vy, r, kind (0 ember, 1 spark), as f32
local motes = buffer.create(N * REC)
local dots = buffer.create(N * 16) -- what cv:circles reads: x, y, r (f32), colour (u32)

local W, H = 0, 0
local px, py, pvx, pvy = 0, 0, 0, 0
local score, lives, best = 0, 3, (tile.state("best") or 0) :: number
local state = "ready" -- ready | playing | paused | over
local elapsed, safe, pulse, cooldown = 0, 0, -1, 0
local KEYS = "Arrows or WASD steer · Space pulses · P pauses"
local note = "Enter or a touch starts. " .. KEYS
local seed = 7
local dark: boolean? = nil
local EMBER, SPARK, SHIP, RING, HURT = 0, 0, 0, 0, 0

local function rnd(): number
	seed = (seed * 1103515245 + 12345) % 2147483648
	return seed / 2147483648
end

local function place(i: number, kind: number)
	local o = i * REC
	local edge = rnd()
	-- New motes come in from an edge, so nothing appears on top of the lantern.
	local x, y = rnd() * W, rnd() * H
	if edge < 0.5 then x = if edge < 0.25 then 0 else W else y = if edge < 0.75 then 0 else H end
	local speed = (if kind == 1 then 14 else 18) + rnd() * 30 + math.min(elapsed, 120) * 0.4
	local a = rnd() * math.pi * 2
	buffer.writef32(motes, o, x)
	buffer.writef32(motes, o + 4, y)
	buffer.writef32(motes, o + 8, math.cos(a) * speed)
	buffer.writef32(motes, o + 12, math.sin(a) * speed)
	buffer.writef32(motes, o + 16, if kind == 1 then 6 else 2.5 + rnd() * 3)
	buffer.writef32(motes, o + 20, kind)
end

local function reset()
	score, lives, elapsed, safe, pulse, cooldown = 0, 3, 0, 2, -1, 0
	px, py, pvx, pvy = W / 2, H / 2, 0, 0
	for i = 0, N - 1 do
		place(i, if i < SPARKS then 1 else 0)
	end
end

local function start()
	if W == 0 then return end
	reset()
	state = "playing"
	note = KEYS
	tile.animate(true)
end

local function stop(why: string, text: string)
	state = why
	note = text
	tile.animate(false)
	if score > best then
		best = score
		tile.setState("best", best)
	end
end

local function draw()
	cv:clear()
	local alive = state ~= "ready"
	if alive then
		cv:circles(dots, N)
		if pulse >= 0 then
			local ring = {}
			for k = 0, 48 do
				local a = k / 48 * math.pi * 2
				table.insert(ring, px + math.cos(a) * pulse)
				table.insert(ring, py + math.sin(a) * pulse)
			end
			cv:path(ring, 2, RING)
		end
		local blink = safe > 0 and math.floor(safe * 10) % 2 == 0
		cv:circle(px, py, 9, if blink then HURT else SHIP)
		cv:circle(px, py, 4, "tile")
	end
end

local function step(dt: number)
	elapsed += dt
	safe = math.max(safe - dt, 0)
	cooldown = math.max(cooldown - dt, 0)
	-- The lantern: thrust from the held keys, with drag.
	local ax, ay = 0, 0
	if tile.key("Left") or tile.key("a") then ax -= 1 end
	if tile.key("Right") or tile.key("d") then ax += 1 end
	if tile.key("Up") or tile.key("w") then ay -= 1 end
	if tile.key("Down") or tile.key("s") then ay += 1 end
	-- Touch, or a held mouse button: the lantern thrusts toward the finger.
	local mx, my, inside, down = cv:pointer()
	if inside and down then
		local dx, dy = mx - px, my - py
		local far = math.sqrt(dx * dx + dy * dy)
		if far > 12 then ax, ay = dx / far, dy / far end
	end
	pvx = (pvx + ax * 900 * dt) * (1 - 3 * dt)
	pvy = (pvy + ay * 900 * dt) * (1 - 3 * dt)
	px = math.clamp(px + pvx * dt, 9, W - 9)
	py = math.clamp(py + pvy * dt, 9, H - 9)
	if pulse >= 0 then
		pulse += 520 * dt
		if pulse > 260 then pulse = -1 end
	end
	for i = 0, N - 1 do
		local o = i * REC
		local x, y = buffer.readf32(motes, o), buffer.readf32(motes, o + 4)
		local vx, vy = buffer.readf32(motes, o + 8), buffer.readf32(motes, o + 12)
		local r, kind = buffer.readf32(motes, o + 16), buffer.readf32(motes, o + 20)
		local dx, dy = x - px, y - py
		local d2 = dx * dx + dy * dy
		-- The pulse front throws embers outward.
		if pulse >= 0 and kind == 0 then
			local d = math.sqrt(d2)
			if math.abs(d - pulse) < 14 and d > 1 then
				vx += dx / d * 900 * dt
				vy += dy / d * 900 * dt
			end
		end
		x += vx * dt
		y += vy * dt
		if x < -8 then x = W + 8 elseif x > W + 8 then x = -8 end
		if y < -8 then y = H + 8 elseif y > H + 8 then y = -8 end
		local reach = r + 9
		if d2 < reach * reach then
			if kind == 1 then
				score += 10
				place(i, 1)
				x, y = buffer.readf32(motes, o), buffer.readf32(motes, o + 4)
				vx, vy = buffer.readf32(motes, o + 8), buffer.readf32(motes, o + 12)
			elseif safe == 0 then
				lives -= 1
				safe = 1.5
			end
		end
		buffer.writef32(motes, o, x)
		buffer.writef32(motes, o + 4, y)
		buffer.writef32(motes, o + 8, vx)
		buffer.writef32(motes, o + 12, vy)
		local d = i * 16
		buffer.writef32(dots, d, x)
		buffer.writef32(dots, d + 4, y)
		buffer.writef32(dots, d + 8, r)
		buffer.writeu32(dots, d + 12, if kind == 1 then SPARK else EMBER)
	end
	if lives <= 0 then
		stop("over", "Game over. Press Enter to play again")
	end
end

tile.changed:Connect(function(name: string, what: any)
	-- A game the user left is paused when they come back: no frame ran while it was hidden.
	if name == "shown" and state == "playing" then
		stop("paused", "Paused while hidden. Press P to go on")
	end
end)

local function onKey(e: any)
	if e.name == "Enter" and state ~= "playing" and state ~= "paused" then
		start()
	elseif e.name == "p" and state == "playing" then
		stop("paused", "Paused. Press P to go on")
	elseif e.name == "p" and state == "paused" then
		state = "playing"
		note = KEYS
		tile.animate(true)
	elseif e.name == "Space" and state == "playing" and cooldown == 0 then
		pulse, cooldown = 0, 3
	end
end

-- A press on the field starts or resumes the game where there is no keyboard.
local function onTouch(e: any)
	if not e.down then return end
	if state == "paused" then
		onKey({ name = "p" })
	elseif state ~= "playing" then
		start()
	end
end

local function header(): string
	return `{score} {lives} {best} {math.ceil(cooldown)} {state} {note}`
end

local function stat(label: string, value: string, color: string?)
	return ui.row({ gap = 6, align = "center" }, {
		ui.text(label, { size = 12, color = "text-3" }),
		ui.text(value, { size = 14, weight = "semibold", tabular = true, color = color or "text" }),
	})
end

return {
	frame = function(dt: number)
		W, H = cv:size()
		if W == 0 then return end
		local shown = header()
		step(dt)
		draw()
		return header() ~= shown
	end,
	render = function(view)
		if view.dark ~= dark then
			dark = view.dark
			EMBER, SPARK = cv:color("warning"), cv:color("accent")
			SHIP, RING, HURT = cv:color("text"), cv:color("accent", 0.6), cv:color("error")
		end
		W, H = cv:size()
		if state ~= "playing" then draw() end
		return ui.keys({
			keys = { { "Left", "steer (arrows or WASD)" }, { "Right", "" }, { "Up", "" }, { "Down", "" }, { "a", "" }, { "d", "" }, { "w", "" }, { "s", "" }, { "Space", "pulse" }, { "p", "pause" }, { "Enter", "start" } },
			onKey = onKey, autofocus = true,
		}, {
			ui.col({ grow = 1, w = "full", h = "full" }, {
				ui.row({ px = 14, h = 36, gap = 18, align = "center" }, {
					stat("Score", tostring(score)),
					stat("Lives", string.rep("●", math.max(lives, 0)), "error"),
					stat("Best", tostring(best)),
					stat("Pulse", if cooldown == 0 then "ready" else string.format("%.0f s", math.ceil(cooldown)), if cooldown == 0 then "success" else "text-3"),
				}),
				ui.text(note, { size = 13, color = "text-2", px = 14, pb = 8 }),
				ui.box({ grow = 1, w = "full", fill = "panel" }, {
					ui.canvas({ draw = "field", w = "full", h = "full", onPointer = onTouch }),
				}),
			}),
		})
	end,
}
