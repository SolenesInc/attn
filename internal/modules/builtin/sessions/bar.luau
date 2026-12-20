--!strict
local ui = require("@rune/ui")
local kept = require("@attn/kept")
local attn = require("@attn/attn")

local agents = require("./agents")

local said: string? = nil
local over_pill = false
local over_peek = false

local function open(id: string)
	local result = attn.run("agent.open", { id = id })
	said = if result.outcome == "ok" then nil else result.reason
	over_pill, over_peek = false, false
end

local function row(s, read, at)
	local here = read.item("attn.placements", s.id)
	local desktop = here and read.item("attn.desktops", here.desktop)
	local name = agents.name_of(s)
	local parts = {
		ui.box({ w = 8, h = 8, radius = 4, fill = agents.DOT[s.state] or "text-3" }),
		ui.text(name, { size = 13, color = "text", grow = 1, shrink = true, truncate = true }),
	}
	if desktop and desktop.name then
		table.insert(parts, ui.text(desktop.name, { size = 11, color = "text-3", shrink = true, truncate = true }))
	end
	if s.turn_opened_at then
		table.insert(parts, ui.text(agents.age(read.since(s.turn_opened_at)), { size = 11, mono = true, color = "text-3" }))
	end
	return ui.row({
		key = s.id,
		h = 28,
		px = 10,
		gap = 8,
		align = "center",
		radius = 6,
		hover = "hover",
		fill = if at.selected then "selected" else nil,
		opacity = if agents.offline(s, read) then 0.5 else 1,
		role = "listitem",
		label = "Open " .. name,
		onPress = function()
			open(s.id)
		end,
	}, parts)
end

local turns = kept.list("attn.sessions", { order = agents.order, row = row })

local desktops = kept.list("attn.desktops", {
	order = function(d, read)
		if d.home or not d.slot or d.slot <= 0 then
			return nil
		end
		return { "slotted", d.slot, d.id }
	end,
	row = function()
		return ui.box({})
	end,
})

local function chip(d, waiting: number)
	local said_waiting = if waiting == 1 then ", 1 turn waiting" elseif waiting > 1 then ", " .. waiting .. " turns waiting" else ""
	local face = {
		ui.text(tostring(d.slot), { size = 11, tabular = true, weight = "semibold", color = if d.current then "text" else "text-3" }),
	}
	if waiting > 0 then
		table.insert(face, ui.text(tostring(waiting), { size = 10, tabular = true, weight = "bold", color = "warning" }))
	end
	return ui.row({
		key = "sessions-bar.desktop." .. d.slot,
		h = 22,
		minW = 22,
		px = 6,
		gap = 3,
		align = "center",
		justify = "center",
		radius = 5,
		fill = if d.current then "selected" else nil,
		border = "border-subtle",
		hover = "hover",
		role = "button",
		label = d.name .. said_waiting,
		help = d.name,
		onPress = function()
			local result = attn.run("desktop.goTo", { id = d.id })
			said = if result.outcome == "ok" then nil else result.reason
		end,
	}, face)
end

return {
	render = function()
		local owed = turns:items("owed")
		local waiting, unreachable = 0, 0
		local on: { [string]: number } = {}
		for _, s in owed do
			if agents.offline(s, kept.read) then
				unreachable += 1
			else
				waiting += 1
			end
			local here = kept.read.item("attn.placements", s.id)
			if here then
				on[here.desktop] = (on[here.desktop] or 0) + 1
			end
		end
		local counts = {}
		if waiting > 0 then
			table.insert(counts, waiting .. " waiting")
		end
		if unreachable > 0 then
			table.insert(counts, unreachable .. " unreachable")
		end
		local count = if #counts > 0 then table.concat(counts, " · ") else "Nothing owed"
		local crumbs = {}
		for i = 1, math.min(3, #owed) do
			table.insert(crumbs, agents.name_of(owed[i]))
		end
		local trail = if #crumbs > 0 then "· " .. table.concat(crumbs, " › ") else ""
		if #owed > 3 then
			trail ..= " +" .. (#owed - 3)
		end
		local face = {
			ui.box({ w = 8, h = 8, radius = 4, fill = if waiting > 0 then "waiting" else "text-3" }),
			ui.text(count, { size = 12, weight = "semibold", color = "text" }),
		}
		if trail ~= "" then
			table.insert(face, ui.text(trail, { size = 12, color = "text-2", shrink = true, truncate = true }))
		end
		table.insert(face, ui.icon("chevron-down", { size = "small", color = "muted" }))
		local pill = ui.row({
			key = "sessions-bar.pill",
			h = 24,
			px = 8,
			gap = 6,
			align = "center",
			radius = 6,
			border = "border-subtle",
			hover = "hover",
			shrink = true,
			maxW = 640,
			role = "button",
			label = if trail ~= "" then count .. " " .. trail else count,
			onHover = function(event)
				over_pill = event.entered
			end,
			onPress = function()
				if owed[1] then
					open(owed[1].id)
				end
			end,
		}, face)
		local chips = {}
		for _, d in desktops:items("slotted") do
			table.insert(chips, chip(d, on[d.id] or 0))
		end
		local children = {
			pill,
			ui.popover({
				key = "sessions-bar.peek",
				anchor = "sessions-bar.pill",
				open = (over_pill or over_peek) and #owed > 0,
				gap = 6,
				label = "Agents",
				onHover = function(event)
					over_peek = event.entered
				end,
			}, {
				ui.col({ w = 600, h = math.min(#owed, 12) * 28 + 12, py = 6 }, {
					ui.list({
						key = "sessions-bar.agents",
						from = turns,
						sections = { "owed" },
						onOpen = function(event)
							open(event.key)
						end,
					}),
				}),
			}),
		}
		if said then
			table.insert(children, ui.text(said, { key = "sessions-bar.said", size = 12, color = "text-2", shrink = true, truncate = true }))
		end
		table.insert(children, ui.row({ key = "sessions-bar.desktops", gap = 4, align = "center", role = "group", label = "Desktops" }, chips))
		return ui.row({ key = "sessions-bar", h = 28, gap = 8, align = "center", shrink = true }, children)
	end,
}
