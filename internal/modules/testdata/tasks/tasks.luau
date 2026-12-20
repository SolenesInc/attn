--!strict
local ui = require("@rune/ui")
local kept = require("@attn/kept")
local attn = require("@attn/attn")

local said: string? = nil

local function told(result, failed: string)
	said = if result.outcome == "ok" then nil else failed .. ": " .. (result.reason or "attn did not hear back")
end

local function complete(key: string, title: string)
	told(attn.run("data.put", { path = "done/" .. key, value = { at = attn.now() } }), "Could not complete " .. title)
end

local function add(text: string)
	local title = string.match(text, "^%s*(.-)%s*$") or ""
	if title == "" then
		return
	end
	local added = attn.now()
	local key, n = added, 1
	while kept.read.item("tasks.todo", key) ~= nil do
		n += 1
		key = added .. "-" .. n
	end
	told(attn.run("data.put", { path = "todo/" .. key, value = { title = title, added = added } }), "Could not add " .. title)
end

local todo = kept.list("tasks.todo", {
	order = function(task, read, key)
		if read.item("tasks.done", key) ~= nil then
			return nil
		end
		return { "open", task.added or "", key }
	end,
	row = function(task, read, at)
		local title = if type(task.title) == "string" then task.title else at.key
		return ui.row({
			key = at.key,
			h = 32,
			px = 8,
			gap = 8,
			align = "center",
			radius = 6,
			hover = "hover",
			fill = if at.selected then "selected" else nil,
			role = "listitem",
			label = title,
		}, {
			ui.button({ key = "complete." .. at.key, icon = "check", label = "Complete " .. title, look = "quiet", onPress = function()
				complete(at.key, title)
			end }),
			ui.text(title, { size = 13, color = "text", grow = 1, shrink = true, truncate = true }),
		})
	end,
})

return {
	render = function()
		local open = todo:len()
		local children = {
			ui.field({ key = "new-task", label = "New task", placeholder = "Add a task and press Return", clears = true, onSubmit = function(event)
				add(event.text)
			end }),
			ui.text(if open == 0 then "Nothing to do" else open .. " open", { key = "open-count", size = 12, color = "text-3", px = 8 }),
		}
		if said then
			table.insert(children, ui.text(said, { key = "said", size = 12, color = "error", px = 8 }))
		end
		table.insert(children, ui.list({ key = "todo", from = todo }))
		return ui.col({ key = "tasks", grow = 1, minH = 0, gap = 8, px = 12, py = 12 }, children)
	end,
}
