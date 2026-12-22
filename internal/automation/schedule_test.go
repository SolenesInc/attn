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

func TestAOneTimeScheduleIsTheFirstInstantItsZoneShowsThatTime(t *testing.T) {
	for _, tc := range []struct{ at, zone, want string }{
		{"2026-12-23T09:00", "Europe/Stockholm", "2026-12-23T08:00:00Z"},
		{"2026-10-25T02:30", "Europe/Stockholm", "2026-10-25T00:30:00Z"},
		{"2026-11-01T01:30", "America/New_York", "2026-11-01T05:30:00Z"},
		{"2026-04-05T01:45", "Australia/Lord_Howe", "2026-04-04T14:45:00Z"},
		{"2026-03-29T03:00", "Europe/Stockholm", "2026-03-29T01:00:00Z"},
		{"2026-03-29T02:30", "Europe/Stockholm", ""},
		{"2026-10-04T02:15", "Australia/Lord_Howe", ""},
		{"2011-12-30T12:00", "Pacific/Apia", ""},
	} {
		compiled, err := CompileSchedule(ScheduleSpec{At: tc.at, TimeZone: tc.zone})
		if tc.want == "" {
			if err == nil {
				t.Errorf("%s in %s compiled to %v, want it refused: the clock skips it", tc.at, tc.zone, compiled.Upcoming(time.Time{}, 2))
			}
			continue
		}
		if err != nil {
			t.Errorf("%s in %s: %v", tc.at, tc.zone, err)
			continue
		}
		if got := compiled.Upcoming(time.Time{}, 2); len(got) != 1 || got[0].UTC().Format(time.RFC3339) != tc.want {
			t.Errorf("%s in %s is %v, want only %s", tc.at, tc.zone, got, tc.want)
		}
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
