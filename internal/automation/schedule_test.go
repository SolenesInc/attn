package automation

import (
	"testing"
	"time"
)

func mustLocation(t *testing.T, name string) *time.Location {
	t.Helper()
	loc, err := time.LoadLocation(name)
	if err != nil {
		t.Fatalf("load location %q: %v", name, err)
	}
	return loc
}

func TestScheduleSpringForwardSkipsNonexistentInstant(t *testing.T) {
	loc := mustLocation(t, "America/New_York")
	compiled, err := CompileSchedule(ScheduleSpec{Cron: "30 2 * * *", TimeZone: "America/New_York"})
	if err != nil {
		t.Fatal(err)
	}
	cursor := time.Date(2026, 3, 6, 12, 0, 0, 0, loc)
	now := time.Date(2026, 3, 13, 12, 0, 0, 0, loc)
	instants, ok := compiled.DueInstants(cursor, now, 10)
	if !ok {
		t.Fatal("cap hit unexpectedly")
	}
	wantUTC := []string{
		"2026-03-07T07:30:00Z",
		"2026-03-09T06:30:00Z",
		"2026-03-10T06:30:00Z",
		"2026-03-11T06:30:00Z",
		"2026-03-12T06:30:00Z",
		"2026-03-13T06:30:00Z",
	}
	if len(instants) != len(wantUTC) {
		t.Fatalf("instants=%v, want %d entries", instants, len(wantUTC))
	}
	var prev time.Time
	for i, instant := range instants {
		if got := instant.UTC().Format(time.RFC3339); got != wantUTC[i] {
			t.Fatalf("instant[%d]=%s, want %s", i, got, wantUTC[i])
		}
		if i > 0 && !instant.After(prev) {
			t.Fatalf("instants not strictly increasing at %d: %v", i, instants)
		}
		prev = instant
	}
}

func TestScheduleFallBackVisitsAmbiguousHourTwice(t *testing.T) {
	loc := mustLocation(t, "America/New_York")
	compiled, err := CompileSchedule(ScheduleSpec{Cron: "30 1 * * *", TimeZone: "America/New_York"})
	if err != nil {
		t.Fatal(err)
	}
	cursor := time.Date(2026, 10, 30, 12, 0, 0, 0, loc)
	now := time.Date(2026, 11, 2, 12, 0, 0, 0, loc)
	instants, ok := compiled.DueInstants(cursor, now, 10)
	if !ok {
		t.Fatal("cap hit unexpectedly")
	}
	wantUTC := []string{
		"2026-10-31T05:30:00Z",
		"2026-11-01T05:30:00Z",
		"2026-11-01T06:30:00Z",
		"2026-11-02T06:30:00Z",
	}
	if len(instants) != len(wantUTC) {
		t.Fatalf("instants=%v, want %d entries", instants, len(wantUTC))
	}
	var prev time.Time
	for i, instant := range instants {
		if got := instant.UTC().Format(time.RFC3339); got != wantUTC[i] {
			t.Fatalf("instant[%d]=%s, want %s", i, got, wantUTC[i])
		}
		if i > 0 && !instant.After(prev) {
			t.Fatalf("instants not strictly increasing at %d: %v", i, instants)
		}
		prev = instant
	}
	keyOne := ScheduledOccurrenceKey(instants[1])
	keyTwo := ScheduledOccurrenceKey(instants[2])
	if keyOne == keyTwo {
		t.Fatalf("ambiguous fall-back instants collapsed to one key: %s", keyOne)
	}
	if keyOne != "scheduled:2026-11-01T05:30:00Z" || keyTwo != "scheduled:2026-11-01T06:30:00Z" {
		t.Fatalf("keys = %s, %s", keyOne, keyTwo)
	}
}
