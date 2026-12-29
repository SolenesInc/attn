--!strict
local ui = require("@rune/ui")
local store = require("@attn/store")
local from_attn = store.of("attn")
local attn = require("@attn/attn")
local whens = require("./when")

local KINDS = {
	{ key = "every", label = "Every" },
	{ key = "days", label = "On days" },
	{ key = "monthly", label = "Monthly" },
	{ key = "once", label = "Once" },
	{ key = "cron", label = "Cron" },
}
local DAYS = {
	{ day = 1, label = "Mon" },
	{ day = 2, label = "Tue" },
	{ day = 3, label = "Wed" },
	{ day = 4, label = "Thu" },
	{ day = 5, label = "Fri" },
	{ day = 6, label = "Sat" },
	{ day = 0, label = "Sun" },
}

type Form = {
	routine: number?,
	revision: number?,
	zone: string?,
	kind: whens.Kind,
	every: string,
	days: { [number]: boolean },
	picking: boolean,
	saving: boolean,
	refused: string?,
}

local view_only = attn.viewOnly()
local shown: number? = nil
local form: Form? = nil
local busy = false
local refused: string? = nil

local function routine_with(id: number?): any
	local routine = id and from_attn.read.value("automations", tostring(id))
	return if routine and not routine.removed then routine else nil
end

local function routines_of(bot: any): { any }
	local mine: { any } = {}
	for _, automation in from_attn.read.value("automations") or {} do
		if automation.bot == bot.id and not automation.removed then
			table.insert(mine, automation)
		end
	end
	table.sort(mine, function(a, b)
		return a.id < b.id
	end)
	return mine
end

local function run(command: string, args: { [string]: any }, doing: string): boolean
	if busy then
		return false
	end
	busy, refused = true, nil
	local answer = attn.run(command, args)
	busy = false
	if answer.outcome ~= "ok" then
		refused = answer.reason or ("attn could not " .. doing .. " this routine.")
	end
	return answer.outcome == "ok"
end

local function show(id: number?)
	shown, form, refused = id, nil, nil
end

local function open_form(routine: any?)
	local now = attn.now()
	local when = if routine then whens.read(routine.cron, routine.at, now) else whens.fresh(now)
	form = {
		routine = routine and routine.id,
		revision = routine and routine.revision,
		zone = routine and routine.time_zone,
		kind = when.kind,
		every = when.every,
		days = when.days,
		picking = false,
		saving = false,
		refused = nil,
	}
	attn.setText("routine.name", if routine then routine.name else "")
	attn.setText("routine.prompt", if routine then routine.prompt else "")
	attn.setText("routine.date", when.date)
	attn.setText("routine.time", when.time)
	attn.setText("routine.day", when.day)
	attn.setText("routine.cron", when.cron)
	attn.focus("routine.name")
end

local function save(bot: any)
	local open = form
	if not open or open.saving then
		return
	end
	local when = whens.schedule({
		kind = open.kind,
		every = open.every,
		days = open.days,
		day = attn.text("routine.day"),
		date = attn.text("routine.date"),
		time = attn.text("routine.time"),
		cron = attn.text("routine.cron"),
	}, attn.now())
	open.saving, open.refused = true, nil
	local answer = attn.run(if open.routine then "routine.set" else "routine.new", {
		bot = if open.routine then nil else bot.id,
		routine = open.routine,
		revision = open.revision,
		name = attn.text("routine.name"),
		cron = when.cron,
		at = when.at,
		prompt = attn.text("routine.prompt"),
	})
	open.saving = false
	if answer.outcome ~= "ok" then
		open.refused = answer.reason or "attn could not save this routine."
	elseif form == open then
		form = nil
	end
end

local function label(text: string)
	return ui.text(text, { size = 12, color = "text-2" })
end

local function refusal(key: string, text: string?)
	return if text then ui.text(text, { key = key, size = 12, color = "error", role = "status", wrap = true }) else nil
end

local function mark_of(run_shown: any?)
	if not run_shown then
		return ui.box({ w = 10, h = 10 })
	end
	local outcome = run_shown.outcome
	if run_shown.state == "skipped" then
		return ui.box({ w = 10, h = 10, radius = 5, border = "text-3" })
	elseif outcome == "failed" or outcome == "cut_short" or run_shown.state == "failed" then
		return ui.text("×", { size = 18, color = "error" })
	elseif outcome == "answered" then
		return ui.box({ w = 10, h = 10, radius = 5, fill = "success" })
	elseif not outcome then
		return ui.box({ w = 10, h = 10, radius = 5, fill = "working" })
	end
	return ui.box({ w = 10, h = 10, radius = 5, border = "text-3" })
end

local function newest_started(routine: any): any?
	for _, each in routine.runs do
		if each.state ~= "skipped" then
			return each
		end
	end
	return nil
end

local function mark(key: string, run_shown: any?)
	return ui.row({ key = key, w = 14, h = 18, center = true }, { mark_of(run_shown) })
end

local function switch(key: string, routine: any)
	if view_only then
		return if routine.enabled then nil else ui.text("Off", { key = key, size = 12, color = "text-3" })
	end
	return ui.switch({
		key = key,
		name = key,
		label = routine.name,
		hideLabel = true,
		on = routine.enabled,
		disabled = busy,
		onToggle = function(e)
			run("routine.set", { routine = routine.id, enabled = e.on }, "change")
		end,
	})
end

local function rule(key: string)
	return ui.box({ key = key, h = 1, fill = "border-subtle" })
end

local function routine_row(routine: any)
	local key = "routine." .. routine.id
	return ui.col({ key = key }, {
		ui.row({ gap = 10, align = "center", px = 6, py = 8 }, {
			ui.row({
				key = key .. ".open",
				role = "button",
				label = routine.name,
				grow = 1,
				shrink = true,
				minW = 0,
				gap = 10,
				onPress = function()
					show(routine.id)
				end,
			}, {
				mark(key .. ".mark", newest_started(routine)),
				ui.col({ grow = 1, shrink = true, minW = 0, gap = 2 }, {
					ui.text(routine.name, { key = key .. ".name", size = 14, weight = "medium", truncate = true }),
					ui.text(routine.when, { key = key .. ".when", size = 12, color = "text-2", truncate = true }),
				}),
			}),
			switch(key .. ".switch", routine),
		}),
		rule(key .. ".rule"),
	})
end

local function segments(open: Form)
	local parts: { any } = {}
	for i, kind in KINDS do
		local chosen = open.kind == kind.key
		if i > 1 then
			table.insert(parts, ui.box({ w = 1, h = 26, fill = "border" }))
		end
		table.insert(
			parts,
			ui.row({
				key = "routine.kind." .. kind.key,
				role = "radio",
				label = kind.label,
				h = 26,
				px = 11,
				center = true,
				selected = chosen,
				onPress = function()
					open.kind, open.picking = kind.key :: whens.Kind, false
				end,
			}, { ui.text(kind.label, { size = 12, color = if chosen then "text" else "text-2" }) })
		)
	end
	return ui.row({ key = "routine.kinds", role = "group", label = "When", wrap = true }, {
		ui.row({ radius = 6, border = "border", fill = "input", clip = true }, parts),
	})
end

local function time_field()
	return ui.field({ key = "routine.time", label = "Time", placeholder = "09:00", w = 90 })
end

local function zone_label(zone: string?)
	if not zone then
		return nil
	end
	local place = string.gsub(string.match(zone, "[^/]+$") or zone, "_", " ")
	return ui.text(place .. " time", { key = "routine.zone", size = 12, color = "text-2" })
end

local function every_words(every: string): string
	for _, choice in whens.EVERY do
		if choice.key == every then
			return choice.label
		end
	end
	return every
end

local function when_controls(open: Form): { any }
	local zone = zone_label(open.zone)
	if open.kind == "every" then
		return {
			ui.row({ gap = 8, align = "center" }, {
				ui.row({
					key = "routine.every",
					role = "button",
					label = "Interval: " .. every_words(open.every),
					w = 160,
					px = 10,
					py = 7,
					radius = 6,
					fill = "input",
					border = "border",
					hover = "elevated",
					align = "center",
					menuTrigger = true,
					onPress = function()
						open.picking = not open.picking
					end,
				}, {
					ui.text(every_words(open.every), { key = "routine.every.value", size = 13, grow = 1 }),
					ui.text("▾", { size = 12, color = "text-3" }),
				}),
				zone,
			}),
			ui.menu({
				key = "routine.every.menu",
				anchor = "routine.every",
				open = open.picking,
				label = "Interval",
				items = whens.EVERY,
				onPick = function(e)
					open.every, open.picking = e.key, false
				end,
				onDismiss = function()
					open.picking = false
				end,
			}),
		}
	elseif open.kind == "days" then
		local days: { any } = {}
		for _, each in DAYS do
			local on = open.days[each.day] == true
			table.insert(
				days,
				ui.row({
					key = "routine.days." .. each.label,
					role = "checkbox",
					label = each.label,
					h = 26,
					px = 9,
					radius = 6,
					center = true,
					selected = on,
					border = if on then "accent" else "border",
					onPress = function()
						open.days[each.day] = not on
					end,
				}, { ui.text(each.label, { size = 12, color = if on then "text" else "text-2" }) })
			)
		end
		return {
			ui.row({ key = "routine.days", gap = 6, wrap = true }, days),
			ui.row({ gap = 8, align = "center" }, { label("at"), time_field(), zone }),
		}
	elseif open.kind == "monthly" then
		return {
			ui.row({ gap = 8, align = "center" }, {
				label("On day"),
				ui.field({ key = "routine.day", label = "Day of month", placeholder = "1", w = 60 }),
				label("at"),
				time_field(),
				zone,
			}),
		}
	elseif open.kind == "once" then
		return {
			ui.row({ gap = 8, align = "center" }, {
				ui.field({ key = "routine.date", label = "Date", placeholder = "Sat, Dec 20", grow = 1 }),
				time_field(),
				zone,
			}),
		}
	end
	return {
		ui.row({ gap = 8, align = "center" }, {
			ui.field({ key = "routine.cron", label = "Cron", placeholder = "30 8 * * 1-5", grow = 1 }),
			zone,
		}),
	}
end

local function draw_form(bot: any, open: Form)
	local controls: { any } = { label("When"), segments(open) }
	for _, control in when_controls(open) do
		table.insert(controls, control)
	end
	return ui.col({
		key = "routine.form",
		px = 12,
		py = 12,
		gap = 14,
		radius = 10,
		fill = "elevated",
		border = "border",
	}, {
		ui.col({ gap = 6 }, { label("Name"), ui.field({ key = "routine.name", label = "Name" }) }),
		ui.col({ gap = 6 }, controls),
		ui.col({ gap = 6 }, {
			label("What to do"),
			ui.field({
				key = "routine.prompt",
				label = "What to do",
				lines = 3,
				onSubmit = function()
					save(bot)
				end,
			}),
		}),
		refusal("routine.form.refused", open.refused),
		ui.row({ gap = 8, align = "center" }, {
			ui.button({
				key = "routine.save",
				label = "Save",
				look = "primary",
				disabled = open.saving,
				onPress = function()
					save(bot)
				end,
			}),
			ui.button({
				key = "routine.cancel",
				label = "Cancel",
				onPress = function()
					form = nil
				end,
			}),
		}),
	})
end

local function draw_list(bot: any): { any }
	local parts: { any } = {}
	local routines = routines_of(bot)
	if #routines == 0 and not form then
		table.insert(parts, ui.text("No routines yet.", { key = "routines.none", size = 13, color = "text-2" }))
	elseif #routines > 0 then
		local rows: { any } = {}
		for _, routine in routines do
			table.insert(rows, routine_row(routine))
		end
		table.insert(parts, ui.col({ key = "routines.list", role = "list", label = "Routines" }, rows))
	end
	table.insert(parts, refusal("routines.refused", refused))
	if form then
		table.insert(parts, draw_form(bot, form))
	elseif not view_only then
		table.insert(
			parts,
			ui.row({}, {
				ui.button({
					key = "routine.new",
					label = "+ New routine",
					onPress = function()
						open_form(nil)
					end,
				}),
			})
		)
	end
	return parts
end

local function boxed(key: string, text: string)
	return ui.col({ px = 10, py = 8, radius = 6, fill = "input", border = "border" }, {
		ui.text(text, { key = key, size = 14, wrap = true }),
	})
end

local function run_row(bot: any, each: any)
	local key = "run." .. each.id
	local line = each.line
	if not line and each.outcome == "no_reply" then
		line = "Nothing to report"
	elseif not line and not each.outcome and each.state ~= "failed" then
		line = "Working"
	end
	local session = each.session
	return ui.col({ key = key }, {
		ui.row({
			key = key .. ".open",
			role = if session then "button" else nil,
			label = if session then "Open run" else nil,
			gap = 10,
			px = 6,
			py = 8,
			onPress = if session
				then function()
					attn.run("agent.open", { id = session, beside = bot.session_id })
				end
				else nil,
		}, {
			mark(key .. ".mark", each),
			ui.col({ grow = 1, shrink = true, minW = 0, gap = 2 }, {
				ui.text(whens.run_words(each.at, from_attn.read.passed), {
					key = key .. ".at",
					size = 13,
					weight = "medium",
				}),
				if line then ui.text(line, { key = key .. ".line", size = 12, color = "text-2", truncate = true }) else nil,
			}),
			if session then ui.text("›", { size = 16, color = "text-2" }) else nil,
		}),
		rule(key .. ".rule"),
	})
end

local function back()
	return ui.row({}, {
		ui.row({
			key = "routines.back",
			role = "button",
			label = "Routines",
			py = 2,
			onPress = function()
				show(nil)
			end,
		}, { ui.text("‹ Routines", { size = 12, color = "text-2" }) }),
	})
end

local function draw_routine(bot: any, routine: any): { any }
	if form then
		return { back(), draw_form(bot, form) }
	end
	local parts: { any } = {
		back(),
		ui.row({ gap = 10, align = "center" }, {
			ui.text(routine.name, {
				key = "routine.shown.name",
				size = 14,
				weight = "semibold",
				grow = 1,
				shrink = true,
				truncate = true,
			}),
			switch("routine.shown.switch", routine),
		}),
		ui.col({ gap = 6 }, { label("When"), boxed("routine.shown.when", routine.when) }),
		ui.col({ gap = 6 }, { label("What to do"), boxed("routine.shown.prompt", routine.prompt) }),
		if view_only then nil else ui.row({ gap = 8, align = "center" }, {
			ui.button({
				key = "routine.run",
				label = "Run now",
				disabled = busy,
				onPress = function()
					run("routine.run", { routine = routine.id }, "run")
				end,
			}),
			ui.button({
				key = "routine.edit",
				label = "Edit",
				onPress = function()
					open_form(routine)
				end,
			}),
			ui.spacer(),
			ui.button({
				key = "routine.remove",
				label = "Remove",
				look = "danger",
				disabled = busy,
				onPress = function()
					if run("routine.remove", { routine = routine.id, revision = routine.revision }, "remove") then
						show(nil)
					end
				end,
			}),
		}),
		refusal("routine.refused", refused),
	}
	if #routine.runs > 0 then
		local rows: { any } = {}
		for _, each in routine.runs do
			table.insert(rows, run_row(bot, each))
		end
		table.insert(parts, ui.text("Runs", { key = "routine.runs.head", size = 14, weight = "semibold" }))
		table.insert(parts, ui.col({ key = "routine.runs", role = "list", label = "Runs" }, rows))
	end
	return parts
end

return {
	show = show,
	render = function(bot: any)
		local routine = routine_with(shown)
		local parts = if routine then draw_routine(bot, routine) else draw_list(bot)
		local body = ui.col({
			key = "routines.body",
			px = 14,
			py = 16,
			gap = 12,
			scrollY = true,
			grow = 1,
			minH = 0,
		}, parts)
		if not routine and not form then
			return body
		end
		return ui.keys({
			key = "routines.keys",
			grow = 1,
			minH = 0,
			keys = { { "Escape", "Back" } },
			onKey = function()
				if form then
					form = nil
				else
					show(nil)
				end
			end,
		}, { body })
	end,
}
