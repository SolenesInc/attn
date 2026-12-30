--!strict
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local store = require("@attn/store")

-- Every 2 s, with both example tiles in view, a check that finds nothing new costs the app 9 ms a second on its
-- main thread, the daemon 2 ms and the program 0.2 ms. A tile out of view checks nothing.
local CHECK_S = 2

type Located = { attn: string, path: string, machine: string }
type Selection = { file: Located?, folder: Located? }
type Entry = { name: string, file: Located?, folder: Located?, size: number? }

local folder: Located? = nil
local parent: Located? = nil
local entries: { Entry } = {}
local cursor: string? = nil
local folder_version: string? = nil
local version = 0
local program: string? = nil
local problem: string? = nil
local notice: string? = nil
local telling: Entry? = nil

local function located_of(entry: Entry): Located?
	return entry.file or entry.folder
end

local function same_located(a: Located?, b: Located?): boolean
	return a ~= nil and b ~= nil and a.path == b.path and a.machine == b.machine
end

local function at_cursor(): number?
	for i, entry in entries do
		if entry.name == cursor then
			return i
		end
	end
	return nil
end

local function follow_selection(chosen: Selection?)
	local target = if chosen then (chosen.file or chosen.folder) else nil
	local at = at_cursor()
	local current = if at then located_of(entries[at]) else nil
	if (current == nil and target == nil) or same_located(current, target) then
		return
	end
	cursor = nil
	for _, entry in entries do
		if same_located(located_of(entry), target) then
			cursor = entry.name
			attn.scrollIntoView(entry.name)
			break
		end
	end
	version += 1
end

local function look(to: Located?): string?
	local got = attn.run("look", { folder = to, version = folder_version })
	if got.outcome ~= "ok" then
		return got.reason or "The program did not answer."
	end
	local shown = got.result
	if shown.version ~= folder_version then
		folder_version, folder, parent, entries = shown.version, shown.folder, shown.parent, shown.entries
		version += 1
	end
	if telling == nil then
		follow_selection(shown.selected)
	end
	return nil
end

-- A held arrow key picks rows faster than the program answers, so only the last pick follows the one on its way.
local function pick(entry: Entry)
	cursor, notice = entry.name, nil
	version += 1
	attn.scrollIntoView(entry.name)
	local on_its_way = telling ~= nil
	telling = entry
	while not on_its_way and telling do
		local chosen = telling
		local args = if chosen.folder then { folder = chosen.folder } else { file = chosen.file }
		attn.run("select", args)
		if telling == chosen then
			telling = nil
		end
	end
end

local function open(entry: Entry)
	if entry.folder then
		notice = look(entry.folder)
		return
	end
	local got = attn.run("file.open", { file = entry.file })
	notice = if got.outcome == "ok" then nil else got.reason
end

local function size_of(bytes: number): string
	for _, unit in { "B", "KB", "MB" } do
		if bytes < 1000 then
			return if unit == "B" then `{bytes} B` else string.format("%.1f %s", bytes, unit)
		end
		bytes /= 1000
	end
	return string.format("%.1f GB", bytes)
end

local function row(i: number)
	local entry = entries[i]
	local here = entry.name == cursor
	return ui.row({ h = 26, px = 12, gap = 8, align = "center", role = "listitem", label = entry.name, selected = here,
		fill = if here then "selected" else nil,
		onPress = function()
			if entry.name == cursor then open(entry) else pick(entry) end
		end }, {
		ui.icon(if entry.folder then "folder" else "file", { size = 14, color = "muted" }),
		ui.text(entry.name, { size = 13, grow = 1, truncate = true }),
		ui.text(if entry.size then size_of(entry.size) else "", { size = 12, color = "muted", tabular = true }),
	})
end

local function on_key(e: any)
	local at = at_cursor()
	local next = if e.name == "Down" then entries[(at or 0) + 1] elseif e.name == "Up" then entries[(at or 2) - 1] else nil
	if next then
		pick(next)
	elseif e.name == "Enter" and at then
		open(entries[at])
	elseif e.name == "Left" and parent then
		notice = look(parent)
	end
end

local function said(text: string)
	return ui.col({ pad = 12 }, { ui.text(text, { size = 13, color = "text-2" }) })
end

task.spawn(function()
	while true do
		task.wait(CHECK_S)
		if program == "started" then
			problem = look(folder)
		end
	end
end)

local function follow_program()
	local state = store.of("attn").read.value("programs", "files/files", "state")
	if state ~= program then
		program = state
		if state == "started" then
			task.defer(function() problem = look(folder) end)
		end
	end
end

return {
	render = function()
		follow_program()
		local key = if folder then `{folder.machine}:{folder.path}` else ""
		return ui.keys({ key = "keys", autofocus = true, onKey = on_key,
			keys = { { "Down", "next" }, { "Up", "previous" }, { "Enter", "open" }, { "Left", "to the folder above" } } }, {
			ui.col({ grow = 1, minH = 0, w = "full" }, {
				ui.row({ h = 32, px = 12, align = "center" }, { ui.text(if folder then folder.path else "", { size = 13, weight = "semibold", truncate = true }) }),
				if problem then said(problem)
					elseif folder and #entries == 0 then said("Nothing to show here.")
					else ui.virtualList({ key = key, count = #entries, estimatedRowHeight = 26, grow = 1, minH = 0,
						version = version, rowKey = function(i) return entries[i].name end, renderRow = row }),
				if notice then said(notice) else nil,
			}),
		})
	end,
}
