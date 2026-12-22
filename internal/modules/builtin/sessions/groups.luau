--!strict
local ui = require("@rune/ui")
local rules = require("./rules")

local TURN = "0 turn"
local RUNS = "8 runs"
local FINISHED = "9 finished"

local SECTION: { [string]: string } = {}
local ROLE: { [string]: { key: string, label: string } } = {}
for at, role in rules.ROLES do
	local section = at .. " " .. role.key
	SECTION[role.key] = section
	ROLE[section] = role
end

local function of(s, read, band: string?): string?
	if band == nil then
		return nil
	end
	if band == "turn" then
		return TURN
	end
	if band == "run" then
		return if rules.finished(s, read) then FINISHED else RUNS
	end
	return SECTION[rules.role(s)]
end

local function holds_agents(section: string): boolean
	return ROLE[section] ~= nil
end

local function key(section: string): string
	local role = ROLE[section]
	return if role then role.key else section
end

local function of_agents(sections: { string }): { string }
	local held = {}
	for _, section in sections do
		if holds_agents(section) then
			table.insert(held, section)
		end
	end
	return held
end

local function folded(sections: { string }, stored: { [string]: any }?): { string }
	local shut = {}
	for _, section in sections do
		if stored and stored[key(section)] then
			table.insert(shut, section)
		end
	end
	return shut
end

local function head(section: string, count: number, open: boolean, toggle: () -> ())
	local role = ROLE[section]
	return ui.head({ key = "queue.role." .. role.key, name = role.label .. " " .. count, section = true, open = open, onPress = toggle })
end

return {
	TURN = TURN, RUNS = RUNS, FINISHED = FINISHED, of = of, holds_agents = holds_agents, key = key,
	of_agents = of_agents, folded = folded, head = head,
}
