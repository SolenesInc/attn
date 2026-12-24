package transcripts

import (
	"bufio"
	"encoding/json"
	"errors"
	"io/fs"
	"maps"
	"math"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/claudesdk"
)

type UsageStatsOptions struct {
	// Entrypoint counts only what this entrypoint's Claude Code wrote.
	Entrypoint claudesdk.Opt[string] `json:"entrypoint,omitzero"`
	// ExcludeInternal leaves out what an unreleased Claude Code wrote. The totals that /stats saved still include it,
	// unless a transcript written since then shows such use.
	ExcludeInternal bool `json:"excludeInternal,omitzero"`
	// Recent also answers UsageStats.Recent.
	Recent bool `json:"recent,omitzero"`
}

// UsageStats counts sessions, messages and tokens. Its dates are local days, YYYY-MM-DD, and its numbers JavaScript's,
// since the totals that /stats saved can hold any.
type UsageStats struct {
	TotalSessions    float64               `json:"totalSessions"`
	TotalMessages    float64               `json:"totalMessages"`
	TotalDays        int                   `json:"totalDays"`
	ActiveDays       int                   `json:"activeDays"`
	Streaks          UsageStreaks          `json:"streaks"`
	DailyActivity    []DayActivity         `json:"dailyActivity"`
	DailyModelTokens []DayTokens           `json:"dailyModelTokens"`
	LongestSession   *LongestSession       `json:"longestSession"`
	ModelUsage       map[string]ModelUsage `json:"modelUsage"`
	PeakActivityDay  *string               `json:"peakActivityDay"`
	PeakActivityHour *int                  `json:"peakActivityHour"`
	Recent           *RecentUsage          `json:"recent,omitempty"`
}

type UsageStreaks struct {
	CurrentStreak int `json:"currentStreak"`
	LongestStreak int `json:"longestStreak"`
}

type DayActivity struct {
	Date          string  `json:"date"`
	MessageCount  float64 `json:"messageCount"`
	SessionCount  float64 `json:"sessionCount"`
	ToolCallCount float64 `json:"toolCallCount"`
}

type DayTokens struct {
	Date          string             `json:"date"`
	TokensByModel map[string]float64 `json:"tokensByModel"`
}

type LongestSession struct {
	SessionID    string  `json:"sessionId"`
	Duration     float64 `json:"duration"` // in milliseconds
	MessageCount float64 `json:"messageCount"`
	Timestamp    string  `json:"timestamp"`
}

type UsageStatsTokens struct {
	InputTokens              float64 `json:"inputTokens"`
	OutputTokens             float64 `json:"outputTokens"`
	CacheReadInputTokens     float64 `json:"cacheReadInputTokens"`
	CacheCreationInputTokens float64 `json:"cacheCreationInputTokens"`
}

// ModelUsage has figures besides the tokens that only the totals /stats saved can hold; no transcript adds to them.
type ModelUsage struct {
	UsageStatsTokens
	WebSearchRequests float64 `json:"webSearchRequests"`
	CostUSD           float64 `json:"costUSD"`
	ContextWindow     float64 `json:"contextWindow"`
	MaxOutputTokens   float64 `json:"maxOutputTokens"`
}

// RecentUsage is the last 30 days that saw a session start or a model answer.
type RecentUsage struct {
	FromDate string      `json:"fromDate"`
	Days     []RecentDay `json:"days"`
}

type RecentDay struct {
	Date             string                      `json:"date"`
	UsageByModel     map[string]UsageStatsTokens `json:"usageByModel"`
	LongestSessionMs *float64                    `json:"longestSessionMs,omitempty"`
}

const (
	// SDK 0.3.356 counted a message 182 days old and not one of 183 when no totals were saved.
	daysWithoutTotals = 182
	recentDays        = 30
)

// ReadUsageStats answers the counts behind /stats from the transcripts under a Claude Code config folder and the totals
// that /stats saved there, for the local days of now. It reads every transcript written since those totals, and without
// them every one of the last 182 days, so nobody should wait on it: 160,000 lines took 5.1 s, and the SDK 1.8 s.
func ReadUsageStats(configDir string, now time.Time, o UsageStatsOptions) (UsageStats, error) {
	files, err := listTranscripts(filepath.Join(configDir, "projects"))
	if err != nil {
		return UsageStats{}, err
	}
	today := now.Format(time.DateOnly)
	scan := func(since time.Time) usageScan {
		return scanUsage(files, since, today, now.Location(), o)
	}
	totals, saved := savedTotals{}, false
	if o.Entrypoint.IsZero() {
		totals, saved = readSavedTotals(filepath.Join(configDir, "stats-cache.json"), now.Location())
	}
	var since time.Time
	var counted usageScan
	if saved {
		if since = totals.countedBefore; since.In(now.Location()).Format(time.DateOnly) > today {
			since = midnight(now, 0)
		}
		counted = scan(since)
	}
	if !saved || o.ExcludeInternal && counted.internal {
		totals = savedTotals{}
		since = midnight(now, -daysWithoutTotals)
		counted = scan(since)
	}
	stats := totals.plus(counted, now)
	if o.Recent {
		from := midnight(now, 1-recentDays)
		recent := counted
		if since.After(from) {
			recent = scan(from)
			stats.LongestSession = longer(stats.LongestSession, recent.longest)
		}
		stats.Recent = recent.recent(from.Format(time.DateOnly))
	}
	return stats, nil
}

// midnight is the start of a local day: 01:00 where the clock change skips the hour before it.
func midnight(now time.Time, days int) time.Time {
	at := func(hour int) time.Time {
		return time.Date(now.Year(), now.Month(), now.Day()+days, hour, 0, 0, 0, now.Location())
	}
	if start := at(0); start.Day() == at(12).Day() {
		return start
	}
	return at(1)
}

type transcriptFile struct {
	path     string
	session  string // empty for a subagent's
	modified time.Time
}

// listTranscripts lists each project's sessions and then their subagents. A message that two of them hold counts for
// the first.
func listTranscripts(projects string) ([]transcriptFile, error) {
	folders, err := os.ReadDir(projects)
	if err != nil && !errors.Is(err, fs.ErrNotExist) {
		return nil, err
	}
	var files []transcriptFile
	add := func(folder, prefix string, session func(name string) string) (inner []string) {
		entries, _ := os.ReadDir(folder)
		for _, e := range entries {
			if !e.Type().IsRegular() || !strings.HasPrefix(e.Name(), prefix) || !strings.HasSuffix(e.Name(), ".jsonl") {
				continue
			}
			if info, err := e.Info(); err == nil {
				files = append(files, transcriptFile{path: filepath.Join(folder, e.Name()), session: session(e.Name()), modified: info.ModTime()})
			}
		}
		return subfolders(folder, entries)
	}
	subagent := func(string) string { return "" }
	for _, project := range subfolders(projects, folders) {
		for _, session := range add(project, "", sessionName) {
			for _, folder := range add(filepath.Join(session, "subagents"), "agent-", subagent) {
				if filepath.Base(folder) != "workflows" {
					continue
				}
				workflows, _ := os.ReadDir(folder)
				for _, workflow := range subfolders(folder, workflows) {
					add(workflow, "agent-", subagent)
				}
			}
		}
	}
	return files, nil
}

func subfolders(folder string, entries []os.DirEntry) []string {
	var paths []string
	for _, e := range entries {
		if e.IsDir() {
			paths = append(paths, filepath.Join(folder, e.Name()))
		}
	}
	return paths
}

func sessionName(file string) string {
	if file == ".jsonl" {
		return file
	}
	return strings.TrimSuffix(file, ".jsonl")
}

// usageScan is what the transcripts written since an instant hold.
type usageScan struct {
	since    time.Time
	today    string
	zone     *time.Location
	options  UsageStatsOptions
	answers  map[string]UsageStatsTokens // by message id, or else the line's uuid, the most each count reached
	internal bool

	sessions, messages float64
	activity           map[string]DayActivity
	toolCalls          map[string]float64
	usage              map[string]map[string]UsageStatsTokens // by day and model
	models             map[string]UsageStatsTokens
	hours              map[int]float64
	longest            *LongestSession
	longestByDay       map[string]float64
}

func scanUsage(files []transcriptFile, since time.Time, today string, zone *time.Location, o UsageStatsOptions) usageScan {
	s := usageScan{
		since: since, today: today, zone: zone, options: o, answers: map[string]UsageStatsTokens{},
		activity: map[string]DayActivity{}, toolCalls: map[string]float64{}, usage: map[string]map[string]UsageStatsTokens{}, models: map[string]UsageStatsTokens{},
		hours: map[int]float64{}, longestByDay: map[string]float64{},
	}
	for _, f := range files {
		if !f.modified.Before(since) {
			s.file(f)
		}
	}
	return s
}

// message is a line that /stats counts.
type message struct {
	entry
	timestamp string
	at        time.Time
	day       string
}

func (s *usageScan) file(f transcriptFile) {
	file, err := os.Open(f.path)
	if err != nil {
		return
	}
	defer file.Close()
	main := f.session != ""
	var first, last message
	messages := 0
	lines := bufio.NewReader(file)
	for err == nil {
		var line []byte
		line, err = lines.ReadBytes('\n')
		m, ok := s.message(line)
		if !ok || main && m.is("isSidechain") {
			continue
		}
		if messages == 0 {
			first = m
		}
		last = m
		messages++
		if first.day <= s.today && m.day <= s.today {
			s.count(m, main)
		}
	}
	if main && messages > 0 && first.day <= s.today {
		s.session(f.session, first, last, messages)
	}
}

func (s *usageScan) message(line []byte) (message, bool) {
	if len(line) == 0 || line[0] == 0 {
		return message{}, false
	}
	m := message{entry: readEntry(claudesdk.DecodeUTF8(line))}
	switch m.kind {
	case "user", "assistant", "attachment", "system":
	default:
		return message{}, false
	}
	var ok bool
	m.timestamp, _ = m.str("timestamp")
	if m.at, ok = parseDate(m.timestamp, s.zone); !ok {
		return message{}, false
	}
	m.day = m.at.In(s.zone).Format(time.DateOnly)
	if want, set := s.options.Entrypoint.Get(); set {
		if entrypoint, ok := m.str("entrypoint"); !ok || entrypoint != want {
			return message{}, false
		}
	}
	if user, _ := m.str("userType"); user == "ant" {
		s.internal = true
		return m, !s.options.ExcludeInternal
	}
	return m, true
}

func (s *usageScan) covers(m message) bool { return !m.at.Before(s.since) }

func (s *usageScan) session(id string, first, last message, messages int) {
	if !s.covers(first) {
		return
	}
	duration := float64(last.at.UnixMilli() - first.at.UnixMilli())
	s.sessions++
	a := s.activity[first.day]
	a.SessionCount++
	s.activity[first.day] = a
	s.hours[first.at.In(s.zone).Hour()]++
	s.longest = longer(s.longest, &LongestSession{SessionID: id, Duration: duration, MessageCount: float64(messages), Timestamp: first.timestamp})
	s.longestByDay[first.day] = max(s.longestByDay[first.day], duration)
}

func longer(a, b *LongestSession) *LongestSession {
	if a == nil || b != nil && b.Duration > a.Duration {
		return b
	}
	return a
}

func (s *usageScan) count(m message, main bool) {
	var body fields
	if m.kind == "assistant" {
		raw, _ := m.fields.last("message")
		body, _ = readFields(raw)
	}
	if s.covers(m) {
		s.toolCalls[m.day] += toolCalls(body)
		if main {
			s.messages++
			a := s.activity[m.day]
			a.MessageCount++
			s.activity[m.day] = a
		}
	}
	raw, _ := body.last("usage")
	model, _ := body.str("model")
	if !truthy(raw) || model == "<synthetic>" {
		return
	}
	added := readTokens(raw)
	id, _ := body.str("id")
	if id == "" {
		id, _ = m.str("uuid")
	}
	if id != "" {
		before := s.answers[id]
		s.answers[id] = added.each(before, math.Max)
		added = s.answers[id].each(before, func(now, before float64) float64 { return now - before })
	}
	if !s.covers(m) {
		return
	}
	if model == "" {
		model = "unknown"
	}
	if added.sum() <= 0 {
		added = UsageStatsTokens{}
	}
	s.models[model] = s.models[model].each(added, plus)
	if added == (UsageStatsTokens{}) {
		return
	}
	if s.usage[m.day] == nil {
		s.usage[m.day] = map[string]UsageStatsTokens{}
	}
	s.usage[m.day][model] = s.usage[m.day][model].each(added, plus)
}

func toolCalls(body fields) float64 {
	raw, _ := body.last("content")
	var content []json.RawMessage
	if json.Unmarshal(raw, &content) != nil {
		return 0
	}
	calls := 0.0
	for _, block := range content {
		if readEntry(block).kind == "tool_use" {
			calls++
		}
	}
	return calls
}

func readTokens(raw json.RawMessage) UsageStatsTokens {
	usage, _ := readFields(raw)
	return UsageStatsTokens{
		InputTokens: usage.number("input_tokens"), OutputTokens: usage.number("output_tokens"),
		CacheReadInputTokens: usage.number("cache_read_input_tokens"), CacheCreationInputTokens: usage.number("cache_creation_input_tokens"),
	}
}

func plus(a, b float64) float64 { return a + b }

func (t UsageStatsTokens) each(o UsageStatsTokens, f func(a, b float64) float64) UsageStatsTokens {
	return UsageStatsTokens{
		InputTokens: f(t.InputTokens, o.InputTokens), OutputTokens: f(t.OutputTokens, o.OutputTokens),
		CacheReadInputTokens:     f(t.CacheReadInputTokens, o.CacheReadInputTokens),
		CacheCreationInputTokens: f(t.CacheCreationInputTokens, o.CacheCreationInputTokens),
	}
}

func (t UsageStatsTokens) sum() float64 {
	return t.InputTokens + t.OutputTokens + t.CacheReadInputTokens + t.CacheCreationInputTokens
}

func (s usageScan) recent(from string) *RecentUsage {
	days := map[string]RecentDay{}
	for date, usage := range s.usage {
		days[date] = RecentDay{Date: date, UsageByModel: usage}
	}
	for date, longest := range s.longestByDay {
		day, ok := days[date]
		if !ok {
			day = RecentDay{Date: date, UsageByModel: map[string]UsageStatsTokens{}}
		}
		day.LongestSessionMs = &longest
		days[date] = day
	}
	maps.DeleteFunc(days, func(date string, _ RecentDay) bool { return date < from })
	return &RecentUsage{FromDate: from, Days: byDate(days)}
}

func byDate[T any](days map[string]T) []T {
	sorted := []T{}
	for _, date := range slices.Sorted(maps.Keys(days)) {
		sorted = append(sorted, days[date])
	}
	return sorted
}
