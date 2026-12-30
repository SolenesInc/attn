--!strict
local ui = require("@rune/ui")
local attn = require("@attn/attn")

local LEAP = 5
local SPEEDS = { 0.25, 0.5, 1, 1.5, 2 }
local STRIP_RESTS_AFTER = 3

local clip = attn.video("clip")
local pointer_over = false

local function toggle_playing()
	local now = clip:status()
	if now.state ~= "ready" then
		return
	end
	if now.playing then
		clip:pause()
	else
		clip:play()
	end
end

local function leap(seconds: number)
	if clip:status().state == "ready" then
		clip:seek(clip:at() + seconds)
	end
end

local function change_speed(by: number)
	local speed = clip:status().speed
	local at = 1
	while at < #SPEEDS and SPEEDS[at] < speed do
		at += 1
	end
	clip:setSpeed(SPEEDS[math.clamp(at + by, 1, #SPEEDS)])
end

local function toggle_filling()
	attn.fillWindow(not attn.fillsWindow())
end

local does: { [string]: () -> () } = {
	Space = toggle_playing,
	Left = function()
		leap(-LEAP)
	end,
	Right = function()
		leap(LEAP)
	end,
	[","] = function()
		clip:step(-1)
	end,
	["."] = function()
		clip:step(1)
	end,
	["["] = function()
		change_speed(-1)
	end,
	["]"] = function()
		change_speed(1)
	end,
	f = toggle_filling,
}

local function clock(seconds: number): string
	local whole = math.floor(math.max(seconds, 0))
	local hours, minutes = whole // 3600, whole // 60 % 60
	if hours > 0 then
		return string.format("%d:%02d:%02d", hours, minutes, whole % 60)
	end
	return string.format("%d:%02d", minutes, whole % 60)
end

local function time(now): string
	if now.state ~= "ready" then
		return "0:00 / –:––"
	end
	local at = clock(clip:at())
	if now.stepped then
		local hundredths = math.round(clip:at() * 100)
		at = string.format("%s.%02d", clock(hundredths / 100), hundredths % 100)
	end
	local speed = if now.speed == 1 then "" else `{now.speed}× · `
	return `{speed}{at} / {clock(now.length or 0)}`
end

local function controls(now, keys, fills: boolean)
	local quiet = now.playing and not pointer_over and not fills
	local shown = if quiet then 0 else 1
	local loading = now.state ~= "ready"
	return {
		ui.row({ w = "full", minW = 0, gap = 8, align = "center" }, {
			ui.row({ opacity = shown }, {
				ui.button({
					key = "play",
					icon = if now.playing then "pause" else "play",
					label = if now.playing then "Pause" else "Play",
					size = "large",
					disabled = loading,
					onPress = toggle_playing,
				}),
			}),
			ui.slider({
				key = "position",
				video = "clip",
				label = "Position",
				look = if quiet then "quiet" else nil,
			}),
			if now.waiting then ui.spinner({ key = "waiting" }) else nil,
			ui.words(time(now), { key = "time", type = "mono", color = "text-2", truncate = true }),
			ui.row({ opacity = shown }, {
				ui.button({
					key = "screen",
					icon = if fills then "leave-full-screen" else "full-screen",
					label = if fills then "Leave full screen" else "Full screen",
					size = "large",
					disabled = loading,
					onPress = toggle_filling,
				}),
			}),
		}),
		ui.row({ w = "full", opacity = shown }, { ui.keyHints({ key = "hints", keys = keys }) }),
	}
end

local function render()
	local file = attn.subject()
	if type(file) ~= "table" or file.attn ~= "file" then
		return ui.col({ w = "full", h = "full", center = true, pad = 16 }, {
			ui.words("Open this video again.", { key = "reopen", color = "text-2" }),
		})
	end
	local now = clip:status()
	local fills = attn.fillsWindow()
	local keys = {
		{ "Space", if now.playing then "pause" else "play" },
		{ { "Left", "Right" }, "5 s" },
		{ { ",", "." }, "frame" },
		{ { "[", "]" }, "speed" },
		{ "f", if fills then "leave full screen" else "full screen" },
	}
	local rests = fills and now.playing and attn.screenIdle(STRIP_RESTS_AFTER)
	local failed = now.state == "failed"

	return ui.keys({
		key = "player",
		autofocus = true,
		keys = keys,
		onKey = function(event)
			if event.shift and (event.name == "Left" or event.name == "Right") then
				return
			end
			does[event.name]()
		end,
	}, {
		ui.box({
			w = "full",
			grow = 1,
			minH = 0,
			onHover = function(event)
				pointer_over = event.entered
			end,
		}, {
			ui.col({ w = "full", h = "full", minH = 0, center = true }, {
				ui.video({ key = "clip", file = file }),
				if not fills
					then ui.col({
						key = "foot",
						w = "full",
						px = 12,
						py = 8,
						gap = 8,
						fill = "panel",
						opacity = if failed then 0 else 1,
					}, controls(now, keys, fills))
					else nil,
			}),
			if fills and not failed and not rests
				then ui.row({ pin = { left = 0, right = 0, bottom = 24 }, justify = "center" }, {
					ui.col({
						key = "strip",
						w = "full",
						maxW = 640,
						px = 12,
						py = 8,
						gap = 8,
						fill = "elevated",
						border = "border",
						radius = 8,
					}, controls(now, keys, fills)),
				})
				else nil,
		}),
	})
end

return { render = render }
