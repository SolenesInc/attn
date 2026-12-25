--!strict
local ui = require("@rune/ui")
local store = require("@attn/store")
local rules = require("./rules")
local read = store.of("attn").read

type Chips = { at: string, bar: boolean?, slotted: { any }, extras: { any }, crowded: boolean?, waiting: (string) -> number, run: (string, any?) -> () }

local function order(d): { any }?
	if not d.listed then
		return nil
	end
	return if d.slot > 0 then { "slotted", d.slot, d.id } else { "extras", d.order_key, d.id }
end

local function waiting_on(s, now): { any }?
	local here = rules.band(s, now) == "turn" and not rules.offline(s, now) and now.value("placements", s.id)
	return if here then { here.desktop } else nil
end

local function drop_on(desktop: string): string?
	local from, to = read.value("drag", "from"), read.value("drag", "to")
	if not from then
		return nil
	end
	return if desktop == from then "source" elseif desktop == to then "target" else "accepts"
end

local function chips(of: Chips): { any }
	local home = read.value("app", "home_open") == true
	local asks: { [string]: number } = {}
	for id in read.value("open_asks") or {} do
		local here = read.value("placements", id)
		if here then
			asks[here.desktop] = (asks[here.desktop] or 0) + 1
		end
	end
	local drawn = {}
	local extras = if of.crowded then table.clone(of.extras) else of.extras
	for _, d in of.slotted do
		if of.crowded and not d.current then
			table.insert(extras, d)
			continue
		end
		table.insert(drawn, ui.desktopChip({
			key = of.at .. "." .. d.slot, id = d.id, name = d.name, slot = d.slot, keys = read.value("keys", "desktop.select" .. d.slot), bar = of.bar,
			current = d.current, home = home, empty = d.empty, waiting = of.waiting(d.id), asks = asks[d.id], drop = drop_on(d.id),
			onPress = function()
				of.run("desktop.goTo", { id = d.id })
			end,
		}))
	end
	local current, waiting = false, 0
	for _, d in extras do
		current, waiting = current or d.current, waiting + of.waiting(d.id)
	end
	if #extras > 0 then
		table.insert(drawn, ui.desktopChip({
			key = of.at .. "-extras", more = #extras, current = current, waiting = waiting, crowded = of.crowded, bar = of.bar,
			onPress = function()
				of.run("desktop.overview")
			end,
		}))
	end
	return drawn
end

return { order = order, waiting_on = waiting_on, chips = chips }
