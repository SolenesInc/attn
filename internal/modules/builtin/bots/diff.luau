--!strict
export type Sign = "added" | "removed" | "kept" | "skipped"
export type Run = { sign: Sign, lines: { string } }

local AROUND = 1
local MATCHED_CELLS = 40000 -- 200 by 200 changed lines take 1.9 ms on oma, 2026-12-22; an entry past 12 ms counts against its screen

local function lines_of(text: string): { string }
	if text == "" then
		return {}
	end
	return string.split((string.gsub(text, "\n$", "")), "\n")
end

local function shared_ends(before: { string }, after: { string }): (number, number)
	local most = math.min(#before, #after)
	local head = 0
	while head < most and before[head + 1] == after[head + 1] do
		head += 1
	end
	local tail = 0
	while tail < most - head and before[#before - tail] == after[#after - tail] do
		tail += 1
	end
	return head, tail
end

local function add(runs: { Run }, sign: Sign, line: string)
	local last = runs[#runs]
	if last and last.sign == sign then
		table.insert(last.lines, line)
	else
		table.insert(runs, { sign = sign, lines = { line } })
	end
end

local function add_middle(runs: { Run }, before: { string }, after: { string }, head: number, tail: number)
	local rows, cols = #before - head - tail, #after - head - tail
	local common: { { number } } = {}
	if rows * cols <= MATCHED_CELLS then
		common[rows + 1] = table.create(cols + 1, 0)
		for r = rows, 1, -1 do
			local below, here = common[r + 1], table.create(cols + 1, 0)
			local line = before[head + r]
			for c = cols, 1, -1 do
				here[c] = if line == after[head + c] then below[c + 1] + 1 else math.max(below[c], here[c + 1])
			end
			common[r] = here
		end
	end
	local r, c = 1, 1
	while r <= rows or c <= cols do
		if common[r] and r <= rows and c <= cols and before[head + r] == after[head + c] then
			add(runs, "kept", before[head + r])
			r += 1
			c += 1
		elseif r <= rows and (c > cols or not common[r] or common[r + 1][c] >= common[r][c + 1]) then
			add(runs, "removed", before[head + r])
			r += 1
		else
			add(runs, "added", after[head + c])
			c += 1
		end
	end
end

local function near_changes(runs: { Run }): { Run }
	local near: { Run } = {}
	for i, run in runs do
		local first, last = i == 1, i == #runs
		local wanted = (if first then 0 else AROUND) + (if last then 0 else AROUND)
		if run.sign ~= "kept" or (#run.lines <= wanted and not (first and last)) then
			table.insert(near, run)
		else
			if not first then
				table.insert(near, { sign = "kept", lines = table.move(run.lines, 1, AROUND, 1, {}) })
			end
			if not first and not last then
				table.insert(near, { sign = "skipped", lines = { "⋯" } })
			end
			if not last then
				table.insert(near, { sign = "kept", lines = table.move(run.lines, #run.lines - AROUND + 1, #run.lines, 1, {}) })
			end
		end
	end
	return near
end

return {
	changed = function(before_text: string, after_text: string): { Run }
		local before, after = lines_of(before_text), lines_of(after_text)
		local head, tail = shared_ends(before, after)
		local runs: { Run } = {}
		for i = 1, head do
			add(runs, "kept", before[i])
		end
		add_middle(runs, before, after, head, tail)
		for i = #before - tail + 1, #before do
			add(runs, "kept", before[i])
		end
		return near_changes(runs)
	end,
}
