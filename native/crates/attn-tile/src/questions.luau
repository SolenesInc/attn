local run = ...

local function ask(call, options)
	local answer = run("dialog.open", options)
	if answer.outcome == "refused" then
		error(`{call}: {answer.reason}`, 3)
	end
	return answer.result
end

return {
	dialog = function(options)
		return ask("attn.dialog", options)
	end,
	confirm = function(options)
		if type(options) == "table" and options.buttons ~= nil then
			error("attn.confirm: buttons is only for attn.dialog", 2)
		end
		return ask("attn.confirm", options) ~= nil
	end,
}
