--!strict
local ui = require("@rune/ui")
local store = require("@attn/store")
local from_attn = store.of("attn")
local attn = require("@attn/attn")
local diff = require("./diff")

local subject = attn.subject() or {}
local PAGE_TAB = if subject.what == "instructions" then "instructions" else "profile"
local OPEN = if subject.what == "instructions" then "Open instructions" else "Open profile"

local SIGN = { added = "+ ", removed = "− ", kept = "  ", skipped = "" }
local INK = { added = "success", removed = "error", kept = "text-2", skipped = "text-3" }

local reverting = false
local refused: string? = nil
local drawn_lines: any = nil

local function kept_texts(): { [number]: any }
	local kept = {}
	for _, version in subject.bot and from_attn.read.value("bots", subject.bot, "versions") or {} do
		if version.what == subject.what then
			kept[version.version] = version
		end
	end
	return kept
end

local function run_of_lines(i: number, run: any)
	local tint = INK[run.sign]
	local said: { any } = {}
	for n, line in run.lines do
		table.insert(said, (if n > 1 then "\n" else "") .. SIGN[run.sign])
		table.insert(said, { text = line, strike = run.sign == "removed" })
	end
	return ui.col({ key = "change.run." .. i }, {
		if run.sign == "added" or run.sign == "removed"
			then ui.box({ fill = tint, opacity = 0.11, pin = { left = 0, right = 0, top = 0, bottom = 0 } })
			else nil,
		ui.rich(said, { size = 12, mono = true, color = tint, px = 10 }),
	})
end

local function changed_lines(before: string, after: string)
	drawn_lines = drawn_lines or diff.changed(before, after)
	local runs: { any } = {}
	for i, run in drawn_lines do
		table.insert(runs, run_of_lines(i, run))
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

local function revert()
	reverting, refused = true, nil
	local answer = attn.run("bot.revert", { bot = subject.bot, what = subject.what, version = subject.version })
	reverting = false
	if answer.outcome ~= "ok" then
		refused = answer.reason or "attn could not revert this change."
	end
end

local function open_page()
	store.put("open-tab", subject.bot, PAGE_TAB)
	attn.run("bot.page", { bot = subject.bot })
end

return {
	render = function()
		local kept = kept_texts()
		local change = kept[subject.version]
		if not change then
			return nil
		end
		local before = if subject.version == 1 then { text = "" } else kept[subject.version - 1]
		if not before then
			return nil
		end
		local newer = kept[subject.version + 1]
		local state = if not newer then "applied" elseif newer.restored_from then "reverted" else "changed since"

		local parts: { any } = {
			ui.row({ key = "change.head", gap = 8, align = "center" }, {
				ui.text("±", { size = 13, color = "text-3" }),
				ui.text(change.title, { key = "change.title", size = 13, weight = "semibold", truncate = true }),
				ui.text(from_attn.read.timeLabel(change.saved_at), { key = "change.time", size = 12, color = "text-3" }),
				ui.spacer(),
				mark(state),
			}),
			changed_lines(before.text, change.text),
		}
		if state ~= "reverted" then
			table.insert(parts, ui.row({ key = "change.actions", gap = 8, align = "center" }, {
				if state == "applied"
					then ui.button({ key = "change.revert", label = "Revert", disabled = reverting, onPress = revert })
					else nil,
				ui.button({ key = "change.open", label = OPEN, onPress = open_page }),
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
