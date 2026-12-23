package automation

import (
	"fmt"
	"slices"
	"strconv"
	"strings"
	"time"
)

func (t TriggerSpec) RoutineWords() string {
	words := t.Schedule.Words()
	if t.Schedule.TimeZone != "" {
		words += ", " + placeOfZone(t.Schedule.TimeZone) + " time"
	}
	if t.CatchUp == "skip" {
		words += " · Skip missed runs"
	}
	return words
}

func placeOfZone(zone string) string {
	return strings.ReplaceAll(zone[strings.LastIndex(zone, "/")+1:], "_", " ")
}

func (s ScheduleSpec) Words() string {
	if s.OneTime() {
		at, err := time.Parse(localMinute, s.At)
		if err != nil {
			return "Once at " + s.At
		}
		return at.Format("Once on Mon 2 Jan 2006 at 15:04")
	}
	expression := strings.TrimSpace(s.Cron)
	if words, ok := cronWords(strings.Fields(expression)); ok {
		return words
	}
	return "Cron " + expression
}

func cronWords(fields []string) (string, bool) {
	if len(fields) != 5 || fields[3] != "*" {
		return "", false
	}
	minute, hour, monthDay, weekDays := fields[0], fields[1], fields[2], fields[4]
	if monthDay != "*" {
		day, dayOK := cronNumber(monthDay)
		at, atOK := clockWords(hour, minute)
		if !dayOK || !atOK || weekDays != "*" {
			return "", false
		}
		return fmt.Sprintf("Monthly on day %d at %s", day, at), true
	}
	days, ok := weekDayWords(weekDays)
	if !ok {
		return "", false
	}
	if at, ok := clockWords(hour, minute); ok {
		if days == "" {
			days = "Every day"
		}
		return days + " at " + at, true
	}
	every, ok := intervalWords(minute, hour)
	if !ok {
		return "", false
	}
	if days != "" {
		if days == "Weekdays" || days == "Weekends" {
			days = strings.ToLower(days)
		}
		every += ", " + days
	}
	return every, true
}

func cronNumber(field string) (int, bool) {
	n, err := strconv.Atoi(field)
	return n, err == nil && n >= 0
}

func clockWords(hour, minute string) (string, bool) {
	h, hourOK := cronNumber(hour)
	m, minuteOK := cronNumber(minute)
	return fmt.Sprintf("%02d:%02d", h, m), hourOK && minuteOK
}

func intervalWords(minute, hour string) (string, bool) {
	hours, step, stepped := strings.Cut(hour, "/")
	window := ""
	if hours != "*" {
		first, last, ranged := strings.Cut(hours, "-")
		from, fromOK := cronNumber(first)
		to, toOK := cronNumber(last)
		if !ranged || !fromOK || !toOK {
			return "", false
		}
		window = fmt.Sprintf(", %02d:00 to %02d:59", from, to)
	}
	if at, ok := cronNumber(minute); ok {
		n := 1
		if stepped {
			if n, ok = cronNumber(step); !ok || window == "" && !divides(n, 24) {
				return "", false
			}
		}
		return fmt.Sprintf("Every %s at :%02d%s", counted(n, "hour"), at, window), true
	}
	n := 1
	if minute != "*" {
		each, ok := strings.CutPrefix(minute, "*/")
		if !ok {
			return "", false
		}
		if n, ok = cronNumber(each); !ok || !divides(n, 60) {
			return "", false
		}
	}
	return "Every " + counted(n, "minute") + window, !stepped
}

func divides(n, whole int) bool { return n > 0 && whole%n == 0 }

func counted(n int, unit string) string {
	if n == 1 {
		return unit
	}
	return fmt.Sprintf("%d %ss", n, unit)
}

func weekDayWords(field string) (string, bool) {
	if field == "*" {
		return "", true
	}
	var days []time.Weekday
	for part := range strings.SplitSeq(field, ",") {
		first, last, ranged := strings.Cut(part, "-")
		from, ok := weekDay(first)
		to := from
		if ok && ranged {
			to, ok = weekDay(last)
		}
		if !ok {
			return "", false
		}
		for day := from; day <= to; day++ {
			days = append(days, day)
		}
	}
	slices.SortFunc(days, func(a, b time.Weekday) int { return int((a+6)%7) - int((b+6)%7) })
	days = slices.Compact(days)
	switch {
	case len(days) == 7:
		return "", true
	case slices.Equal(days, []time.Weekday{time.Monday, time.Tuesday, time.Wednesday, time.Thursday, time.Friday}):
		return "Weekdays", true
	case slices.Equal(days, []time.Weekday{time.Saturday, time.Sunday}):
		return "Weekends", true
	}
	names := make([]string, len(days))
	for i, day := range days {
		names[i] = day.String() + "s"
	}
	if len(names) == 1 {
		return names[0], true
	}
	return strings.Join(names[:len(names)-1], ", ") + " and " + names[len(names)-1], true
}

func weekDay(field string) (time.Weekday, bool) {
	if n, ok := cronNumber(field); ok {
		return time.Weekday(n), n <= 6
	}
	for day := time.Sunday; day <= time.Saturday; day++ {
		if strings.EqualFold(field, day.String()[:3]) {
			return day, true
		}
	}
	return 0, false
}
