local run = ...

local FIELD = { "label", "placeholder", "value", "hint", "type", "required", "min", "max", "lines" }

local function answered(call, answer)
	if answer.outcome == "refused" then
		error(`{call}: {answer.reason}`, 4)
	end
	return answer.result
end

local function checked(call, result, check, value_of)
	while result and result.ticket do
		local ran, reason = pcall(check, value_of(result), result.button)
		if ran and reason ~= nil and type(reason) ~= "string" then
			ran, reason = false, `{call}: check returns why the answer does not fit, or nothing when it does`
		end
		local reply = { ticket = result.ticket, reason = if ran then reason else nil }
		result = run("dialog.reply", reply).result
		if not ran then
			error(reason, 0)
		end
	end
	return result
end

local function ask(call, options, value_of)
	if type(options) ~= "table" or options.check == nil then
		return answered(call, run("dialog.open", options))
	end
	if type(options.check) ~= "function" then
		error(`{call}: check is a function`, 3)
	end
	local given = table.clone(options)
	given.check, given.checks = nil, true
	return checked(call, answered(call, run("dialog.open", given)), options.check, value_of)
end

local function refuses(call, options, names)
	for _, name in names do
		if type(options) == "table" and options[name] ~= nil then
			error(`{call}: {name} is only for attn.dialog`, 3)
		end
	end
end

local function all(result)
	return result.values
end

local function one(result)
	return result.values.value
end

return {
	dialog = function(options)
		local result = ask("attn.dialog", options, all)
		return if result then { button = result.button, values = result.values } else nil
	end,
	confirm = function(options)
		refuses("attn.confirm", options, { "buttons", "body" })
		return ask("attn.confirm", options, all) ~= nil
	end,
	prompt = function(options)
		refuses("attn.prompt", options, { "buttons", "body" })
		if type(options) == "table" then
			local given = table.clone(options)
			given.field = {}
			for _, name in FIELD do
				given.field[name], given[name] = options[name], nil
			end
			options = given
		end
		local result = ask("attn.prompt", options, one)
		return if result then one(result) else nil
	end,
}
