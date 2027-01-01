--!strict
local ui = require("@rune/ui")
local store = require("@attn/store")
local from_attn = store.of("attn")
local attn = require("@attn/attn")
local memory = require("./memory")
local routines = require("./routines")
local skills = require("./skills")
local worker_list = require("./worker_list")

local TABS = {
	{ id = "profile", label = "Profile" },
	{ id = "instructions", label = "Instructions" },
	{ id = "memory", label = "Memory" },
	{ id = "skills", label = "Skills" },
	{ id = "routines", label = "Routines" },
	{ id = "workers", label = "Workers" },
}

local function trim(s: string): string
	return (string.gsub(s, "^%s*(.-)%s*$", "%1"))
end

local function subject_bot_id(): string?
	local subject = attn.subject()
	if type(subject) == "table" and type(subject.bot) == "string" and #subject.bot > 0 then
		return subject.bot
	end
	return nil
end

local bot_id: string? = subject_bot_id()
local view_only = attn.viewOnly()
local tab: string = "profile"
local asked_for_tab = false
local initialized = false
local sync_pending = false
local synced_name = ""
local synced_desc = ""
local synced_instr = ""

local saving_profile = false
local profile_saved = false
local profile_error: string? = nil

local saving_instr = false
local instr_saved = false
local instr_error: string? = nil

local function sync_from_bot(bot: any, initial: boolean)
	local b_name = bot.name or ""
	local b_desc = bot.description or ""
	local b_instr = bot.instructions or ""
	if initial then
		synced_name = b_name
		synced_desc = b_desc
		synced_instr = b_instr
		if attn.text("name") == "" and b_name ~= "" then
			attn.setText("name", b_name)
		end
		if attn.text("description") == "" and b_desc ~= "" then
			attn.setText("description", b_desc)
		end
		if attn.text("instructions") == "" and b_instr ~= "" then
			attn.setText("instructions", b_instr)
		end
		local cur_instr = attn.text("instructions")
		if asked_for_tab then
			initialized = true
			return
		end
		if trim(b_instr) == "" or (cur_instr ~= "" and cur_instr ~= b_instr) then
			tab = "instructions"
			if not view_only then
				attn.focus("instructions")
			end
		else
			tab = "profile"
		end
		initialized = true
		return
	end
	if b_name ~= synced_name then
		if attn.text("name") == synced_name then
			attn.setText("name", b_name)
		end
		synced_name = b_name
	end
	if b_desc ~= synced_desc then
		if attn.text("description") == synced_desc then
			attn.setText("description", b_desc)
		end
		synced_desc = b_desc
	end
	if b_instr ~= synced_instr then
		if attn.text("instructions") == synced_instr then
			attn.setText("instructions", b_instr)
		end
		synced_instr = b_instr
	end
end

if bot_id then
	local initial_bot = from_attn.read.value("bots", bot_id)
	if initial_bot then
		sync_from_bot(initial_bot, true)
	end
end

local function schedule_sync(id: string)
	if sync_pending then
		return
	end
	sync_pending = true
	task.defer(function()
		sync_pending = false
		local current = from_attn.read.value("bots", id)
		if current then
			sync_from_bot(current, not initialized)
		end
	end)
end

local function save_profile()
	if not bot_id or saving_profile then
		return
	end
	local current = from_attn.read.value("bots", bot_id)
	if not current then
		return
	end
	local next_name = trim(attn.text("name"))
	local next_desc = trim(attn.text("description"))
	local args: { [string]: any } = { bot = bot_id }
	local changed = false
	if next_name ~= (current.name or "") then
		args.name = next_name
		changed = true
	end
	if next_desc ~= (current.description or "") then
		args.description = next_desc
		changed = true
	end
	if not changed then
		profile_error = nil
		profile_saved = true
		return
	end
	saving_profile = true
	profile_error = nil
	profile_saved = false
	local result = attn.run("bot.set", args)
	saving_profile = false
	if result.outcome == "ok" then
		synced_name = next_name
		synced_desc = next_desc
		profile_saved = true
		profile_error = nil
	else
		profile_saved = false
		profile_error = result.reason or "Could not save changes."
	end
end

local function save_instructions(submitted_text: string?)
	if not bot_id or saving_instr then
		return
	end
	local text = if submitted_text ~= nil then submitted_text else attn.text("instructions")
	saving_instr = true
	instr_error = nil
	instr_saved = false
	local result = attn.run("bot.set", {
		bot = bot_id,
		instructions = text,
	})
	saving_instr = false
	if result.outcome == "ok" then
		synced_instr = text
		instr_saved = true
		instr_error = nil
	else
		instr_saved = false
		instr_error = result.reason or "Could not save instructions."
	end
end

local function switch_tab(next_tab: string)
	if tab == "workers" and next_tab ~= tab then
		worker_list.closed()
	end
	tab = next_tab
	if next_tab == "instructions" and not view_only then
		attn.focus("instructions")
	end
end

local function step_tab(by: number)
	for i, each in TABS do
		if each.id == tab then
			switch_tab(TABS[math.clamp(i + by, 1, #TABS)].id)
			return
		end
	end
end

local function go_to(asked: string)
	local name, item = string.match(asked, "^(%a+)/?([%w-]*)$")
	for _, each in TABS do
		if each.id == name then
			asked_for_tab = true
			switch_tab(name)
			if name == "routines" and item ~= "" then
				routines.show(tonumber(item))
			elseif name == "memory" and item ~= "" then
				memory.show(tonumber(item))
			elseif name == "skills" and item ~= "" then
				skills.show(item)
			end
		end
	end
end

do
	local subject = attn.subject()
	if type(subject) == "table" and type(subject.tab) == "string" then
		go_to(subject.tab)
	end
end

local function tab_button(id: string, label: string, active: boolean)
	return ui.col({
		key = "tab." .. id,
		role = "tab",
		label = label,
		px = 4,
		pt = 10,
		gap = 8,
		onPress = function()
			switch_tab(id)
		end,
	}, {
		ui.text(label, {
			size = 13,
			weight = if active then "semibold" else nil,
			color = if active then "text" else "text-2",
		}),
		ui.box({
			h = 2,
			fill = if active then "accent" else nil,
			radius = 1,
		}),
	})
end

local function field_label(text: string)
	return ui.text(text, { size = 12, color = "text-2" })
end

local function harness_name(id: string): string
	local harness = from_attn.read.value("harnesses", id)
	if harness and type(harness.name) == "string" and #harness.name > 0 then
		return harness.name
	end
	return id
end

local function chat_model_label(session_id: string): string
	local chat = from_attn.read.value("chats", session_id)
	local session = from_attn.read.value("sessions", session_id)
	local harness = (chat and chat.harness) or (session and session.agent) or ""
	local model = (chat and (chat.label or chat.model)) or ""
	if harness == "" then
		return if model ~= "" then model else "Default"
	end
	if model == "" or model == harness then
		return harness_name(harness)
	end
	return harness_name(harness) .. " · " .. model
end

local function shown_text(key: string, name: string, text: string)
	return ui.col({ key = key, gap = 4 }, {
		field_label(name),
		ui.text(text, { key = key .. ".text", size = 14, color = "text", wrap = true }),
	})
end

local function show_profile(bot: any)
	local desc = bot.description or ""
	return ui.col({ key = "profile.body", px = 16, py = 16, gap = 16, scrollY = true, grow = 1, minH = 0 }, {
		if #desc > 0 then shown_text("profile.description", "Description", desc) else nil,
		shown_text("profile.model", "Chat model", chat_model_label(bot.session_id)),
		shown_text("profile.folder", "Folder", bot.folder or ""),
	})
end

local function show_instructions(bot: any)
	local text = trim(bot.instructions or "")
	return ui.col({ key = "instructions.body", px = 16, py = 16, scrollY = true, grow = 1, minH = 0 }, {
		if #text > 0
			then ui.text(text, { key = "instructions.text", size = 14, color = "text", wrap = true })
			else ui.text("No instructions yet.", { key = "instructions.none", size = 13, color = "text-2" }),
	})
end

local function picker(key: string, name: string, value: string, open: (() -> ())?)
	return ui.row({
		key = key,
		role = if open then "button" else "group",
		label = name .. ": " .. value,
		px = 10,
		py = 7,
		radius = 6,
		fill = "input",
		border = "border",
		hover = if open then "elevated" else nil,
		align = "center",
		onPress = open,
	}, {
		ui.text(value, {
			key = key .. ".value",
			size = 13,
			color = "text",
			grow = 1,
			truncate = true,
		}),
		if open then ui.text("▾", { size = 12, color = "text-3" }) else nil,
	})
end

local function render_profile(bot: any)
	local desc = bot.description or ""
	local dirty = trim(attn.text("name")) ~= (bot.name or "") or trim(attn.text("description")) ~= desc
	local model_text = chat_model_label(bot.session_id)
	local children: { any } = {
		ui.row({ key = "profile.head", gap = 12, align = "center" }, {
			ui.monogram({ key = "profile.mark", name = bot.name or "", size = "large" }),
			ui.col({ grow = 1, minW = 0, gap = 2 }, {
				ui.text(bot.name or "", {
					key = "profile.head.name",
					size = 16,
					weight = "semibold",
					color = "text",
					truncate = true,
				}),
				if #desc > 0
					then ui.text(desc, {
						key = "profile.head.description",
						size = 12,
						color = "text-2",
						truncate = true,
					})
					else nil,
			}),
		}),
		ui.col({ key = "profile.name", gap = 6 }, {
			field_label("Name"),
			ui.field({
				key = "name",
				label = "Name",
				placeholder = "Bot name",
				onChange = function()
					profile_saved = false
					profile_error = nil
				end,
				onSubmit = function()
					save_profile()
				end,
			}),
		}),
		ui.col({ key = "profile.description", gap = 6 }, {
			field_label("Description"),
			ui.field({
				key = "description",
				label = "Description",
				placeholder = "What this bot is for",
				onChange = function()
					profile_saved = false
					profile_error = nil
				end,
				onSubmit = function()
					save_profile()
				end,
			}),
		}),
	}

	if dirty or profile_saved or profile_error then
		local actions: { any } = {}
		if dirty or saving_profile then
			table.insert(actions, ui.button({
				key = "save-profile",
				label = "Save",
				look = "primary",
				disabled = saving_profile,
				onPress = save_profile,
			}))
		end
		if profile_saved then
			table.insert(actions, ui.text("✓ Saved", {
				key = "profile.saved",
				size = 12,
				color = "success",
			}))
		end
		if profile_error then
			table.insert(actions, ui.text(profile_error, {
				key = "profile.error",
				size = 12,
				color = "error",
			}))
		end
		table.insert(children, ui.row({ key = "profile.actions", gap = 10, align = "center" }, actions))
	end

	table.insert(children, ui.box({ key = "profile.divider.1", h = 1, fill = "border-subtle" }))
	table.insert(children, ui.col({ key = "profile.model", gap = 6 }, {
		field_label("Chat model"),
		picker("chat-model", "Chat model", model_text, function()
			local result = attn.run("chat.model", { id = bot.session_id, anchor = "chat-model" })
			if result.outcome ~= "ok" then
				profile_error = result.reason or "Could not open the model picker."
			else
				profile_error = nil
			end
		end),
	}))
	local chat = from_attn.read.value("chats", bot.session_id)
	if chat and chat.permission then
		table.insert(children, ui.col({ key = "profile.permission", gap = 6 }, {
			field_label("Permission mode"),
			picker("permission-mode", "Permission mode", chat.permission.name, if chat.permission.can_change
				then function()
					local result = attn.run("chat.permission", { id = bot.session_id, anchor = "permission-mode" })
					profile_error = if result.outcome ~= "ok" then result.reason else nil
				end
				else nil),
		}))
	end
	table.insert(children, ui.col({ key = "profile.folder", gap = 6 }, {
		field_label("Folder"),
		ui.row({
			key = "folder.box",
			px = 10,
			py = 7,
			radius = 6,
			fill = "input",
			border = "border-subtle",
			align = "center",
		}, {
			ui.text(bot.folder or "", {
				key = "folder.value",
				size = 12,
				mono = true,
				color = "text-2",
				grow = 1,
				truncate = true,
			}),
		}),
	}))
	table.insert(children, ui.box({ key = "profile.divider.2", h = 1, fill = "border-subtle" }))
	table.insert(children, ui.row({ key = "profile.remove", align = "center" }, {
		ui.button({
			key = "remove-bot",
			label = "Remove bot",
			look = "danger",
			onPress = function()
				attn.run("bot.remove", { bot = bot.id })
			end,
		}),
	}))

	return ui.col({ key = "profile.body", px = 16, py = 16, gap = 14, scrollY = true, grow = 1, minH = 0 }, children)
end

local function render_instructions(bot: any)
	local row_items: { any } = {
		ui.button({
			key = "save-instructions",
			label = "Save",
			look = "primary",
			disabled = saving_instr,
			onPress = function()
				save_instructions(nil)
			end,
		}),
	}
	if instr_saved then
		table.insert(row_items, ui.text("✓ Saved", {
			key = "instructions.saved",
			size = 12,
			color = "success",
		}))
	end
	local children: { any } = {
		ui.editor({
			key = "instructions",
			label = "Instructions",
			placeholder = "Write what " .. (bot.name or "this bot") .. " should do and avoid.",
			onChange = function()
				instr_saved = false
				instr_error = nil
			end,
			onSubmit = function(e)
				save_instructions(e.text)
			end,
		}),
		ui.row({ key = "instructions.actions", gap = 10, align = "center" }, row_items),
	}
	if instr_error then
		table.insert(children, ui.text(instr_error, {
			key = "instructions.error",
			size = 12,
			color = "error",
		}))
	end
	return ui.col({ key = "instructions.body", px = 16, py = 16, gap = 12, scrollY = true, grow = 1, minH = 0 }, children)
end

return {
	action = go_to,
	render = function()
		if not bot_id then
			return ui.col({ key = "page.empty", px = 16, py = 16, grow = 1, minH = 0, center = true }, {
				ui.text("Open a bot's page from its chat.", { size = 13, color = "text-2" }),
			})
		end
		local bot = from_attn.read.value("bots", bot_id)
		if not bot then
			return ui.col({ key = "page.missing", px = 16, py = 16, grow = 1, minH = 0, center = true }, {
				ui.text("This bot is no longer in this profile.", { size = 13, color = "text-2" }),
			})
		end
		if
			not initialized
			or (bot.name or "") ~= synced_name
			or (bot.description or "") ~= synced_desc
			or (bot.instructions or "") ~= synced_instr
		then
			schedule_sync(bot_id)
		end

		local width = attn.size().w
		local narrow = width > 0 and width < 460
		local tabs: { any } = {}
		for _, each in TABS do
			table.insert(tabs, tab_button(each.id, each.label, tab == each.id))
		end

		local tab_bar = ui.keys({
			key = "page.tabs.keys",
			keys = {
				{ "Left", "Previous tab" },
				{ "Right", "Next tab" },
			},
			onKey = function(e)
				step_tab(if e.name == "Left" then -1 else 1)
			end,
		}, {
			ui.row({
				key = "page.tabs",
				role = "tablist",
				px = if narrow then 10 else 16,
				gap = if narrow then 4 else 14,
				scrollX = true,
			}, tabs),
		})

		local body = if tab == "instructions"
			then if view_only then show_instructions(bot) else render_instructions(bot)
			elseif tab == "memory" then memory.render(bot)
			elseif tab == "skills" then skills.render(bot)
			elseif tab == "routines" then routines.render(bot)
			elseif tab == "workers" then worker_list.render(bot)
			elseif view_only then show_profile(bot)
			else render_profile(bot)

		return ui.col({ key = "page", grow = 1, minH = 0, fill = if view_only then nil else "tile" }, {
			tab_bar,
			ui.box({ key = "page.tabs.rule", h = 1, fill = "border-subtle" }),
			body,
		})
	end,
}
