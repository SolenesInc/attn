package transcripts

import (
	"cmp"
	"encoding/json"
	"maps"
	"os"
	"regexp"
	"slices"
	"strconv"
	"time"
)

// savedTotals is what /stats counted and saved: every day up to one, whose transcripts may be gone since.
type savedTotals struct {
	countedBefore      time.Time
	sessions, messages float64
	activity           map[string]DayActivity
	tokens             map[string]DayTokens
	models             map[string]ModelUsage
	hours              map[int]float64
	longest            *LongestSession
}

const (
	// SDK 0.3.356 took a file of version 1 to 5 with token counts of version 6, and ignored one of any other. The CLI
	// 2.1.356 writes 5 and 6.
	oldestTotals, newestTotals = 1, 5
	totalsTokensVersion        = 6

	// How far the instant where the counting stopped can be from the UTC midnight after the last day, as SDK 0.3.356
	// took it: the time zones reach from UTC+14 to UTC-12.
	earliestMidnight = -14 * time.Hour
	latestMidnight   = 12 * time.Hour
)

// readSavedTotals reads the file /stats keeps. One that it could not have written holds no totals.
func readSavedTotals(path string, zone *time.Location) (savedTotals, bool) {
	data, err := os.ReadFile(path)
	if err != nil {
		return savedTotals{}, false
	}
	file, ok := readFields(data)
	if !ok {
		return savedTotals{}, false
	}
	version, tokensVersion := file.number("version"), file.number("dailyModelTokensVersion")
	activity, hasActivity := file.list("dailyActivity")
	tokens, hasTokens := file.list("dailyModelTokens")
	sessions, hasSessions := file.finite("totalSessions")
	messages, hasMessages := file.finite("totalMessages")
	if version < oldestTotals || version > newestTotals || tokensVersion != totalsTokensVersion ||
		!hasActivity || !hasTokens || !hasSessions || !hasMessages {
		return savedTotals{}, false
	}
	t := savedTotals{
		sessions: sessions, messages: messages,
		activity: map[string]DayActivity{}, tokens: map[string]DayTokens{}, models: map[string]ModelUsage{}, hours: map[int]float64{},
	}
	for _, day := range activity {
		if date, ok := day.date("date"); ok {
			t.activity[date] = DayActivity{Date: date, MessageCount: day.number("messageCount"), SessionCount: day.number("sessionCount"), ToolCallCount: day.number("toolCallCount")}
		}
	}
	for _, day := range tokens {
		if date, ok := day.date("date"); ok {
			models := day.object("tokensByModel")
			byModel := map[string]float64{}
			for _, m := range models {
				byModel[m.Key] = models.number(m.Key)
			}
			t.tokens[date] = DayTokens{Date: date, TokensByModel: byModel}
		}
	}
	if t.countedBefore, ok = t.end(file, zone); !ok {
		return savedTotals{}, false
	}
	for _, m := range file.object("modelUsage") {
		u, _ := readFields(m.Value)
		t.models[m.Key] = ModelUsage{
			UsageStatsTokens: UsageStatsTokens{
				InputTokens: u.number("inputTokens"), OutputTokens: u.number("outputTokens"),
				CacheReadInputTokens: u.number("cacheReadInputTokens"), CacheCreationInputTokens: u.number("cacheCreationInputTokens"),
			},
			WebSearchRequests: u.number("webSearchRequests"), CostUSD: u.number("costUSD"),
			ContextWindow: u.number("contextWindow"), MaxOutputTokens: u.number("maxOutputTokens"),
		}
	}
	hours := file.object("hourCounts")
	for _, h := range hours {
		if hour, err := strconv.Atoi(h.Key); err == nil && hour >= 0 && strconv.Itoa(hour) == h.Key {
			t.hours[hour] = hours.number(h.Key)
		}
	}
	if raw, _ := file.last("longestSession"); len(raw) > 0 && raw[0] == '{' {
		s, _ := readFields(raw)
		t.longest = &LongestSession{Duration: s.number("duration"), MessageCount: s.number("messageCount")}
		t.longest.SessionID, _ = s.str("sessionId")
		if timestamp, _ := s.str("timestamp"); timestamp != "" {
			if _, ok := parseDate(timestamp, zone); ok {
				t.longest.Timestamp = timestamp
			}
		}
	}
	return t, true
}

// end is the instant the totals reach: where the counting stopped, or else the UTC midnight after their last day.
func (t savedTotals) end(file fields, zone *time.Location) (time.Time, bool) {
	date, given := file.date("lastComputedDate")
	if !given {
		days := slices.Collect(maps.Keys(t.activity))
		days = slices.AppendSeq(days, maps.Keys(t.tokens))
		if len(days) == 0 {
			return time.Time{}, false
		}
		date = slices.Max(days)
	}
	last, _ := time.Parse(time.DateOnly, date)
	midnight := last.AddDate(0, 0, 1)
	stopped, _ := file.str("countedBefore")
	at, ok := parseDate(stopped, zone)
	if !given || !ok || at.Before(midnight.Add(earliestMidnight)) || at.After(midnight.Add(latestMidnight)) {
		return midnight, true
	}
	return at, true
}

func (f fields) object(key string) fields {
	raw, _ := f.last(key)
	o, _ := readFields(raw)
	return o
}

func (f fields) list(key string) ([]fields, bool) {
	raw, _ := f.last(key)
	var elements []json.RawMessage
	if json.Unmarshal(raw, &elements) != nil || elements == nil {
		return nil, false
	}
	var list []fields
	for _, e := range elements {
		o, _ := readFields(e)
		list = append(list, o)
	}
	return list, true
}

func (f fields) date(key string) (string, bool) {
	date, _ := f.str(key)
	_, err := time.Parse(time.DateOnly, date)
	return date, err == nil
}

// plus is the totals with what was counted since.
func (t savedTotals) plus(s usageScan, now time.Time) UsageStats {
	activity, tokens, models, hourly := cloned(t.activity), cloned(t.tokens), cloned(t.models), cloned(t.hours)
	for date, added := range s.activity {
		a := activity[date]
		activity[date] = DayActivity{Date: date, MessageCount: a.MessageCount + added.MessageCount, SessionCount: a.SessionCount + added.SessionCount, ToolCallCount: a.ToolCallCount + s.toolCalls[date]}
	}
	for date, usage := range s.usage {
		byModel := cloned(tokens[date].TokensByModel)
		for model, added := range usage {
			byModel[model] += added.sum()
		}
		tokens[date] = DayTokens{Date: date, TokensByModel: byModel}
	}
	for model, added := range s.models {
		m := models[model]
		m.UsageStatsTokens = m.each(added, plus)
		models[model] = m
	}
	hours := slices.Sorted(maps.Keys(t.hours)) // of two equal ones the first is the peak, a saved one before a new one
	for _, hour := range slices.Sorted(maps.Keys(s.hours)) {
		if _, saved := t.hours[hour]; !saved {
			hours = append(hours, hour)
		}
		hourly[hour] += s.hours[hour]
	}
	stats := UsageStats{
		TotalSessions: t.sessions + s.sessions, TotalMessages: t.messages + s.messages,
		DailyActivity: byDate(activity), DailyModelTokens: byDate(tokens), ModelUsage: models, LongestSession: longer(t.longest, s.longest),
		ActiveDays: len(activity), Streaks: streaks(activity, now),
	}
	if days := stats.DailyActivity; len(days) > 0 {
		stats.TotalDays = daysApart(days[0].Date, days[len(days)-1].Date) + 1
		peak := slices.MaxFunc(days, func(a, b DayActivity) int { return cmp.Compare(a.MessageCount, b.MessageCount) })
		stats.PeakActivityDay = &peak.Date
	}
	if len(hours) > 0 {
		peak := slices.MaxFunc(hours, func(a, b int) int { return cmp.Compare(hourly[a], hourly[b]) })
		stats.PeakActivityHour = &peak
	}
	return stats
}

func cloned[K comparable, V any](m map[K]V) map[K]V {
	c := make(map[K]V, len(m))
	maps.Copy(c, m)
	return c
}

func daysApart(from, to string) int {
	a, _ := time.Parse(time.DateOnly, from)
	b, _ := time.Parse(time.DateOnly, to)
	return int((b.Unix() - a.Unix()) / (24 * 60 * 60))
}

// streaks counts days in a row with activity. The current one goes on until a whole day has passed without any.
func streaks(activity map[string]DayActivity, now time.Time) UsageStreaks {
	var s UsageStreaks
	run, before := 0, ""
	today := now.Format(time.DateOnly)
	for _, date := range slices.Sorted(maps.Keys(activity)) {
		if before == "" || daysApart(before, date) != 1 {
			run = 0
		}
		run++
		before = date
		s.LongestStreak = max(s.LongestStreak, run)
		if since := daysApart(date, today); since == 0 || since == 1 {
			s.CurrentStreak = run
		}
	}
	return s
}

var isoDate = regexp.MustCompile(`^(\d{4}|[+-]\d{6})(?:-(\d\d)(?:-(\d\d))?)?(?:T(\d\d):(\d\d)(?::(\d\d)(?:\.(\d+))?)?(Z|([+-])(\d\d):(\d\d))?)?$`)

// parseDate reads the date forms that ECMAScript defines. One with a time and no offset is in zone.
func parseDate(s string, zone *time.Location) (time.Time, bool) {
	p := isoDate.FindStringSubmatch(s)
	if p == nil {
		return time.Time{}, false
	}
	part := func(i, missing int) int {
		if p[i] == "" {
			return missing
		}
		n, _ := strconv.Atoi(p[i])
		return n
	}
	year, month, day, hour, minute, second := part(1, 0), part(2, 1), part(3, 1), part(4, 0), part(5, 0), part(6, 0)
	millisecond := 0
	if fraction := p[7]; fraction != "" {
		millisecond, _ = strconv.Atoi((fraction + "00")[:3])
	}
	midnight := hour == 24 && minute == 0 && second == 0 && millisecond == 0
	if month < 1 || month > 12 || day < 1 || day > 31 || hour > 23 && !midnight || minute > 59 || second > 59 {
		return time.Time{}, false
	}
	switch offset, hours, minutes := p[8], part(10, 0), part(11, 0); {
	case hours > 23 || minutes > 59:
		return time.Time{}, false
	case p[4] == "" || offset == "Z":
		zone = time.UTC
	case offset != "":
		east := (hours*60 + minutes) * 60
		if p[9] == "-" {
			east = -east
		}
		zone = time.FixedZone(offset, east)
	}
	return time.Date(year, time.Month(month), day, hour, minute, second, millisecond*int(time.Millisecond), zone), true
}
