--!strict
export type Kind = "every" | "days" | "monthly" | "once" | "cron"
export type When = {
	kind: Kind,
	every: string,
	days: { [number]: boolean },
	day: string,
	date: string,
	time: string,
	cron: string,
}

local EVERY = {
	{ key = "*/5 * * * *", label = "5 minutes" },
	{ key = "*/10 * * * *", label = "10 minutes" },
	{ key = "*/15 * * * *", label = "15 minutes" },
	{ key = "*/20 * * * *", label = "20 minutes" },
	{ key = "*/30 * * * *", label = "30 minutes" },
	{ key = "0 * * * *", label = "1 hour" },
	{ key = "0 */2 * * *", label = "2 hours" },
	{ key = "0 */3 * * *", label = "3 hours" },
	{ key = "0 */4 * * *", label = "4 hours" },
	{ key = "0 */6 * * *", label = "6 hours" },
	{ key = "0 */8 * * *", label = "8 hours" },
	{ key = "0 */12 * * *", label = "12 hours" },
}
local MONTHS = { "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec" }
local DAY_S = 86400

local function instant(year: number, month: number, day: number): number
	return os.time({ year = year, month = month, day = day, hour = 0, min = 0, sec = 0 })
end

local function here(now: string)
	local year, month, day, hour, minute, second = string.match(now, "^(%d+)-(%d+)-(%d+)T(%d+):(%d+):(%d+)")
	return os.date(
		"*t",
		os.time({
			year = tonumber(year) :: number,
			month = tonumber(month) :: number,
			day = tonumber(day) :: number,
			hour = tonumber(hour),
			min = tonumber(minute),
			sec = tonumber(second),
		})
	)
end

local function local_day(now: string): number
	local today = here(now)
	return instant(today.year, today.month, today.day)
end

local function day_words(day: number): string
	local words = string.gsub(os.date("!%a, %b %d", day), " 0", " ")
	return words
end

local function day_of(text: string, today: number): number?
	local year, month, day = string.match(text, "^%s*(%d%d%d%d)-(%d%d?)-(%d%d?)%s*$")
	if year then
		return instant(tonumber(year) :: number, tonumber(month) :: number, tonumber(day) :: number)
	end
	local date: number?, number: number?, named_year: number? = nil, nil, nil
	for word in string.gmatch((string.gsub(text, ",", " ")), "%S+") do
		local named_month = string.match(word, "^%a+$") and table.find(MONTHS, string.lower(string.sub(word, 1, 3)))
		if named_month and not number then
			number = named_month
		elseif string.match(word, "^%d%d?$") and not date then
			date = tonumber(word)
		elseif string.match(word, "^%d%d%d%d$") and not named_year then
			named_year = tonumber(word)
		elseif named_month or not string.match(word, "^%a+$") then
			return nil
		end
	end
	if not date or not number then
		return nil
	end
	if named_year then
		return instant(named_year, number, date)
	end
	local this_year = os.date("!*t", today).year
	local next_one = instant(this_year, number, date)
	return if next_one >= today then next_one else instant(this_year + 1, number, date)
end

local function date_words(iso: string, today: number): string
	local day = day_of(iso, today)
	if not day then
		return iso
	end
	local words = day_words(day)
	return if day_of(words, today) == day then words else words .. os.date("!, %Y", day)
end

local function days_field(days: { [number]: boolean }): string
	local parts: { string } = {}
	local day = 0
	while day <= 6 do
		local last = day
		while days[day] and days[last + 1] do
			last += 1
		end
		if days[day] and last - day >= 2 then
			table.insert(parts, day .. "-" .. last)
		elseif days[day] then
			for each = day, last do
				table.insert(parts, tostring(each))
			end
		end
		day = last + 1
	end
	local field = table.concat(parts, ",")
	return if field == "0-6" then "*" else field
end

local function days_of(field: string): { [number]: boolean }
	local days: { [number]: boolean } = {}
	for _, part in string.split(if field == "*" then "0-6" else field, ",") do
		local first, last = string.match(part, "^(%d)%-?(%d?)$")
		if first then
			local from = tonumber(first) :: number
			for day = from, tonumber(last) or from do
				days[day] = true
			end
		end
	end
	return days
end

local function time_words(hour: string, minute: string): string
	return string.format("%02d:%02d", tonumber(hour) or 0, tonumber(minute) or 0)
end

local function clock_fields(time: string): (string, string)
	local hour, minute = string.match(time, "^%s*(%d+):(%d+)%s*$")
	if hour then
		return tostring(tonumber(hour)), tostring(tonumber(minute))
	end
	return "", (string.gsub(time, "%s", ""))
end

local function cron_of(when: When): string
	local hour, minute = clock_fields(when.time)
	if when.kind == "every" then
		return when.every
	elseif when.kind == "days" then
		return minute .. " " .. hour .. " * * " .. days_field(when.days)
	elseif when.kind == "monthly" then
		return minute .. " " .. hour .. " " .. string.gsub(when.day, "%s", "") .. " * *"
	end
	return when.cron
end

local function fresh(now: string): When
	return {
		kind = "every",
		every = "*/30 * * * *",
		days = days_of("1-5"),
		day = "1",
		date = day_words(local_day(now) + DAY_S),
		time = "09:00",
		cron = "",
	}
end

local function every_has(cron: string): boolean
	for _, choice in EVERY do
		if choice.key == cron then
			return true
		end
	end
	return false
end

local function read(cron: string?, at: string?, now: string): When
	local when = fresh(now)
	if at then
		when.kind = "once"
		when.date = date_words(string.sub(at, 1, 10), local_day(now))
		when.time = string.sub(at, 12, 16)
		return when
	end
	local written = cron or ""
	when.cron = written
	if every_has(written) then
		when.kind, when.every = "every", written
		return when
	end
	local minute, hour, day, week = string.match(written, "^(%d+) (%d+) (%S+) %* (%S+)$")
	if minute then
		local controls = table.clone(when)
		controls.kind = if day == "*" then "days" else "monthly"
		controls.time = time_words(hour, minute)
		controls.days = if day == "*" then days_of(week) else when.days
		controls.day = if day == "*" then "1" else day
		if cron_of(controls) == written then
			return controls
		end
	end
	when.kind = "cron"
	return when
end

local function schedule(when: When, now: string): { cron: string?, at: string? }
	if when.kind ~= "once" then
		return { cron = cron_of(when) }
	end
	local day = day_of(when.date, local_day(now))
	local date = if day then os.date("!%Y-%m-%d", day) else when.date
	local hour, minute = string.match(when.time, "^%s*(%d+):(%d+)%s*$")
	return { at = date .. "T" .. (if hour then time_words(hour, minute) else when.time) }
end

local function run_words(at: string, passed: (string) -> boolean): string
	local year, month, day, clock, zone = string.match(at, "^(%d+)-(%d+)-(%d+)T(%d+:%d+):%d+(.*)$")
	if not year then
		return at
	end
	local date = instant(tonumber(year) :: number, tonumber(month) :: number, tonumber(day) :: number)
	local over = os.date("!%Y-%m-%dT00:00:00", date + DAY_S) .. zone
	return (if passed(over) then day_words(date) else "Today") .. " " .. clock
end

return {
	EVERY = EVERY,
	fresh = fresh,
	here = here,
	read = read,
	schedule = schedule,
	run_words = run_words,
}
