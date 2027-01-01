--!strict
-- The queue as a tree: what waits under the agents that started it.
local rules = require("./rules")

local function open(read): boolean
	return rules.keeps_queue(read) and not rules.setting(read, "queue.fold")
end

local function grows(list, read): boolean
	for _, key in list:keys() do
		if (read.value("queue_tree", key, "level") or 1) > 1 then
			return true
		end
	end
	return false
end

-- The lines that the row `key` draws among the rows of `section`.
local function stands(key: string, list, section: string?, read)
	local function depth_of(row: string): number
		return read.value("queue_tree", row, "depth") or 0
	end
	local depth = depth_of(key)
	local through = {}
	for level = 1, depth do
		through[level] = false
	end
	local keys = list:keys(section)
	local at = table.find(keys, key) or #keys
	local function run_of(row: string?): string?
		return row and read.value("queue_tree", row, "open") and read.value("queue_tree", row, "run") or nil
	end
	local run = run_of(key)
	local last = at
	while run and run_of(keys[last + 1]) == run do
		last += 1
	end
	local nearest = depth
	for after = last + 1, #keys do
		local later = depth_of(keys[after])
		nearest = math.min(nearest, later)
		if nearest == 0 then
			break
		elseif later == nearest then
			through[later] = true
		end
	end
	local more = table.remove(through, depth) == true
	local next_row = keys[last + 1]
	return {
		depth = depth, level = read.value("queue_tree", key, "level"), through = through, more = more,
		joined = run ~= nil and run_of(keys[at - 1]) == run, below = last > at or (next_row ~= nil and depth_of(next_row) > depth),
		from = read.value("queue_tree", key, "from"),
	}
end

-- Whether the agent `id` has no row of its own, because its run is closed.
local function hidden(id: string, entry): boolean
	return entry.open == false and entry.line ~= id
end

-- Whether the agent on screen is the one the thin line names, or one of its closed run.
local function on_screen(id: string, entry, read): boolean
	if rules.active({ id = id }, read) then
		return true
	elseif entry.open ~= false then
		return false
	end
	for inside, other in read.value("queue_tree") or {} do
		if other.line == id and rules.active({ id = inside }, read) then
			return true
		end
	end
	return false
end

-- What a screen reader says of a thin line: the agent it opens, or the run that it opens and closes.
local function said(entry): string
	return if entry.more then entry.name .. ", " .. entry.more .. (if entry.more == 1 then " more agent" else " more agents") else "Open " .. entry.name
end

return { said = said, hidden = hidden, open = open, grows = grows, stands = stands, on_screen = on_screen }
