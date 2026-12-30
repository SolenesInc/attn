--!strict
--- The icons of the board's tools, in its own hand. Gives a function that draws them again when another tool is on.
local attn = require("@attn/attn")
local rough = require("./rough")

return function(tools: { { tool: string } }): (string) -> ()
	local icon_of: { [string]: any } = {}
	for _, t in tools do
		icon_of[t.tool] = attn.canvas("icon-" .. t.tool)
	end
	local icons_for = ""

	return function(tool: string)
		if icons_for == tool then
			return
		end
		icons_for = tool
		for _, t in tools do
			local c = icon_of[t.tool]
			local on = if t.tool == tool then "accent" else "text-2"
			c:clear()
			local lines: rough.Lines
			if t.tool == "select" then
				lines = { { 5, 3, 5, 16, 8.5, 12.5, 11, 17.5, 13, 16.5, 10.7, 11.8, 15.5, 11.5, 5, 3 } }
			elseif t.tool == "box" then
				lines = rough.box(15, 12, "icon", 0.35)
			elseif t.tool == "ellipse" then
				lines = rough.ellipse(16, 13, "icon", 0.35)
			elseif t.tool == "arrow" then
				lines = rough.line(3, 16, 17, 4, "icon", 0.3)
				for _, line in { { 11, 4, 17, 4, 16.5, 10 } } do
					table.insert(lines, line)
				end
			elseif t.tool == "eraser" then
				lines = { { 4, 13, 11, 4, 16.5, 8.5, 9.5, 17, 7, 17, 4, 13 }, { 7.5, 8.5, 13, 13 } }
			elseif t.tool == "pen" then
				lines = { { 3, 15, 5, 8, 8, 5, 9, 9, 7.5, 14, 10, 14.5, 13, 10, 14.5, 13, 17.5, 11.5 } }
			else
				lines = { { 4, 5, 16, 5 }, { 10, 5, 10, 16.5 } }
			end
			local dx = if t.tool == "box" then 2.5 elseif t.tool == "ellipse" then 2 else 0
			local dy = if t.tool == "box" then 4 elseif t.tool == "ellipse" then 3.5 else 0
			for _, line in lines do
				local out = {}
				for i = 1, #line, 2 do
					out[i], out[i + 1] = line[i] + dx, line[i + 1] + dy
				end
				c:path(out, 1.4, on)
			end
		end
	end
end
