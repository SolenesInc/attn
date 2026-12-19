--!strict
local ui = require("@rune/ui")
local kept = require("@attn/kept")
local attn = require("@attn/attn")

local DOT = {
	working = "working",
	waiting_input = "waiting",
	needs_approval = "approval",
	pending_approval = "approval",
	idle = "idle",
	launching = "text-2",
}

local function setting(read, name: string): boolean
	return read.value("attn", "settings", name) == "true"
end

local function snoozed(s, read): boolean
	return s.turn_snoozed_until ~= nil and not read.passed(s.turn_snoozed_until)
end

local function offline(s, read): boolean
	local machine = read.item("attn.machines", s.host or "local")
	return machine ~= nil and machine.reachable == false
end

local function order(s, read)
	if s.command_terminal or s.automations_queue then
		return nil
	end
	local here = read.item("attn.placements", s.id)
	if not here and not (s.hidden and setting(read, "queue_mode_enabled") and setting(read, "queue_show_hidden_sessions")) then
		return nil
	end
	if s.crew_member and s.crew_member ~= "" and not setting(read, "queue_crew_enabled") then
		return nil
	end
	if s.parent_session_id and here then
		local parent = read.item("attn.placements", s.parent_session_id)
		if parent and parent.desktop == here.desktop then
			return nil
		end
	end
	if snoozed(s, read) then
		return { "snoozed", s.turn_snoozed_until, s.id }
	end
	if s.turn_owed then
		return { "owed", if offline(s, read) then 1 else 0, if s.priority then 0 else 1, s.turn_opened_at or "", s.id }
	end
	local desktop = here and read.item("attn.desktops", here.desktop)
	return { "settled", if desktop then desktop.order_key else "~", if here then here.order else 0, s.id }
end

local function round(n: number, by: number): number
	return math.floor((n + math.floor(by / 2)) / by)
end

local function age(seconds: number): string
	if seconds < 60 then
		return "now"
	end
	local minutes = round(seconds, 60)
	if minutes < 60 then
		return minutes .. "m"
	end
	local hours = round(minutes, 60)
	if hours < 24 then
		return hours .. "h"
	end
	return round(hours, 24) .. "d"
end

local said: string? = nil

local function name_of(s): string
	if s.label and s.label ~= "" then
		return s.label
	end
	return s.title or s.agent or s.id
end

local function act(command: string, s, done: string)
	local result = attn.run(command, { id = s.id })
	said = if result.outcome == "ok" then done .. " " .. name_of(s) else (result.reason or "attn could not " .. command .. " " .. name_of(s))
end

local function control(key: string, label: string, glyph: string, press)
	return ui.row({ key = key, w = 20, h = 20, center = true, radius = 4, hover = "hover", role = "button", label = label, help = label, onPress = press }, {
		ui.text(glyph, { size = 12, color = "text-2" }),
	})
end

local function row(s, read, at)
	local here = read.item("attn.placements", s.id)
	local desktop = here and read.item("attn.desktops", here.desktop)
	local asks = read.item("attn.asks", s.id)
	local away = offline(s, read)
	local resting = snoozed(s, read)
	local owed = s.turn_owed and not resting
	local name = name_of(s)
	local needs_you = s.state == "waiting_input" or s.state == "pending_approval" or (asks ~= nil and asks.open > 0)
	local lead = { ui.box({ w = 8, h = 8, radius = 4, fill = DOT[s.state] or "text-3" }) }
	if desktop and desktop.slot and desktop.slot > 0 then
		table.insert(lead, ui.text(tostring(desktop.slot), { size = 10, tabular = true, color = "text-3" }))
	end
	local parts = {
		ui.row({ gap = 3, align = "center", w = 20 }, lead),
		ui.text(name, { size = 13, color = "text", grow = 1, shrink = true, truncate = true, weight = if owed and needs_you then "semibold" else nil }),
	}
	if s.delegation_role and s.delegation_role.name then
		table.insert(parts, ui.text(s.delegation_role.name, { size = 11, color = "text-3" }))
	end
	if s.priority then
		table.insert(parts, ui.text("!", { size = 11, color = "waiting", weight = "bold" }))
	end
	if asks and asks.open > 0 then
		table.insert(parts, ui.text(tostring(asks.open), { size = 11, tabular = true, color = "waiting" }))
	end
	local controls = {}
	if not away then
		if resting then
			table.insert(controls, control(s.id .. ".unsnooze", "Unsnooze " .. name, "↩", function()
				act("unsnooze", s, "Unsnoozed")
			end))
		elseif setting(read, "queue_mode_enabled") then
			table.insert(controls, control(s.id .. ".snooze", "Snooze " .. name, "☾", function()
				local result = attn.run("snooze", { id = s.id })
				said = if result.outcome == "ok" then nil else result.reason
			end))
		end
		if owed and setting(read, "queue_mode_enabled") then
			table.insert(controls, control(s.id .. ".settle", "Settle " .. name, "✓", function()
				act("settle", s, "Settled")
			end))
		end
	end
	if #controls > 0 then
		table.insert(parts, ui.row({ key = s.id .. ".controls", gap = 2, revealOnHover = true }, controls))
	end
	if resting then
		table.insert(parts, ui.text(read.clock(s.turn_snoozed_until), { size = 11, mono = true, color = "text-3" }))
	elseif owed and s.turn_opened_at then
		table.insert(parts, ui.text(age(read.since(s.turn_opened_at)), { size = 11, mono = true, color = "text-3" }))
	end
	return ui.row({
		key = s.id,
		h = 28,
		px = 8,
		gap = 6,
		align = "center",
		radius = 6,
		hoverGroup = true,
		hover = "hover",
		fill = if at.selected then "selected" else nil,
		opacity = if away then 0.5 else 1,
		role = "listitem",
		label = "Open " .. name,
		onPress = function()
			act("open", s, "Opened")
		end,
	}, parts)
end

local sessions = kept.list("attn.sessions", { order = order, row = row })

local more_open = false

local function open_key(event)
	local result = attn.run("open", { id = event.key })
	said = if result.outcome == "ok" then nil else result.reason
end

local function plural(n: number, one: string, many: string): string
	return n .. " " .. (if n == 1 then one else many)
end

return {
	render = function()
		local waiting = sessions:count("owed")
		local more = sessions:count("settled") + sessions:count("snoozed")
		local children = {
			ui.row({ key = "head", h = 28, px = 8, gap = 6, align = "center" }, {
				ui.text(if waiting > 0 then waiting .. " waiting" else "Nothing owed", {
					key = "waiting-head",
					size = 13,
					weight = "semibold",
					color = if waiting > 0 then "waiting" else "text-3",
					grow = 1,
				}),
				ui.row({
					key = "more-toggle",
					h = 24,
					px = 6,
					gap = 4,
					align = "center",
					radius = 6,
					hover = "hover",
					role = "button",
					label = if more_open then "Hide more agents" else "Show every agent in this profile",
					onPress = function()
						more_open = not more_open
					end,
				}, {
					ui.text(if more == 0 then "No more agents" else plural(more, "more agent", "more agents"), { size = 12, color = "text-2" }),
					ui.text(if more_open then "▾" else "▸", { size = 11, color = "text-3" }),
				}),
			}),
		}
		if said then
			table.insert(children, ui.text(said, { key = "said", size = 12, color = "text-2", px = 8, py = 4 }))
		end
		table.insert(children, ui.list({
			key = "agents",
			from = sessions,
			sections = if more_open then { "owed", "settled", "snoozed" } else { "owed" },
			onOpen = open_key,
		}))
		return ui.col({ key = "sessions", grow = 1, minH = 0, py = 6 }, children)
	end,
}
