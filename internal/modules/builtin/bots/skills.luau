--!strict
local ui = require("@rune/ui")
local attn = require("@attn/attn")

type Form = {
	skill: string?,
	version: number?,
	file: string?,
	saving: boolean,
	refused: string?,
}

local view_only = attn.viewOnly()
local shown: string? = nil
local shown_file: string? = nil
local form: Form? = nil
local busy = false
local refused: string? = nil

local function skill_with(bot: any, name: string?): any
	for _, skill in bot.skills or {} do
		if skill.skill == name then
			return skill
		end
	end
	return nil
end

local function file_with(skill: any, path: string?): any
	for _, file in skill.files do
		if file.path == path and file.text then
			return file
		end
	end
	return nil
end

local function open(skill: string?, file: string?)
	shown, shown_file, form, refused = skill, file, nil, nil
end

local function show(skill: string?, file: string?)
	open(skill, file)
	attn.focus("skills.keys")
end

local function close_form()
	form = nil
	attn.focus("skills.keys")
end

local function open_form(skill: any?)
	form = {
		skill = skill and skill.skill,
		version = skill and skill.version,
		file = nil,
		saving = false,
		refused = nil,
	}
	attn.setText("skill.name", if skill then skill.title else "")
	attn.setText("skill.when", if skill then skill.description else "")
	attn.setText("skill.steps", if skill then skill.steps else "")
	attn.focus("skill.name")
end

local function open_file_form(skill: any, file: any)
	form = { skill = skill.skill, version = skill.version, file = file.path, saving = false, refused = nil }
	attn.setText("skill.file", file.text)
	attn.focus("skill.file")
end

local function save(bot: any)
	local open = form
	if not open or open.saving then
		return
	end
	local args: { [string]: any } = { bot = bot.id, skill = open.skill, version = open.version }
	if open.file then
		args.file, args.text = open.file, attn.text("skill.file")
	else
		args.title = attn.text("skill.name")
		args.description = attn.text("skill.when")
		args.steps = attn.text("skill.steps")
	end
	open.saving, open.refused = true, nil
	local answer = attn.run(if open.skill then "skill.set" else "skill.new", args)
	open.saving = false
	if answer.outcome ~= "ok" then
		open.refused = answer.reason or "attn could not save this skill."
	elseif form == open then
		close_form()
	end
end

local function remove(bot: any, skill: any, file: any?)
	if busy then
		return
	end
	busy, refused = true, nil
	local answer = attn.run("skill.remove", {
		bot = bot.id,
		skill = skill.skill,
		version = skill.version,
		file = file and file.path,
	})
	busy = false
	if answer.outcome ~= "ok" then
		refused = answer.reason or "attn could not remove it."
	else
		show(if file then skill.skill else nil, nil)
	end
end

local function open_outside(file: any)
	refused = nil
	local answer = attn.run("file.open", { file = file.full_path })
	if answer.outcome ~= "ok" then
		refused = answer.reason or "attn could not open this file."
	end
end

local function label(text: string)
	return ui.text(text, { size = 12, color = "text-2" })
end

local function boxed(shown: any)
	return ui.col({ px = 10, py = 8, radius = 6, fill = "input", border = "border" }, { shown })
end

local function rule(key: string)
	return ui.box({ key = key, h = 1, fill = "border-subtle" })
end

local function refusal(key: string, text: string?)
	return if text then ui.text(text, { key = key, size = 12, color = "error", role = "status", wrap = true }) else nil
end

local function back(key: string, to: string, go: () -> ())
	return ui.row({}, {
		ui.row({ key = key, role = "button", label = to, py = 2, onPress = go }, {
			ui.text("‹ " .. to, { size = 12, color = "text-2" }),
		}),
	})
end

local function language_of(path: string): string?
	local extension = string.lower(string.match(path, "%.([^./]+)$") or "text")
	return if extension == "md" or extension == "markdown" then nil else extension
end

local function size_words(size: number): string
	local digits = string.reverse(tostring(size))
	local grouped = string.reverse((string.gsub(digits, "(%d%d%d)", "%1,")))
	return string.gsub(grouped, "^,", "") .. " bytes"
end

local function actions(bot: any, open: Form)
	return ui.row({ gap = 8, align = "center" }, {
		ui.button({
			key = "skill.save",
			label = "Save",
			look = "primary",
			disabled = open.saving,
			onPress = function()
				save(bot)
			end,
		}),
		ui.button({
			key = "skill.cancel",
			label = "Cancel",
			onPress = close_form,
		}),
	})
end

local function draw_form(bot: any, open: Form)
	return ui.col({
		key = "skill.form",
		px = 12,
		py = 12,
		gap = 14,
		radius = 10,
		fill = "elevated",
		border = "border",
	}, {
		ui.col({ gap = 6 }, { label("Name"), ui.field({ key = "skill.name", label = "Name" }) }),
		ui.col({ gap = 6 }, { label("When to use it"), ui.field({ key = "skill.when", label = "When to use it" }) }),
		ui.col({ gap = 6 }, {
			label("Steps"),
			ui.editor({
				key = "skill.steps",
				label = "Steps",
				onSubmit = function()
					save(bot)
				end,
			}),
		}),
		refusal("skill.form.refused", open.refused),
		actions(bot, open),
	})
end

local function skill_row(skill: any)
	local key = "skill." .. skill.skill
	return ui.col({ key = key }, {
		ui.row({
			key = key .. ".open",
			role = "button",
			label = skill.title,
			gap = 10,
			align = "center",
			px = 6,
			py = 8,
			onPress = function()
				show(skill.skill, nil)
			end,
		}, {
			ui.col({ grow = 1, shrink = true, minW = 0, gap = 2 }, {
				ui.text(skill.title, { key = key .. ".name", size = 14, weight = "medium", truncate = true }),
				ui.text(skill.description, { key = key .. ".when", size = 12, color = "text-2", truncate = true }),
			}),
			ui.text("›", { size = 16, color = "text-2" }),
		}),
		rule(key .. ".rule"),
	})
end

local function draw_list(bot: any): { any }
	if form then
		return { back("skills.back", "Skills", function()
			show(nil, nil)
		end), draw_form(bot, form) }
	end
	local parts: { any } = {}
	if bot.skills and #bot.skills == 0 then
		table.insert(parts, ui.text("No skills yet.", { key = "skills.none", size = 13, color = "text-2" }))
	elseif bot.skills then
		local rows: { any } = {}
		for _, skill in bot.skills do
			table.insert(rows, skill_row(skill))
		end
		table.insert(parts, ui.col({ key = "skills.list", role = "list", label = "Skills" }, rows))
	end
	if not view_only then
		table.insert(
			parts,
			ui.row({}, {
				ui.button({
					key = "skill.new",
					label = "+ New skill",
					onPress = function()
						open_form(nil)
					end,
				}),
			})
		)
	end
	return parts
end

local function file_row(skill: any, file: any)
	local key = "file." .. file.path
	local opens = file.text or not view_only
	return ui.col({ key = key }, {
		ui.row({
			key = key .. ".open",
			role = if opens then "button" else nil,
			label = file.path,
			gap = 10,
			align = "center",
			px = 6,
			py = 8,
			onPress = if opens
				then function()
					if file.text then
						show(skill.skill, file.path)
					else
						open_outside(file)
					end
				end
				else nil,
		}, {
			ui.icon("file", { size = "small", color = "text-2" }),
			ui.text(file.path, { key = key .. ".path", size = 14, grow = 1, shrink = true, truncate = true }),
			ui.text(size_words(file.size), { key = key .. ".size", size = 12, color = "text-2" }),
			if opens then ui.text("›", { size = 16, color = "text-2" }) else nil,
		}),
		rule(key .. ".rule"),
	})
end

local function change_buttons(bot: any, skill: any, file: any?)
	if view_only then
		return nil
	end
	return ui.row({ gap = 8, align = "center" }, {
		ui.button({
			key = "skill.edit",
			label = "Edit",
			onPress = function()
				if file then
					open_file_form(skill, file)
				else
					open_form(skill)
				end
			end,
		}),
		ui.spacer(),
		ui.button({
			key = "skill.remove",
			label = "Remove",
			look = "danger",
			disabled = busy,
			onPress = function()
				remove(bot, skill, file)
			end,
		}),
	})
end

local function read_only(key: string, title: string, text: string, language: string?)
	if ui.editor then
		local drawn = ui.editor({ key = key, label = title, language = language, readOnly = true, text = text })
		return if language then drawn else boxed(drawn)
	end
	if language then
		return boxed(ui.text(text, { key = key, size = 13, mono = true, wrap = true }))
	end
	return boxed(ui.md({ key = key, text = text }))
end

local function draw_file(bot: any, skill: any, file: any): { any }
	local parts: { any } = {
		back("file.back", skill.title, function()
			show(skill.skill, nil)
		end),
		ui.text(file.path, { key = "file.shown.path", size = 14, weight = "semibold", truncate = true }),
	}
	local language = language_of(file.path)
	if form then
		table.insert(
			parts,
			ui.editor({
				key = "skill.file",
				label = file.path,
				language = language,
				onSubmit = function()
					save(bot)
				end,
			})
		)
		table.insert(parts, refusal("skill.form.refused", form.refused))
		table.insert(parts, actions(bot, form))
		return parts
	end
	table.insert(parts, read_only("file.shown.text", file.path, file.text, language))
	table.insert(parts, change_buttons(bot, skill, file))
	table.insert(parts, refusal("skill.refused", refused))
	return parts
end

local function draw_skill(bot: any, skill: any): { any }
	local to_list = back("skills.back", "Skills", function()
		show(nil, nil)
	end)
	if form then
		return { to_list, draw_form(bot, form) }
	end
	local parts: { any } = {
		to_list,
		ui.text(skill.title, { key = "skill.shown.name", size = 14, weight = "semibold", truncate = true }),
		ui.col({ gap = 6 }, {
			label("When to use it"),
			boxed(ui.text(skill.description, { key = "skill.shown.when", size = 14, wrap = true })),
		}),
		ui.col({ gap = 6 }, {
			label("Steps"),
			read_only("skill.shown.steps", "Steps", skill.steps, nil),
		}),
	}
	if #skill.files > 0 then
		local rows: { any } = {}
		for _, file in skill.files do
			table.insert(rows, file_row(skill, file))
		end
		table.insert(
			parts,
			ui.col({ gap = 2 }, {
				label("Files"),
				ui.col({ key = "skill.files", role = "list", label = "Files" }, rows),
			})
		)
	end
	table.insert(parts, change_buttons(bot, skill, nil))
	table.insert(parts, refusal("skill.refused", refused))
	return parts
end

local function step_back(skill: any?, file: any?)
	if form then
		close_form()
	elseif skill and file then
		show(skill.skill, nil)
	else
		show(nil, nil)
	end
end

return {
	show = function(skill: string?)
		open(skill, nil)
	end,
	render = function(bot: any)
		local skill = skill_with(bot, shown)
		local file = skill and file_with(skill, shown_file)
		local parts = if file
			then draw_file(bot, skill, file)
			elseif skill then draw_skill(bot, skill)
			else draw_list(bot)
		local body = ui.col({
			key = "skills.body",
			px = 14,
			py = 16,
			gap = 12,
			scrollY = true,
			grow = 1,
			minH = 0,
		}, parts)
		if not skill and not form then
			return body
		end
		return ui.keys({
			key = "skills.keys",
			grow = 1,
			minH = 0,
			keys = { { "Escape", "Back" } },
			onKey = function()
				step_back(skill, file)
			end,
		}, { body })
	end,
}
