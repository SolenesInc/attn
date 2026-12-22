--!strict
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local store = require("@attn/store")

-- With two pages read ahead by two calls at a time, scrolling at 1,000 rows a second left no row blank; at 2,000 a
-- second some were, until their page came. With one page at a time, rows stayed blank for up to 0.5 s.
local PAGE, AHEAD, CALLS = 200, 2, 2
local KEPT = 12
-- Every 2 s, with both example tiles in view, a check that finds nothing new costs the app 9 ms a second on its
-- main thread, the daemon 2 ms and the program 0.2 ms. A tile out of view checks nothing.
local CHECK_S = 2
-- ui.virtualList takes no more.
local MOST_ROWS = 1_000_000

local version, count = "", 0
local header: { string } = {}
local widths: { number } = {}
local pages: { [number]: { { string } } } = {}
local used: { [number]: number } = {}
local asked: { [number]: boolean } = {}
local tick, drawn, calling = 0, 0, 0
local view = { first = 1, last = 1, down = true }
local problem: string? = nil
local program: string? = nil

local function page_of(row: number): number
	return (row - 1) // PAGE
end

local function ask(first: number, last: number, known: string?): { { string } }?
	local got = attn.run("rows", { first = first, last = last, version = known })
	if got.outcome ~= "ok" then
		problem = got.reason or "The program did not answer."
		return nil
	end
	problem = nil
	local found = got.result
	if found.version ~= version then
		version, count, header = found.version, found.count, found.header
		pages, used, widths = {}, {}, {}
		drawn += 1
		for c, longest in found.longest do
			widths[c] = math.clamp(longest * 7 + 16, 50, 320)
		end
	end
	return found.rows or {}
end

-- The page to read next: one in view, then the ones ahead of the scroll.
local function wanted(): number?
	local from, to = page_of(view.first), page_of(math.min(view.last, count))
	local function missing(p: number): boolean
		return p >= 0 and p <= page_of(count) and pages[p] == nil and not asked[p]
	end
	for p = from, to do
		if missing(p) then
			return p
		end
	end
	for n = 1, AHEAD do
		local p = if view.down then to + n else from - n
		if missing(p) then
			return p
		end
	end
	return nil
end

local function keep(p: number, rows: { { string } })
	tick += 1
	drawn += 1
	pages[p], used[p] = rows, tick
	local held, oldest = 0, p
	for q in pages do
		held += 1
		if used[q] < used[oldest] then
			oldest = q
		end
	end
	if held > KEPT then
		pages[oldest], used[oldest] = nil, nil
	end
end

local function read()
	if calling >= CALLS then
		return
	end
	calling += 1
	local p = if count > 0 then wanted() else nil
	while p do
		asked[p] = true
		local rows = ask(p * PAGE + 1, (p + 1) * PAGE)
		asked[p] = nil
		if rows == nil then
			break
		end
		keep(p, rows)
		p = wanted()
	end
	calling -= 1
end

local function line(cells: { string }, props: { [string]: any })
	local children = {}
	for c, width in widths do
		children[c] = ui.text(cells[c] or "", { size = 12, w = width, pr = 12, truncate = true, weight = props.weight })
	end
	return ui.row(props, children)
end

local function row(i: number)
	local p = page_of(i)
	local held = pages[p]
	if held then
		used[p] = tick
	end
	return line(if held then held[i - p * PAGE] or {} else {}, { h = 24, px = 12, align = "center" })
end

local function grouped(n: number): string
	return (string.gsub(string.reverse((string.gsub(string.reverse(tostring(n)), "(%d%d%d)", "%1,"))), "^,", ""))
end

local function how_many(): string
	if count > MOST_ROWS then
		return `the first {grouped(MOST_ROWS)} of {grouped(count)} rows`
	end
	return if count == 1 then "1 row" else `{grouped(count)} rows`
end

local function said(text: string)
	return ui.col({ pad = 12 }, { ui.text(text, { size = 13, color = "text-2" }) })
end

local function grid()
	local width = 24
	for _, w in widths do
		width += w
	end
	return ui.box({ grow = 1, minH = 0, w = "full", scrollX = true }, {
		ui.col({ w = width, h = "full", minH = 0 }, {
			line(header, { h = 28, px = 12, align = "center", weight = "semibold" }),
			if count == 0 then said("No rows under the header.") else ui.virtualList({
				key = "rows", count = math.min(count, MOST_ROWS), estimatedRowHeight = 24, grow = 1, minH = 0, version = drawn,
				onVisibleRows = function(e)
					if e.first ~= view.first then
						view.down = e.first > view.first
					end
					view.first, view.last = e.first, e.last
					read()
				end,
				renderRow = row,
			}),
		}),
	})
end

local function look()
	if ask(1, 0, version) then
		read()
	end
end

task.spawn(function()
	while attn.subject() do
		task.wait(CHECK_S)
		if program == "started" then
			look()
		end
	end
end)

local function follow_program()
	local state = store.of("attn").read.value("programs", "table/table", "state")
	if state ~= program then
		program = state
		if state == "started" then
			task.defer(look)
		end
	end
end

return {
	render = function()
		local file = attn.subject()
		if file == nil then
			return said("Open a .csv or .tsv file to see it here.")
		end
		follow_program()
		local name = string.match(file.path, "[^/]+$") or file.path
		if problem then
			return said(problem)
		elseif version == "" then
			return said(`Reading {name}`)
		elseif #header == 0 then
			return said(`{name} is empty.`)
		end
		return ui.col({ grow = 1, minH = 0, w = "full" }, {
			ui.row({ h = 32, px = 12, gap = 8, align = "center" }, {
				ui.text(name, { size = 13, weight = "semibold", truncate = true }),
				ui.text(how_many(), { size = 12, color = "muted" }),
			}),
			grid(),
		})
	end,
}
