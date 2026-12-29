--!strict
local ui = require("@rune/ui")
local store = require("@attn/store")
local from_attn = store.of("attn")
local attn = require("@attn/attn")
local diff = require("./diff")

local subject = attn.subject() or {}
local DONE = { made = "Made", changed = "Changed", removed = "Removed", restored = "Restored" }

type ChangedText = { path: string?, before: string?, after: string? }

type Change = {
	title: string,
	saved_at: string,
	state: string,
	texts: { ChangedText },
	revert: { command: string, args: { [string]: any } }?,
	open: { label: string, tab: string }?,
}

local SIGN = { added = "+ ", removed = "− ", kept = "  ", skipped = "" }
local INK = { added = "success", removed = "error", kept = "text-2", skipped = "text-3" }

local unfolded = false
local reverting = false
local refused: string? = nil
local drawn_lines: any = nil

local function text_change(): Change?
	local kept: { [number]: any } = {}
	for _, version in subject.bot and from_attn.read.value("bots", subject.bot, "versions") or {} do
		if version.what == subject.what then
			kept[version.version] = version
		end
	end
	local change, newer = kept[subject.version], kept[subject.version + 1]
	local before = if subject.version == 1 then { text = "" } else kept[subject.version - 1]
	if not change or not before then
		return nil
	end
	local state = if not newer then "applied" elseif newer.restored_from then "reverted" else "changed since"
	local instructions = subject.what == "instructions"
	return {
		title = change.title,
		saved_at = change.saved_at,
		state = state,
		texts = { { before = before.text, after = change.text } },
		revert = if state == "applied"
			then {
				command = "bot.revert",
				args = { bot = subject.bot, what = subject.what, version = subject.version },
			}
			else nil,
		open = if state ~= "reverted"
			then {
				label = if instructions then "Open instructions" else "Open profile",
				tab = if instructions then "instructions" else "profile",
			}
			else nil,
	}
end

local function routine_text(version: any): string
	return if version.removed then "" else version.name .. " · " .. version.when .. "\n" .. version.prompt
end

local function routine_change(): Change?
	local routine = from_attn.read.value("automations", tostring(subject.routine))
	local versions = routine and routine.versions or {}
	local at: number? = nil
	for i, version in versions do
		if version.revision == subject.version then
			at = i
		end
	end
	local before = at and versions[at + 1]
	if not at or not (before or subject.change == "made") then
		return nil
	end
	local newer = versions[at - 1]
	local undone = newer and before and routine_text(newer) == routine_text(before)
	return {
		title = DONE[subject.change] .. " the routine " .. subject.name,
		saved_at = versions[at].saved_at,
		state = if not newer then "applied" elseif undone then "reverted" else "changed since",
		texts = { { before = if before then routine_text(before) else "", after = routine_text(versions[at]) } },
		revert = if subject.version == routine.revision
			then { command = "routine.revert", args = { routine = subject.routine, revision = subject.version } }
			else nil,
		open = if not routine.removed and subject.change ~= "removed"
			then { label = "Open routine", tab = "routines/" .. subject.routine }
			else nil,
	}
end

local function skill_change(): Change?
	local changes = subject.bot and from_attn.read.value("bots", subject.bot, "skill_changes") or {}
	local change = changes[subject.skill .. "/" .. subject.version]
	if not change then
		return nil
	end
	local texts: { ChangedText } = {}
	for _, file in change.files do
		local only_steps = #change.files == 1 and file.path == "SKILL.md"
		table.insert(texts, { path = if only_steps then nil else file.path, before = file.before, after = file.after })
	end
	return {
		title = DONE[subject.change] .. " the skill " .. subject.name,
		saved_at = change.saved_at,
		state = if change.newest then "applied" elseif change.reverted then "reverted" else "changed since",
		texts = texts,
		revert = if change.newest
			then {
				command = "skill.revert",
				args = { bot = subject.bot, skill = subject.skill, version = subject.version },
			}
			else nil,
		open = if not change.removed and subject.change ~= "removed"
			then { label = "Open skill", tab = "skills/" .. subject.skill }
			else nil,
	}
end

local MEMORY = {
	made = "Remembered",
	changed = "Changed in memory",
	doubted = "Not sure",
	settled = "Still right",
	removed = "Removed from memory",
	restored = "Restored in memory",
}

local function fact_text(version: any): string
	if version.removed then
		return ""
	end
	local lines = { version.text }
	if version.quote then
		table.insert(lines, "“" .. version.quote.words .. "”")
	end
	if version.doubt then
		table.insert(lines, "Not sure: later you said “" .. version.doubt.words .. "”")
	end
	return table.concat(lines, "\n")
end

local function memory_change(): Change?
	local versions: { any } = {}
	for _, fact in subject.bot and from_attn.read.value("bots", subject.bot, "memory") or {} do
		if fact.fact == subject.fact then
			versions = fact.versions
		end
	end
	local at = #versions - subject.version + 1
	local change, before, newer = versions[at], versions[at + 1], versions[at - 1]
	if not change then
		return nil
	end
	return {
		title = MEMORY[subject.change],
		saved_at = change.saved_at,
		state = if not newer then "applied" elseif newer.restored_from then "reverted" else "changed since",
		texts = { { before = if before then fact_text(before) else "", after = fact_text(change) } },
		revert = if not newer
			then {
				command = "memory.revert",
				args = { bot = subject.bot, fact = subject.fact, version = subject.version },
			}
			else nil,
		open = if versions[1].removed
			then nil
			else { label = "Open memory", tab = "memory/" .. subject.fact },
	}
end

local function run_of_lines(key: string, run: any)
	local tint = INK[run.sign]
	local said: { any } = {}
	for n, line in run.lines do
		table.insert(said, (if n > 1 then "\n" else "") .. SIGN[run.sign])
		table.insert(said, { text = line, strike = run.sign == "removed" })
	end
	return ui.col({ key = "change.run." .. key }, {
		if run.sign == "added" or run.sign == "removed"
			then ui.box({ fill = tint, opacity = 0.11, pin = { left = 0, right = 0, top = 0, bottom = 0 } })
			else nil,
		ui.rich(said, { key = "change.words." .. key, size = 12, mono = true, color = tint, px = 10, wrap = true }),
	})
end

local function changed_lines(texts: { ChangedText }): any?
	drawn_lines = drawn_lines or {}
	local runs: { any } = {}
	for i, text in texts do
		if text.path then
			table.insert(runs, ui.text(text.path, {
				key = "change.path." .. i,
				size = 12,
				weight = "medium",
				color = "text-2",
				px = 10,
				pt = if i > 1 then 8 else 0,
				pb = 2,
				truncate = true,
			}))
		end
		if text.before ~= text.after then
			drawn_lines[i] = drawn_lines[i] or diff.changed(text.before or "", text.after or "")
			for n, run in drawn_lines[i] do
				table.insert(runs, run_of_lines(i .. "." .. n, run))
			end
		end
	end
	if #runs == 0 then
		return nil
	end
	return ui.col({
		key = "change.lines",
		maxH = 320,
		scrollY = true,
		py = 6,
		radius = 7,
		fill = "tile",
		border = "border-subtle",
	}, runs)
end

local function mark(state: string)
	if state == "applied" then
		return ui.box({ key = "change.state", role = "img", label = "Applied", help = "Applied" }, {
			ui.icon("check", { size = "small", color = "success" }),
		})
	elseif state == "reverted" then
		return ui.box({ key = "change.state", role = "img", label = "Reverted", help = "Reverted" }, {
			ui.text("↺", { size = 13, color = "text-3" }),
		})
	end
	return nil
end

local function revert(how: { command: string, args: { [string]: any } })
	reverting, refused = true, nil
	local answer = attn.run(how.command, how.args)
	reverting = false
	if answer.outcome ~= "ok" then
		refused = answer.reason or "attn could not revert this change."
	end
end

local function open_page(tab: string)
	local answer = attn.run("bot.page", { bot = subject.bot, tab = tab })
	refused = if answer.outcome == "ok" then nil else answer.reason
end

return {
	render = function()
		local change = if subject.what == "routine"
			then routine_change()
			elseif subject.what == "skill" then skill_change()
			elseif subject.what == "memory" then memory_change()
			else text_change()
		if subject.what == "memory" and not (unfolded and change) then
			local title = MEMORY[subject.change]
			return ui.row({
				key = "change.fold",
				role = "button",
				label = title .. ": " .. subject.name,
				expanded = false,
				focusable = true,
				gap = 8,
				align = "center",
				onPress = function()
					unfolded = true
				end,
			}, {
				ui.text("±", { size = 13, color = "text-3" }),
				ui.rich(
					{ { text = title, bold = true, color = "text" }, " · " .. subject.name },
					{ key = "change.line", size = 13, color = "text-2", shrink = true, minW = 0, wrap = true }
				),
				ui.spacer(),
				ui.icon("chevron-down", { size = "small", color = "muted", rotate = -90 }),
			})
		end
		if not change then
			return nil
		end

		local parts: { any } = {
			ui.row({ key = "change.head", gap = 8, align = "center" }, {
				ui.text("±", { size = 13, color = "text-3" }),
				ui.text(change.title, { key = "change.title", size = 13, weight = "semibold", truncate = true }),
				ui.text(from_attn.read.timeLabel(change.saved_at), { key = "change.time", size = 12, color = "text-3" }),
				ui.spacer(),
				mark(change.state),
			}),
			changed_lines(change.texts),
		}
		local how, open = change.revert, change.open
		if how or open then
			table.insert(parts, ui.row({ key = "change.actions", gap = 8, align = "center" }, {
				if how
					then ui.button({
						key = "change.revert",
						label = "Revert",
						disabled = reverting,
						onPress = function()
							revert(how)
						end,
					})
					else nil,
				if open
					then ui.button({
						key = "change.open",
						label = open.label,
						onPress = function()
							open_page(open.tab)
						end,
					})
					else nil,
			}))
		end
		if refused then
			table.insert(parts, ui.text(refused, { key = "change.refused", size = 12, color = "error" }))
		end
		return ui.col({
			key = "change",
			px = 12,
			py = 10,
			gap = 8,
			radius = 10,
			fill = "elevated",
			border = "border-subtle",
		}, parts)
	end,
}
