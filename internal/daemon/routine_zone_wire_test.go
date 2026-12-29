package daemon_test

import (
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
)

const (
	stockholm = "Europe/Stockholm"
	newYork   = "America/New_York"
)

// homeIn puts the machine of the daemons the test starts in zone, and returns what moves it to another while they run:
// TZ names a link, as /etc/localtime is one.
func homeIn(t *testing.T, zone string) (move func(zone string)) {
	t.Helper()
	dir := t.TempDir()
	link := filepath.Join(dir, "localtime")
	move = func(zone string) {
		t.Helper()
		next := filepath.Join(dir, "next")
		if err := os.Symlink("/usr/share/zoneinfo/"+zone, next); err != nil {
			t.Fatal(err)
		}
		if err := os.Rename(next, link); err != nil {
			t.Fatal(err)
		}
	}
	move(zone)
	t.Setenv("TZ", ":"+link)
	return move
}

func (r *routineWorld) until(instant string) {
	r.t.Helper()
	at, err := time.Parse(time.RFC3339, instant)
	if err != nil {
		r.t.Fatal(err)
	}
	r.advance(at.Sub(r.now()))
}

func (r *routineWorld) staysQuiet(times int) {
	r.t.Helper()
	for range times {
		r.HeadlessTask().Answer(noWords)
	}
}

func (r *routineWorld) requireRuns(step string, routine int, want ...string) {
	r.t.Helper()
	if len(want) > 0 {
		r.awaitRun(routine, step, func(run protocol.RoutineRun) bool { return run.At == want[0] && run.Outcome != nil })
	}
	var ran []string
	for _, run := range r.routine(routine).Runs {
		ran = append(ran, run.At)
	}
	if !slices.Equal(ran, want) {
		r.t.Fatalf("%s: routine %d ran at %q, want %q, newest first", step, routine, ran, want)
	}
}

func (r *routineWorld) requireNext(step string, routine int, want string) {
	r.t.Helper()
	if next := protocol.Deref(r.routine(routine).NextRunAt); next != want {
		r.t.Fatalf("%s: routine %d runs next at %q, want %q", step, routine, next, want)
	}
}

func TestARoutineFollowsTheHomeToAnotherTimeZoneUnlessItNamesItsOwn(t *testing.T) {
	startsIn2000(t)
	move := homeIn(t, stockholm)
	r := newRoutineWorld(t)
	add := func(name string, args command.RoutineNewArgs) int {
		args.Bot, args.Name, args.Prompt = r.bot.ID, name, "Check."
		return runBot[protocol.Routine](t, r.cli, "routine new", args).ID
	}
	checkIn := add("Check-in", command.RoutineNewArgs{Cron: "30 8 * * *"})
	market := add("Market", command.RoutineNewArgs{Cron: "0 16 * * *", TimeZone: newYork})
	dentist := add("Dentist", command.RoutineNewArgs{At: "2000-01-01T12:00"})

	r.until("2000-01-01T07:31:00Z")
	r.staysQuiet(1)
	r.requireRuns("in Stockholm", checkIn, "2000-01-01T08:30:00+01:00")

	move(newYork)
	r.requireNext("moved west", checkIn, "2000-01-01T08:30:00-05:00")
	r.requireNext("moved west", dentist, "2000-01-01T12:00:00-05:00")
	r.requireNext("moved west", market, "2000-01-01T16:00:00-05:00")
	r.until("2000-01-01T11:01:00Z")
	r.requireRuns("at 12:00 in Stockholm", dentist)
	r.until("2000-01-01T13:31:00Z")
	r.staysQuiet(1)
	r.requireRuns("at 08:30 in New York", checkIn, "2000-01-01T08:30:00-05:00", "2000-01-01T02:30:00-05:00")
	r.until("2000-01-01T17:01:00Z")
	r.staysQuiet(1)
	r.requireRuns("at 12:00 in New York", dentist, "2000-01-01T12:00:00-05:00")
	r.until("2000-01-01T21:01:00Z")
	r.staysQuiet(1)
	r.requireRuns("at 16:00 in New York", market, "2000-01-01T16:00:00-05:00")

	move(stockholm)
	r.requireNext("moved east", checkIn, "2000-01-02T08:30:00+01:00")
	r.requireNext("moved east", market, "2000-01-02T16:00:00-05:00")
	r.until("2000-01-02T07:31:00Z")
	r.staysQuiet(1)
	r.requireRuns("back in Stockholm", checkIn, "2000-01-02T08:30:00+01:00", "2000-01-01T14:30:00+01:00", "2000-01-01T08:30:00+01:00")
	r.until("2000-01-02T21:01:00Z")
	asked := r.HeadlessTask()
	r.report(r.chatOf(market), "Closed higher.")
	asked.Answer("Done.")
	note := r.HeadlessTask()
	note.Answer(noWords)
	if !strings.Contains(asked.Prompt, "22:00 CET") || !strings.Contains(note.Prompt, "22:00") {
		t.Errorf("the run was asked %q and the bot was told %q, want both to say 22:00, the home's clock", asked.Prompt, note.Prompt)
	}
	r.requireRuns("at 16:00 in New York, seen from Stockholm", market, "2000-01-02T22:00:00+01:00", "2000-01-01T22:00:00+01:00")
}

func TestMovingTheHomeEastPastARoutinesTimeMissesThatTime(t *testing.T) {
	startsIn2000(t)
	move := homeIn(t, newYork)
	r := newRoutineWorld(t)
	add := func(name, cron, at, catchUp string) int {
		return runBot[protocol.Routine](t, r.cli, "routine new", command.RoutineNewArgs{Bot: r.bot.ID, Name: name, Prompt: "Check.", Cron: cron, At: at, CatchUp: catchUp}).ID
	}
	caughtUp, skipped := add("Caught up", "30 8 * * *", "", "latest"), add("Skipped", "30 8 * * *", "", "skip")
	once, onceSkipped := add("Once", "", "2000-01-01T08:30", "latest"), add("Once, skipped", "", "2000-01-01T08:30", "skip")

	r.until("2000-01-01T10:00:00Z")
	justMade := add("Just made", "", "2000-01-01T08:30", "latest")
	turnedOn := add("Turned on", "", "2000-01-01T08:30", "latest")
	for _, on := range []bool{false, true} {
		runBot[protocol.Routine](t, r.cli, "routine set", command.RoutineSetArgs{Bot: r.bot.ID, Routine: strconv.Itoa(turnedOn), Enabled: protocol.Ptr(on)})
	}
	move(stockholm)
	r.until("2000-01-01T10:01:00Z")
	r.staysQuiet(4)
	for _, routine := range []int{caughtUp, once, justMade, turnedOn} {
		r.requireRuns("moved from 05:00 to 11:00", routine, "2000-01-01T08:30:00+01:00")
	}
	for _, routine := range []int{skipped, onceSkipped} {
		r.requireRuns("moved from 05:00 to 11:00", routine)
	}
	r.requireNext("after the missed time", caughtUp, "2000-01-02T08:30:00+01:00")
	r.requireNext("after the missed time", skipped, "2000-01-02T08:30:00+01:00")
	r.until("2000-01-01T10:03:00Z")
	for _, routine := range []int{once, onceSkipped, justMade, turnedOn} {
		if left := r.routine(routine); !left.Removed {
			t.Errorf("the one-time routine %+v is still listed after its time", left)
		}
	}
}

func TestMovingTheHomeWestPastARoutinesTimeRunsItOnceMoreUnlessItSkipsMissedRuns(t *testing.T) {
	startsIn2000(t)
	move := homeIn(t, stockholm)
	r := newRoutineWorld(t)
	add := func(name, catchUp string) int {
		return runBot[protocol.Routine](t, r.cli, "routine new", command.RoutineNewArgs{Bot: r.bot.ID, Name: name, Prompt: "Check.", Cron: "30 8 * * *", CatchUp: catchUp}).ID
	}
	caughtUp, skipped := add("Caught up", "latest"), add("Skipped", "skip")
	r.until("2000-01-01T07:31:00Z")
	r.staysQuiet(2)
	r.requireRuns("in Stockholm", caughtUp, "2000-01-01T08:30:00+01:00")
	r.requireRuns("in Stockholm", skipped, "2000-01-01T08:30:00+01:00")

	r.until("2000-01-01T19:00:00Z")
	move(newYork)
	r.until("2000-01-01T19:01:00Z")
	r.staysQuiet(1)
	r.requireRuns("moved to 14:00 in New York", caughtUp, "2000-01-01T08:30:00-05:00", "2000-01-01T02:30:00-05:00")
	r.requireRuns("moved to 14:00 in New York", skipped, "2000-01-01T02:30:00-05:00")
	r.requireNext("moved to 14:00 in New York", caughtUp, "2000-01-02T08:30:00-05:00")
}

func TestARoutinesScheduleSaysItsNamedTimeZoneAndThatItSkipsMissedRuns(t *testing.T) {
	homeIn(t, stockholm)
	r := newRoutineWorld(t)
	made := runBot[protocol.Routine](t, r.cli, "routine new", command.RoutineNewArgs{Bot: r.bot.ID, Name: "Rent check", Prompt: "Check the rent.", Cron: "0 16 * * 1-5", TimeZone: newYork})
	said, asked := []string{made.When}, 0
	set := func(change command.RoutineSetArgs) {
		t.Helper()
		said = append(said, r.set("Rent check", change).When)
	}
	fromPage := func(change protocol.RoutineSetMessage) {
		t.Helper()
		asked++
		change.Cmd, change.RequestID, change.Routine = protocol.CmdRoutineSet, "page-"+strconv.Itoa(asked), made.ID
		if answer := outcomeOf(r.app, change, change.RequestID); answer.Outcome != protocol.CommandOutcomeOk {
			t.Fatalf("the page's change = %+v, want ok", answer)
		}
		said = append(said, r.routine(made.ID).When)
	}
	set(command.RoutineSetArgs{CatchUp: "skip"})
	fromPage(protocol.RoutineSetMessage{Cron: protocol.Ptr("30 8 * * 1-5"), Prompt: protocol.Ptr("Check the rent and the water.")})
	set(command.RoutineSetArgs{TimeZone: protocol.Ptr("")})
	set(command.RoutineSetArgs{TimeZone: protocol.Ptr(stockholm), CatchUp: "latest"})
	fromPage(protocol.RoutineSetMessage{TimeZone: protocol.Ptr("")})
	set(command.RoutineSetArgs{At: "2099-01-05T09:00", TimeZone: protocol.Ptr("UTC")})
	set(command.RoutineSetArgs{Cron: "*/30 * * * *"})
	set(command.RoutineSetArgs{Cron: "5 4 1 6 *", CatchUp: "skip"})

	want := []string{
		"Weekdays at 16:00, New York time",
		"Weekdays at 16:00, New York time · Skip missed runs",
		"Weekdays at 08:30, New York time · Skip missed runs",
		"Weekdays at 08:30 · Skip missed runs",
		"Weekdays at 08:30, Stockholm time",
		"Weekdays at 08:30",
		"Once on Mon, Jan 5, 2099 at 09:00, UTC time",
		"Every 30 minutes, UTC time",
		"Cron 5 4 1 6 *, UTC time · Skip missed runs",
	}
	if !slices.Equal(said, want) {
		t.Errorf("the routine's schedule read %q, want %q", said, want)
	}
	var kept []string
	for _, version := range automationVersions(r.app, made.ID) {
		kept = append(kept, version.When)
	}
	slices.Reverse(kept)
	if !slices.Equal(kept, want) {
		t.Errorf("the versions its change cards compare read %q, want %q", kept, want)
	}
	if cards, _ := routineCards(t, r.app, r.bot, "change"); len(cards) != len(want) {
		t.Errorf("the bot chat has the cards %q, want one for each of the %d changes", cards, len(want))
	}
	r.refused("routine set", command.RoutineSetArgs{Bot: r.bot.ID, Routine: "Rent check", TimeZone: protocol.Ptr("New York")}, "bad_schedule", "IANA")
}
