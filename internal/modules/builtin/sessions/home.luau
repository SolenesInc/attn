--!strict
local ui = require("@rune/ui")
local store = require("@attn/store")
local from_attn = store.of("attn")
local attn = require("@attn/attn")
local bands = require("./home_bands")
local rules = require("./rules")
local trees = require("./tree")

local CARET_DOWN = "\u{f0d7}"
local CARET_RIGHT = "\u{f0da}"
local CHECK = "\u{f00c}"
local UNDO = "↩"
local FOLLOW = "Take me to the next agent that needs you"
local INK: { [string]: string } = {
	working = "working", waiting_input = "waiting", pending_approval = "approval", scheduled = "scheduled",
	failed = "error", launching = "text-3", idle = "idle", recoverable = "idle",
}
local WAKES: { [string]: string } = { open_session = "rings its open session", member = "starts a session for it" }

local agents = from_attn.list("sessions", { order = bands.agent })
local followable = from_attn.list("sessions", { order = bands.follows })
local asks = from_attn.list("asks", { order = bands.ask })
local queue = from_attn.list("queue", { order = bands.entry })
local branches = from_attn.list("queue_tree", { order = bands.branch })
local waits = from_attn.list("waits", { order = bands.wait })

type Control = { name: string, label: string, letter: string, command: string, id: string, face: string?, settles: boolean? }
type Stop = { key: string, open: () -> (), controls: { Control } }

local active_key: string? = nil
local last_at = 1
local snoozed_folded = false
local phase: { [string]: string } = {}
local why: { [string]: string } = {}
local notice: string? = nil

local function report(result)
	notice = if result.outcome == "ok" then nil else result.reason or "attn did not answer"
end

local function control_key(row: string, control: Control): string
	return row .. "." .. control.name
end

local function run(row: string, control: Control)
	local key = control_key(row, control)
	if phase[key] == "busy" then
		return
	end
	phase[key] = "busy"
	local result = attn.run(control.command, { id = control.id })
	phase[key] = if result.outcome ~= "ok" then "failed" elseif control.settles then "done" else nil
	why[key] = result.reason or "attn did not answer"
end

local function new_session()
	report(attn.run("session.new"))
end

local function follow(on: boolean)
	report(attn.run("session.follow", { on = on }))
end

local function plain(subject: string): string
	local shown = string.gsub(subject, "!?%[([^%]]*)%]%([^%)]*%)", "%1")
	local pieces = string.split(shown, "`")
	for at = 1, #pieces, 2 do
		local words = string.gsub(pieces[at], "%*%*(%S.-)%*%*", "%1")
		words = string.gsub(words, "%*(%S.-)%*", "%1")
		words = string.gsub(words, "%f[%w_]__?(%S.-)__?%f[^%w_]", "%1")
		pieces[at] = words
	end
	return if #pieces % 2 == 1 then table.concat(pieces) else subject
end

local function span(seconds: number): string
	local minutes = math.round(seconds / 60)
	return if minutes < 60 then minutes .. "m" elseif minutes < 1440 then math.round(minutes / 60) .. "h" else math.round(minutes / 1440) .. "d"
end

local function ago(at: string?): string?
	if at == nil or at == "" then
		return nil
	end
	local seconds = from_attn.read.since(at)
	if seconds <= -60 then
		return "in " .. span(-seconds)
	elseif seconds < 60 then
		return "just now"
	elseif seconds < 3600 then
		return math.round(seconds / 60) .. "m ago"
	elseif seconds < 86400 then
		return math.round(seconds / 3600) .. "h ago"
	end
	return math.round(seconds / 86400) .. "d ago"
end

local function dot(ink: string, said: string)
	return ui.box({ w = 6, h = 6, radius = 3, fill = ink, role = "img", label = said })
end

local function keycap(letter: string, ink: string)
	return ui.row({ px = 4, radius = 4, border = "border-subtle" }, { ui.text(letter, { size = 12, mono = true, color = ink, hoverGroupColor = "text-2" }) })
end

local function word_button(key: string, control: Control, lit: boolean, press: () -> ())
	local is = phase[key]
	local ink = if is == "failed" then "error" elseif lit then "text-2" else "text-3"
	local label = if is == "busy" then control.label .. "…" elseif is == "failed" then control.label .. " failed" else control.label
	return ui.row({
		key = key, h = 26, px = 8, gap = 6, align = "center", radius = 6, hover = "hover", disabled = is == "busy", role = "button",
		label = label, help = if is == "failed" then why[key] else control.label .. "  " .. control.letter, onPress = press,
	}, {
		is == "done" and ui.text(CHECK, { size = 12, mono = true, color = "success" }),
		ui.text(label, { size = 12, weight = "semibold", noWrap = true, color = ink, hoverGroupColor = if is == "failed" then "error" else "text-2" }),
		keycap(control.letter, if lit then "text-2" else "text-3"),
	})
end

local function glyph_button(key: string, control: Control, press: () -> ())
	local is = phase[key]
	local face = if is == "busy" then "…" elseif is == "done" then CHECK else control.face
	return ui.row({
		key = key, w = 26, h = 26, center = true, radius = 6, hover = "hover", disabled = is == "busy", role = "button", label = control.label,
		help = (if is == "failed" then why[key] else control.label) .. "  " .. control.letter, onPress = press,
	}, { ui.text(face, { size = 14, mono = true, color = if is == "done" then "success" elseif is == "failed" then "error" else "text-3" }) })
end

local function head(key: string, label: string, count: number, folded: boolean?, lit: boolean?, press: (() -> ())?, aside: any?)
	return ui.row({
		key = key, h = 24, px = 4, gap = 6, align = "center", radius = 4, hover = press and "hover" or nil, fill = if lit then "elevated" else nil,
		role = if press then "button" else "heading", label = label, onPress = press,
	}, {
		folded ~= nil and ui.text(if folded then CARET_RIGHT else CARET_DOWN, { size = 14, w = 14, textAlign = "center", color = "text-3" }),
		ui.text(string.upper(label), { size = 12, weight = "semibold", mono = true, tracking = 1, color = "text-3", truncate = true, shrink = true }),
		ui.text(tostring(count), { key = key .. ".count", size = 12, mono = true, color = "text-3" }),
		aside and ui.box({ grow = 1 }) or nil,
		aside or nil,
	})
end

type Row = { lead: any, title: string, under: string?, aside: string?, role: string?, strong: boolean?, thin: boolean?, open: boolean?, label: string?, tree: any? }

local function row(stop: Stop, shown: Row, lit: boolean)
	local thin = shown.thin == true
	local under = shown.under and string.match(shown.under, "%S") and shown.under or nil
	local line = {
		ui.text(shown.title, { key = stop.key .. ".title", size = if thin then 12 else 13, weight = if under or shown.strong then "semibold" else nil, truncate = true, shrink = true, grow = 1, minW = 46, color = if thin then "text-3" else "text" }),
	}
	if shown.role and shown.role ~= "" then
		table.insert(line, ui.text(shown.role, { key = stop.key .. ".role", size = 12, truncate = true, shrink = true, color = "text-3" }))
	end
	if shown.aside then
		table.insert(line, ui.text(shown.aside, { key = stop.key .. ".aside", size = 12, mono = not thin, noWrap = true, color = if thin then "dimmed" else "text-3" }))
	end
	for _, control in stop.controls do
		local key = control_key(stop.key, control)
		local function press()
			active_key = stop.key
			run(stop.key, control)
		end
		table.insert(line, if control.face then glyph_button(key, control, press) else word_button(key, control, lit, press))
	end
	local band = if thin then 24 elseif under then 18 else 32
	local lead = ui.row({ w = 16, h = band, center = true }, { shown.lead })
	if shown.tree then
		shown.tree.h, shown.tree.thin, shown.tree.from = band, thin, nil
		lead = ui.row({ gap = 0 }, { ui.treeLines(shown.tree), lead })
	end
	return ui.row({
		key = stop.key, w = "full", px = 12, py = if under then 6 else 0, gap = 8, align = "start", radius = 6, hoverGroup = true, hover = "hover",
		fill = if lit then "elevated" else nil, role = if shown.open == nil then "listitem" else "button", label = shown.label or shown.title, expanded = shown.open, level = shown.tree and shown.tree.level,
		onPress = function()
			active_key = stop.key
			stop.open()
		end,
	}, {
		lead,
		ui.col({ grow = 1, minW = 0, gap = 2 }, {
			ui.row({ h = band, gap = 8, align = "center" }, line),
			under and ui.text(under, { key = stop.key .. ".under", size = 12, color = "text-3", truncate = true }),
		}),
	})
end

local function wait_said(id: string, wait): string
	local said = { id .. " " .. wait.title }
	if wait.conditions then
		table.insert(said, "until " .. wait.conditions)
	end
	table.insert(said, if wait.resume_blocked then "resume blocked: " .. wait.resume_blocked
		elseif wait.check == "at_risk" then "wake at risk: " .. (wait.check_reason or "")
		else WAKES[wait.wakes] or "resumes its closed session")
	return table.concat(said, " · ")
end

local function wait_controls(id: string, wait): { Control }
	local cancel: Control = { name = "cancel", label = "Cancel", letter = "C", command = "seed.cancelWait", id = id }
	if wait.resume_blocked then
		return {
			{ name = "resume", label = "Resume here", letter = "U", command = "seed.resumeHere", id = id },
			{ name = "hand-over", label = "Hand over", letter = "H", command = "seed.handOver", id = id },
			cancel,
		}
	end
	return { { name = "wake", label = "Wake now", letter = "W", command = "seed.wakeNow", id = id, settles = true }, cancel }
end

local function opener(command: string, id: string): () -> ()
	return function()
		report(attn.run(command, { id = id }))
	end
end

local function still_running(): string
	local said = {}
	for _, state in bands.STILL_RUNNING do
		local count = agents:count(state)
		if count > 0 then
			table.insert(said, count .. " " .. state)
		end
	end
	return if #said > 0 then table.concat(said, " · ") else "Nothing is running."
end

return {
	render = function()
		local read = from_attn.read
		local stops: { Stop } = {}
		local sections: { { above: number, parts: { any } } } = {}
		local rows: { { stop: Stop, shown: Row, into: { any } } } = {}

		local function section(first: any?, above: number?): { any }
			local parts = { first }
			table.insert(sections, { above = if #sections == 0 then 0 else above or 16, parts = parts })
			return parts
		end
		local function place(into: { any }, stop: Stop, shown: Row)
			table.insert(stops, stop)
			table.insert(rows, { stop = stop, shown = shown, into = into })
		end
		local function said_of(id: string): string
			local said = {}
			for _, words in { read.value("queue_tree", id, "role") or "", if read.value("queue_tree", id, "from") then "from " .. read.value("queue_tree", id, "from") else "" } do
				if words ~= "" then
					table.insert(said, words)
				end
			end
			return table.concat(said, " · ")
		end
		local function place_agent(into: { any }, s, at: string?, unsnoozes: boolean?, queued: { tree: any? }?)
			local controls: { Control } = {}
			if unsnoozes and not rules.offline(s, read) then
				controls = { { name = "unsnooze", label = "Unsnooze", letter = "Z", command = "session.unsnooze", id = s.id, face = UNDO, settles = true } }
			end
			local state = rules.shown_state(s, read)
			place(into, { key = "agent." .. s.id, open = opener("agent.open", s.id), controls = controls }, {
				lead = dot(INK[state] or "unknown", state), title = rules.name_of(s, read),
				under = if unsnoozes or queued then nil else s.activity, aside = ago(at),
				role = queued and said_of(s.id), strong = queued ~= nil, tree = queued and queued.tree,
			})
		end
		local function place_agents(into: { any }, band: string, aside: string?, unsnoozes: boolean?)
			for _, s in agents:items(band) do
				place_agent(into, s, aside and s[aside] or nil, unsnoozes)
			end
		end
		local function place_queue(into: { any })
			local open = trees.open(read)
			for _, id in (if open then branches else queue):keys() do
				local entry = read.value("queue", id)
				local s = entry and entry.session and read.value("sessions", id)
				local tree = if open then trees.stands(id, branches, nil, read) else nil
				if s then
					place_agent(into, s, entry.since, false, { tree = tree })
				elseif entry then
					place(into, { key = "ask." .. id, open = opener("asks.show", id), controls = {} }, {
						lead = ui.text("?", { size = 12, color = "text-3" }), title = entry.title, strong = true, role = entry.subtitle, aside = ago(entry.since),
					})
				else
					local above = read.value("queue_tree", id)
					local function press()
						if above.run then
							active_key = "above." .. above.line
							return opener("queue.run", above.run)()
						end
						opener("agent.open", id)()
					end
					place(into, { key = "above." .. id, open = press, controls = {} }, {
						lead = ui.box({ w = 5, h = 5, radius = 2.5, border = "text-3" }),
						title = above.name, aside = above.said, thin = true, open = above.open, label = trees.said(above), tree = tree,
					})
				end
			end
		end

		local function fold_button(): any
			if not rules.keeps_queue(read) or not trees.grows(branches, read) then
				return nil
			end
			local open = trees.open(read)
			return ui.row({
				key = "turns.fold", h = 24, px = 6, align = "center", radius = 4, hover = "hover", role = "button",
				label = if open then "Show only waiting agents" else "Show waiting agents as a tree",
				onPress = function()
					report(attn.run("queue.fold"))
				end,
			}, { ui.text(if open then "Fold" else "Expand", { size = 12, color = "text-2" }) })
		end

		local following = read.value("window", "following") == true
		local keeps_queue = rules.keeps_queue(read)
		local turns = if keeps_queue then queue:len() else agents:count(bands.TURN)
		local settled = turns == 0 and followable:len() > 0
		local top: { any } = { word_button("new-session", { name = "new", label = "New session", letter = "N", command = "session.new", id = "" }, true, new_session) }
		if settled then
			table.insert(top, ui.switch({ key = "follow", name = "sessions.follow", label = FOLLOW, on = following, onToggle = function(e)
				follow(e.on)
			end }))
		end
		section(ui.row({ key = "controls", gap = 6, justify = "end", align = "center", wrap = true }, top))
		if notice then
			section(ui.text(notice, { key = "notice", size = 12, color = "error", role = "status" }))
		end
		if settled then
			section(ui.text(still_running(), { key = "all-settled", size = 13, color = "text" }))
		end

		local ask_ids = asks:keys()
		if #ask_ids > 0 and not keeps_queue then
			local into = section(head("asks.head", "Asks", #ask_ids))
			for at, ask in asks:items() do
				place(into, { key = "ask." .. ask_ids[at], open = opener("asks.show", ask_ids[at]), controls = {} }, {
					lead = ui.text("?", { size = 12, color = "text-3" }), title = ask.from .. ": " .. plain(ask.subject),
				})
			end
		end
		if turns > 0 then
			local into = section(head("turns.head", "Your turn", turns, nil, nil, nil, fold_button()))
			if keeps_queue then
				place_queue(into)
			else
				place_agents(into, bands.TURN, "turn_opened_at")
			end
		end
		local first_group = true
		for _, group in bands.GROUPS do
			local count = agents:count(group.section)
			if count > 0 then
				place_agents(section(head("group." .. group.section .. ".head", group.label, count), if first_group then nil else 8), group.section)
				first_group = false
			end
		end
		local wait_ids = waits:keys()
		if #wait_ids > 0 then
			local into = section(head("waits.head", "Waiting", #wait_ids))
			for at, wait in waits:items() do
				local id = wait_ids[at]
				local troubled = wait.resume_blocked ~= nil or wait.check == "at_risk"
				place(into, { key = "wait." .. id, open = opener("seed.open", id), controls = wait_controls(id, wait) }, {
					lead = dot(if troubled then "error" else "warning", if troubled then "failure" else "waiting"),
					title = wait.tender .. ": " .. wait.next, under = wait_said(id, wait), aside = ago(wait.deadline),
				})
			end
		end
		local snoozed = agents:count(bands.SNOOZED)
		local function fold(shut: boolean)
			snoozed_folded = shut
			active_key = "snoozed.head"
		end
		local function toggle()
			fold(not snoozed_folded)
		end
		local snoozed_section = if snoozed > 0 then section() else {}
		if snoozed > 0 then
			table.insert(stops, { key = "snoozed.head", open = toggle, controls = {} })
			if not snoozed_folded then
				place_agents(snoozed_section, bands.SNOOZED, "turn_snoozed_until", true)
			end
		end

		local at = 1
		local held = false
		local live: { [string]: boolean } = {}
		for index, stop in stops do
			if stop.key == active_key then
				at, held = index, true
			end
			for _, control in stop.controls do
				live[control_key(stop.key, control)] = true
			end
		end
		if active_key and not held then
			at = math.max(1, math.min(last_at, #stops))
			active_key = if stops[at] then stops[at].key else nil
		end
		last_at = at
		local lit = if stops[at] then stops[at].key else nil
		for key in phase do
			if not live[key] then
				phase[key], why[key] = nil, nil
			end
		end

		if snoozed > 0 then
			table.insert(snoozed_section, head("snoozed.head", "Snoozed", snoozed, snoozed_folded, lit == "snoozed.head", toggle))
		end
		for _, placed in rows do
			table.insert(placed.into, row(placed.stop, placed.shown, placed.stop.key == lit))
		end
		local body = {}
		for index, shown in sections do
			table.insert(body, ui.col({ key = "section." .. index, w = "full", mt = shown.above }, shown.parts))
		end

		local function move(by: number)
			local to = stops[math.max(1, math.min(#stops, at + by))]
			if to then
				active_key = to.key
				attn.scrollIntoView(to.key)
			end
		end

		return ui.keys({
			key = "keys",
			autofocus = true,
			keys = {
				{ "j", "next row" }, { "Down", "next row" }, { "k", "previous row" }, { "Up", "previous row" },
				{ "Enter", "open the row, or fold Snoozed" }, { "Left", "fold Snoozed" }, { "Right", "unfold Snoozed" },
				{ "n", "new session" }, { "o", FOLLOW }, { "w", "wake the waiting seed now" }, { "u", "resume the waiting seed here" },
				{ "h", "hand the waiting seed over" }, { "c", "cancel the wait" }, { "z", "unsnooze the agent" },
			},
			onKey = function(e)
				local stop = stops[at]
				if e.name == "j" or e.name == "Down" then
					move(1)
				elseif e.name == "k" or e.name == "Up" then
					move(-1)
				elseif e.name == "n" then
					new_session()
				elseif e.name == "o" then
					if settled then
						follow(not following)
					end
				elseif stop == nil then
					return
				elseif e.name == "Enter" then
					stop.open()
				elseif e.name == "Left" or e.name == "Right" then
					if stop.key == "snoozed.head" then
						fold(e.name == "Left")
					end
				else
					for _, control in stop.controls do
						if string.lower(control.letter) == e.name then
							run(stop.key, control)
							return
						end
					end
				end
			end,
		}, {
			ui.col({ key = "scroll", grow = 1, w = "full", h = "full", scrollY = true }, { ui.col({ w = "full", pad = 16 }, body) }),
		})
	end,
}
