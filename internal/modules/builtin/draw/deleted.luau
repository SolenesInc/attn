--!strict
--- Boards that were deleted, here or elsewhere, while this screen knew them. Nothing may write to one again, because a
--- late write would bring back a part of it.
local store = require("@attn/store")

local names: { [string]: string } = {}

--- The board of a page. The first page has the board's own id, and the others start with it.
local function board_of(page: string): string
	return string.match(page, "^[^/]+") or page
end

local deleted = {
	--- The name of the board that showed here until it was deleted.
	shown = nil :: string?,
}

--- Notes that there is such a board. One that is not saved yet is not deleted.
function deleted.know(board: string)
	local name = store.read.value("boards", board, "name")
	if store.read.value("boards", board) then
		names[board] = if type(name) == "string" then name else board
	end
end

--- Whether the board of `page` was deleted.
function deleted.has(page: string): boolean
	local loaded: any = (store.read :: any).loaded
	local board = board_of(page)
	return names[board] ~= nil and (not loaded or loaded("boards")) and not store.read.value("boards", board)
end

function deleted.name(board: string): string
	return names[board] or board
end

--- Deletes `board`, whose pages are `pages`. The board itself goes first, so that every screen and list loses it at
--- once. Returns why not all of it went.
function deleted.delete(board: string, pages: { string }): string?
	local latest = store.read.value("last", "board") == board
	local out = store.remove("boards", board)
	if out.outcome ~= "ok" then
		return `Not deleted: {out.reason or out.outcome}`
	end
	local why: string? = nil
	local function remove(...: string)
		local gone = store.remove(...)
		if gone.outcome ~= "ok" then
			why = `The board is deleted, but some of its data stayed: {gone.reason or gone.outcome}`
		end
	end
	for _, page in pages do
		remove("items", page)
	end
	remove("pages", board)
	remove("last", "opened", board)
	remove("last", "pages", board)
	if latest then
		remove("last", "board")
	end
	return why
end

--- An id for a new board that no board had before, so that it finds nothing of a deleted one.
function deleted.new_id(name: string): string
	local base = string.gsub(string.gsub(string.lower(name), "[^%w]+", "-"), "^%-*(.-)%-*$", "%1")
	base = `{if base == "" then "board" else base}-{string.format("%x", os.time())}`
	local id, n = base, 1
	while store.read.value("boards", id) do
		n += 1
		id = `{base}-{n}`
	end
	return id
end

return deleted
