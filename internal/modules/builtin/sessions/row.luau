--!strict
local ui = require("@rune/ui")
local rules = require("./rules")

local PREFIX = { turn = "queue-turn", working = "queue-settled", snoozed = "queue-snoozed", run = "queue-run" }
local INK = { working = "working", waiting_input = "waiting", pending_approval = "approval", idle = "idle", recoverable = "idle", launching = "text-3" }
local SPOKEN = { waiting_input = "waiting input", pending_approval = "pending approval" }
local EMOJIS = string.split("🛠️ 🚀 🧪 🔭 🧠 🛰️ 🧩 🧵 🔧 🗺️ 📡 🧭 ⚙️ 📦 🧬 🪄 🦾 🧱 🧯 🪛 🪜 🪐 🌈 🔥 🌊 🌪️ ☄️ 🌟 🍀 🌻 🦊 🦉 🦄 🐙 🐝 🦖 🐢 🦜 🦩 🐬 🎯 🎲 🎨 🎸 🎹 🎮 🎬 📚 📝 🗞️ 🧶 🪡 🪢 💡 🔮 🧿 🗿 🪁 🏁 📍 🕹️ ⌛ ⏱️ 🌋 🗻 🏝️ 🏔️ 🛶 🚲 🛼", " ")
local SLOT_OVERHANG = 4
local MARKS = { search = true, diamond = true, code = true, arrow = true, list = true, bug = true, spark = true, circle = true, layers = true }
local BUILTIN_MARK = { pathfinder = "search", builder = "code", reviewer = "list", orchestrator = "spark", prototyper = "layers" }

local CLEAR = "#00000000"

local function add(list: { any }, item: any)
	if item then
		table.insert(list, item)
	end
end

local function wash(ink: string, amount: number, radius: number)
	return ui.box({ fill = ink, opacity = amount, radius = radius, pin = { left = 0, right = 0, top = 0, bottom = 0 } })
end

local function emoji(id: string): string
	local hash = 0x811c9dc5
	for at = 1, #id do
		local mixed = bit32.bxor(hash, string.byte(id, at))
		hash = (mixed * 0x193 + bit32.lshift(mixed, 24)) % 0x100000000
	end
	return EMOJIS[hash % #EMOJIS + 1]
end

local function dot(s, read)
	local ink = INK[s.state] or "text-3"
	local struck = read and rules.offline(s, read) and { ui.box({ w = 11, h = 1.5, fill = "text-2", rotate = -45, pin = { left = -1.5, top = 3.25 } }) }
	return ui.box({ w = 8, h = 8, radius = 4, fill = ink }, struck or nil)
end

local function lead(s, read, key: string)
	local away = rules.offline(s, read)
	local said = if away then "offline" else rules.harness(s, read) .. " · " .. (SPOKEN[s.state] or s.state)
	if not rules.setting(read, "sidebar_harness_logos_enabled") then
		return ui.row({ key = key .. ".lead", w = 16, h = 16, center = true }, {
			ui.row({ key = key .. ".state", role = "img", label = said, center = true }, { dot(s, read) }),
		})
	elseif s.state == "launching" and not away then
		return ui.row({ key = key .. ".state", w = 16, h = 16, center = true, role = "img", label = said }, { ui.text(emoji(s.id), { key = key .. ".emoji", size = 14 }) })
	end
	return ui.row({ key = key .. ".state", w = 16, h = 16, center = true }, { ui.logo({ harness = s.agent, state = s.state, label = said }) })
end

local function asks(s, read, key: string)
	local open = rules.asks(s, read)
	return open > 0 and ui.text(tostring(open), { key = key .. ".ask", role = "img", label = open .. " open " .. (if open == 1 then "ask" else "asks"), size = 11, tabular = true, weight = "semibold", color = "waiting", hoverGroupColor = CLEAR })
end

local function badged(s, read, key: string, band: string?, ground: string)
	local parts = { lead(s, read, key) }
	local here = band ~= "run" and read.value("placements", s.id)
	if here then
		local desktop = read.value("desktops", here.desktop)
		local at = if desktop and desktop.slot > 0 then tostring(desktop.slot) else "·"
		table.insert(parts, ui.row({ px = 2, radius = 3, fill = ground, pin = { right = -SLOT_OVERHANG, bottom = -SLOT_OVERHANG } }, {
			ui.text(at, { key = key .. ".slot", size = 12, weight = "semibold", mono = true, tracking = 0.8, color = "muted" }),
		}))
	end
	return ui.row({ center = true }, parts)
end

local function run_badge(s, key: string)
	local automation = s.automation
	if automation == nil then
		return nil
	end
	local pr = automation.pull_request
	local said = { "Automation: " .. automation.definition_name }
	add(said, automation.superseded and "Superseded session")
	add(said, pr and pr.repository .. "#" .. pr.number)
	add(said, pr and pr.title ~= "" and pr.title)
	local face = { ui.text("\u{f0e7}", { size = 12, mono = true, color = "text-3" }) }
	add(face, pr and ui.text("#" .. pr.number, { key = key .. ".run.number", size = 12, mono = true, color = "text-3", noWrap = true }))
	return ui.row({ key = key .. ".run", role = "img", label = table.concat(said, " · "), gap = 2, align = "center" }, face)
end

local function role_mark(role, color: string)
	if role == nil then
		return ui.icon("role-chain", { size = "small", color = color })
	end
	local named = (role.icon or "") ~= "" and role.icon or BUILTIN_MARK[role.builtin or ""]
	return if named and MARKS[named] then ui.icon("role-" .. named, { size = "small", color = color })
		else ui.text(string.upper(string.sub(role.name, 1, 1)), { size = 11, weight = "semibold", color = color })
end

local function chain(s, name: string, key: string, does)
	local role = s.delegation_role
	if role == nil and s.dispatcher_session_id == nil and not rules.party_dispatched(s) then
		return nil
	end
	local label = (if role then role.name .. " · " else "") .. "Show delegation chain for " .. name
	return ui.row({
		key = key .. ".chain", role = "button", label = label, w = 20, h = 20, center = true, radius = 4, hover = "hover",
		onPress = function()
			does.chain(s, key)
		end,
	}, { role_mark(role, "text-3") })
end

local function controls(s, read, band: string?, name: string, key: string, does, right: number)
	local can = rules.controls(s, read, band)
	local shown = {}
	local function control(what: string, label: string, face, press)
		local said = label .. " " .. name
		table.insert(shown, ui.row({ key = key .. "." .. what, w = 24, h = 20, center = true, radius = 4, hover = "hover", role = "button", label = said, help = said, onPress = press }, { face }))
	end
	if can.unsnooze then
		control("unsnooze", "Unsnooze", ui.text("↩", { size = 12, color = "text-2" }), function()
			does.unsnooze(s)
		end)
	end
	if can.snooze then
		control("snooze", "Snooze", ui.icon("moon", { size = "small", color = "text-2" }), function()
			does.snooze(s, key .. ".snooze")
		end)
	end
	control("actions", "Actions for", ui.text("•••", { size = 14, color = "text-2" }), function()
		does.actions(s, key .. ".actions")
	end)
	if can.settle then
		control("settle", "Settle", ui.text("✓", { size = 12, color = "text-2" }), function()
			does.settle(s)
		end)
	end
	return ui.row({ key = key .. ".controls", gap = 2, revealOnHover = true, pin = { right = right, top = 6 } }, shown)
end

local function agent(s, read, at, does)
	local band = rules.band(s, read)
	local key = (PREFIX[band or "working"] or "queue-settled") .. "." .. s.id
	local name = rules.name_of(s, read)
	local here = rules.active(s, read)
	local strong = here or rules.needs_you(s, read)
	local identity = {}
	add(identity, s.priority and ui.row({ key = key .. ".priority", role = "img", label = "Priority" }, { ui.icon("flag", { color = "brand" }) }))
	table.insert(identity, ui.text(name, {
		size = 13, weight = if strong then "semibold" else nil, truncate = true, shrink = true,
		color = if strong or band == "turn" or s.state == "working" then "text" else "text-3",
	}))
	local parts = {}
	local peeked = does.peeked(s.id)
	local tint = if peeked and peeked.picked then "accent" elseif rules.offline(s, read) then "error" else nil
	local ground = if here and not tint then (if band == "turn" then "selected" else "elevated") else nil
	add(parts, tint and wash(tint, if here then 0.12 else 0.07, 6))
	table.insert(parts, badged(s, read, key, band, ground or (if band == "turn" then "elevated" else "panel")))
	table.insert(parts, ui.row({ key = key .. ".identity", gap = 4, align = "center", grow = 1, shrink = true, minW = 0 }, identity))
	add(parts, asks(s, read, key))
	local time = if band == "turn" then s.turn_opened_at and rules.age(read.since(s.turn_opened_at))
		elseif band == "snoozed" then s.turn_snoozed_until and read.timeLabel(s.turn_snoozed_until)
		else nil
	add(parts, time and ui.text(time, { key = key .. ".age", size = 12, mono = true, color = "muted", hoverGroupColor = CLEAR }))
	add(parts, band == "run" and run_badge(s, key))
	local chained = chain(s, name, key, does)
	table.insert(parts, controls(s, read, band, name, key, does, if chained then 30 else 6))
	add(parts, chained)
	add(parts, peeked and peeked.opened and ui.box({ key = key .. ".ring", radius = 6, border = "accent", pin = { left = 0, right = 0, top = 0, bottom = 0 } }))
	local settling = rules.settling(s, read)
	add(parts, settling and ui.box({
		key = key .. ".settling", role = "img", label = if settling == "counting" then "Settling" else "Settling paused",
		h = 2, fill = if settling == "counting" then "accent" else "muted", pin = { left = 0, right = 0, bottom = 0 },
	}))
	return ui.row({
		key = key, h = 32, grow = 1, px = 8, gap = 8, align = "center", radius = 6, hoverGroup = true, hover = "hover", fill = ground,
		outline = if at.selected then "focus" else nil, role = "listitem", label = "Open " .. name, help = rules.harness(s, read),
		onPress = function()
			does.open(s)
		end,
		onHover = chained and function(event)
			does.peek(s, key, event.entered)
		end,
	}, parts)
end

return { INK = INK, SPOKEN = SPOKEN, dot = dot, lead = lead, asks = asks, agent = agent, wash = wash, role_mark = role_mark }
