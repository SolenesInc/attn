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
	local nearest = depth
	for after = at + 1, #keys do
		local later = depth_of(keys[after])
		nearest = math.min(nearest, later)
		if nearest == 0 then
			break
		elseif later == nearest then
			through[later] = true
		end
	end
	local more = table.remove(through, depth) == true
	return { depth = depth, level = read.value("queue_tree", key, "level"), through = through, more = more }
end

return { open = open, grows = grows, stands = stands }
