--!strict
local ui = require("@rune/ui")
local store = require("@attn/store")
local from_attn = store.of("attn")
local attn = require("@attn/attn")

local selected = false

local function open_settings()
	attn.run("ui.openSettings")
end

local function open_whats_new()
	attn.run("whatsNew.open")
end

local function dismiss_whats_new()
	selected = false
	attn.run("whatsNew.dismiss")
end

local function whats_new_shown(): boolean
	return from_attn.read.value("app", "whats_new_dismissed") ~= true
end

return {
	render = function()
		local name = from_attn.read.value("app", "name") or "attn"
		local tagline = from_attn.read.value("app", "tagline") or "attention hub"
		local banner = from_attn.read.value("app", "whats_new_banner") or ""
		local show_banner = whats_new_shown() and banner ~= ""

		local children = {
			ui.row({ key = "about.head", w = "full", align = "start", gap = 14 }, {
				ui.row({ key = "about.mark", grow = 1, minW = 0, align = "center", gap = 14 }, {
					ui.image({ key = "logo", src = "logo.png", w = 64, h = 64, alt = name }),
					ui.col({ key = "about.words", grow = 1, minW = 0, gap = 2 }, {
						ui.text(name, { key = "about.name", size = 20, weight = "bold", color = "text" }),
						ui.text(tagline, { key = "about.tagline", size = 13, color = "text-2" }),
					}),
				}),
				ui.button({
					icon = "settings",
					key = "settings",
					label = "Settings",
					onPress = open_settings,
				}),
			}),
		}

		if show_banner then
			table.insert(children, ui.row({
				key = "whats-new.row",
				w = "full",
				h = 32,
				px = 8,
				gap = 8,
				align = "center",
				radius = 6,
				hover = "hover",
				fill = if selected then "selected" else nil,
				role = "listitem",
				label = banner,
				onPress = open_whats_new,
			}, {
				ui.text(banner, {
					key = "whats-new.line",
					size = 13,
					color = "text",
					grow = 1,
					shrink = true,
					truncate = true,
				}),
				ui.button({
					key = "whats-new.open",
					label = "What's new",
					look = "quiet",
					onPress = open_whats_new,
				}),
				ui.row({
					key = "whats-new.dismiss",
					w = 24,
					h = 24,
					center = true,
					radius = 4,
					hover = "hover",
					role = "button",
					label = "Dismiss what's new",
					help = "Dismiss what's new  D",
					onPress = dismiss_whats_new,
				}, {
					ui.text("×", { size = 14, color = "text-2" }),
				}),
			}))
		end

		return ui.keys({
			key = "about.keys",
			autofocus = true,
			keys = {
				{ "j", "next row" },
				{ "k", "previous row" },
				{ "Down", "next row" },
				{ "Up", "previous row" },
				{ "Enter", "open What's new" },
				{ "t", "open Settings" },
				{ "w", "open What's new" },
				{ "d", "dismiss What's new" },
			},
			onKey = function(e)
				if e.name == "t" then
					open_settings()
				elseif e.name == "j" or e.name == "Down" or e.name == "k" or e.name == "Up" then
					if whats_new_shown() then
						selected = true
					end
				elseif e.name == "Enter" then
					if whats_new_shown() then
						open_whats_new()
					end
				elseif e.name == "w" then
					if whats_new_shown() then
						open_whats_new()
					end
				elseif e.name == "d" then
					if whats_new_shown() then
						dismiss_whats_new()
					end
				end
			end,
		}, {
			ui.col({ key = "about", grow = 1, w = "full", h = "full", pad = 16, gap = 12 }, children),
		})
	end,
}
