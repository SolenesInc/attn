--!strict
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local store = require("@attn/store")

-- With two pages read ahead by two calls at a time, scrolling at 1,000 rows a second left no row blank; at 2,000 a
-- second some were, until their page came. With one page at a time, rows stayed blank for up to 0.5 s.
local PAGE, AHEAD, CALLS = 200, 2, 2
-- attn stops a screen past 4 MiB. With every cell at the 120 bytes that the program sends at most, these kept the
-- screen under 3.4 MB for 8 to 60 columns.
local KEPT, PAGE_CELLS = 5, 1600
-- attn stops a screen that builds more than 4,000 elements in a frame, and ui.virtualList builds up to five views of
-- rows. A row is one element, and so is each of its cells.
local MOST_BUILT, VIEWS = 2800, 5
-- Every 2 s, with both example tiles in view, a check that finds nothing new costs the app 9 ms a second on its
-- main thread, the daemon 2 ms and the program 0.2 ms. A tile out of view checks nothing.
local CHECK_S = 2
-- ui.virtualList takes no more.
local MOST_ROWS = 1_000_000

local version, count, columns = "", 0, 0
local left, tallest = 1, 0
local header: { string } = {}
local widths: { number } = {}
local pages: { [number]: { { string } } } = {}
local used: { [number]: number } = {}
local asked: { [number]: thread } = {}
local tick, drawn, shape = 0, 0, 0
local view = { first = 1, last = 1, down = true }
local problem: string? = nil
local program: string? = nil

-- The columns drawn at once, for the most rows that were in view.
local function shown(): number
	return math.min(columns, if tallest == 0 then 8 else math.max(1, MOST_BUILT // (VIEWS * tallest) - 1))
end

local function page_rows(): number
	return math.min(PAGE, PAGE_CELLS // math.max(1, shown()))
end

local function page_of(row: number): number
	return (row - 1) // page_rows()
end

local function forget()
	pages, used, header, widths = {}, {}, {}, {}
	shape += 1
	drawn += 1
end

local function ask(first: number, last: number, known: string?): { { string } }?
	local asked_shape = shape
	local right = left + math.max(1, shown()) - 1
	local got = attn.run("rows", { first = first, last = last, left = left, right = right, version = known })
	if got.outcome ~= "ok" then
		problem = got.reason or "The program did not answer."
		return nil
	end
	problem = nil
	local found = got.result
	if found.version ~= version then
		version, count, columns = found.version, found.count, found.columns
		left = math.clamp(left, 1, math.max(1, columns - shown() + 1))
		forget()
	elseif found.header and shape == asked_shape then
		header = found.header
		for c, longest in found.longest do
			widths[c] = math.clamp(longest * 7 + 16, 50, 320)
		end
		return found.rows
	end
	return {}
end

-- A thread that attn stopped at a limit reads no more, so its page is free again.
local function reading(p: number): boolean
	return asked[p] ~= nil and coroutine.status(asked[p]) ~= "dead"
end

-- The page to read next: one in view, then the ones ahead of the scroll.
local function wanted(): number?
	local last_row = math.max(count, 1)
	local from, to = page_of(view.first), page_of(math.min(view.last, last_row))
	local function missing(p: number): boolean
		return p >= 0 and p <= page_of(last_row) and pages[p] == nil and not reading(p)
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
	local calls = 0
	for p in asked do
		calls += if reading(p) then 1 else 0
	end
	local p = if columns > 0 and calls < CALLS then wanted() else nil
	while p do
		local asked_shape, size = shape, page_rows()
		asked[p] = coroutine.running()
		local rows = ask(p * size + 1, (p + 1) * size)
		asked[p] = nil
		if rows == nil then
			break
		end
		if shape == asked_shape then
			keep(p, rows)
		end
		p = wanted()
	end
end

local function turn_to(column: number)
	local to = math.clamp(column, 1, math.max(1, columns - shown() + 1))
	if to ~= left then
		left = to
		forget()
		read()
	end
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
	local props = { h = 24, px = 12, align = "center" }
	return if held then line(held[i - p * page_rows()] or {}, props) else ui.row(props, {})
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

local function which_columns(): string
	return if shown() < columns then ` · columns {left}–{left + shown() - 1} of {columns}, ← → for the others` else ""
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
					local before = shown()
					tallest = math.max(tallest, e.last - e.first + 1)
					if shown() ~= before then
						forget()
					end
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
		elseif columns == 0 then
			return said(`{name} is empty.`)
		end
		return ui.keys({ key = "keys", autofocus = true, keys = { { "Left", "earlier columns" }, { "Right", "later columns" } },
			onKey = function(e)
				turn_to(if e.name == "Left" then left - shown() else left + shown())
			end }, {
			ui.col({ grow = 1, minH = 0, w = "full" }, {
				ui.row({ h = 32, px = 12, gap = 8, align = "center" }, {
					ui.text(name, { size = 13, weight = "semibold", truncate = true }),
					ui.text(how_many() .. which_columns(), { size = 12, color = "muted" }),
				}),
				grid(),
			}),
		})
	end,
}
