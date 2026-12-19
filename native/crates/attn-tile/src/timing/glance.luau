--!strict
-- Glance's inbox as module code: chats with their messages inside, newest chat first, and the
-- open chat's messages newest first, as a list anchored at its bottom edge shows them.
local ui = require("@rune/ui")
local kept = require("@attn/kept")

local function latest(c)
	local at, last = "", nil
	for _, m in c.messages do
		if m.at > at then
			at, last = m.at, m
		end
	end
	return at, last
end

local function newest_first(at: string): number
	return -(tonumber((string.gsub(at, "%D", ""))) or 0)
end

local function unread(c): number
	local n = 0
	for _, m in c.messages do
		if not m.read then
			n += 1
		end
	end
	return n
end

local chats = {
	order = function(c, read)
		local at = latest(c)
		return { if c.muted then "muted" else "chats", newest_first(at), c.id }
	end,
	row = function(c, read)
		local at, last = latest(c)
		local n = unread(c)
		local parts = {
			ui.col({ grow = 1, gap = 2 }, {
				ui.text(c.title, { size = 13, weight = if n > 0 then "semibold" else nil, truncate = true }),
				ui.text(if last then last.from .. ": " .. last.text else "", { size = 12, color = "text-2", truncate = true }),
			}),
			ui.text(string.sub(at, 12, 16), { size = 11, tabular = true, color = "text-3" }),
		}
		if n > 0 then
			table.insert(parts, ui.text(tostring(n), { size = 11, tabular = true, color = "accent" }))
		end
		return ui.row({ key = c.id, h = 48, px = 8, gap = 8, align = "center" }, parts)
	end,
}

local messages = {
	order = function(m, read)
		return { "messages", newest_first(m.at), m.id }
	end,
	row = function(m, read)
		return ui.col({ key = m.id, px = 8, py = 4, gap = 2 }, {
			ui.row({ gap = 6 }, {
				ui.text(m.from, { size = 12, weight = "semibold" }),
				ui.text(string.sub(m.at, 12, 16), { size = 11, color = "text-3", tabular = true }),
			}),
			ui.text(m.text, { size = 13, wrap = true }),
		})
	end,
}

local chat_list = kept.list("glance.chats", chats)
local open_chat = kept.list("glance.chats.chat-0000.messages", messages)

return {
	render = function()
		return ui.row({ grow = 1 }, {
			ui.list({ key = "chats", from = chat_list }),
			ui.list({ key = "messages", from = open_chat }),
		})
	end,
}
