package daemon_test

import (
	"fmt"
	"os"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/automation"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAScheduledAutomationFiresOncePerDueInstantWhileEnabled(t *testing.T) {
	startsIn2000(t)
	advancesInStepsOf(t, time.Minute)
	inBubble(t, func(t *testing.T, w *world) {
		cli := w.Client()
		definitions := map[string]int{}
		schedules := map[string]string{
			"minutely-latest": automationScheduleSpec(w, "minutely-latest", "gone", "fresh", "latest"),
			"minutely-skip":   automationScheduleSpec(w, "minutely-skip", "gone", "fresh", "skip"),
			"paused":          automationScheduleSpec(w, "paused", "gone", "fresh", "latest"),
		}
		automationUnreachableFolder(t, w, "gone", func() {
			for name, spec := range schedules {
				definitions[name] = applyAutomation(t, cli, spec).ID
			}
		})
		setAutomationEnabled(t, cli, definitions["paused"], false)

		w.advance(3*time.Minute + 30*time.Second)

		for _, id := range []string{"minutely-latest", "minutely-skip"} {
			runs := automationRuns(t, cli, definitions[id])
			keys := automationOccurrenceKeys(runs)
			due := []string{"scheduled:2000-01-01T00:03:00Z", "scheduled:2000-01-01T00:02:00Z", "scheduled:2000-01-01T00:01:00Z"}
			if len(keys) < 2 || keys[0] != due[0] || !slices.Contains(keys, due[1]) || automationHasDuplicate(keys) ||
				slices.ContainsFunc(keys, func(key string) bool { return !slices.Contains(due, key) }) {
				t.Errorf("%s fired %v, want each due instant of %v at most once, through 00:02 and newest 00:03", id, keys, due)
			}
			var threads []string
			for _, run := range runs {
				threads = append(threads, "seed:"+protocol.Deref(run.SeedID), string("session:"+protocol.Deref(run.SessionID)))
			}
			if slices.Contains(threads, "seed:") || slices.Contains(threads, "session:") || automationHasDuplicate(threads) {
				t.Errorf("%s's fresh runs do not each start their own seed and session: %v", id, threads)
			}
		}
		if paused := automationRuns(t, cli, definitions["paused"]); len(paused) != 0 {
			t.Errorf("the paused automation fired %v, want nothing", automationOccurrenceKeys(paused))
		}
	})
}

func TestAScheduleWithoutRunsPreviewsTheTimesTheSchedulerWouldUse(t *testing.T) {
	startsIn2000(t)
	inBubble(t, func(t *testing.T, w *world) {
		app := w.App()
		preview := func(cron, timeZone string) protocol.AutomationSchedulePreviewResultMessage {
			t.Helper()
			id := cron + " " + timeZone
			return testworld.Request(app, protocol.AutomationSchedulePreviewMessage{Cmd: protocol.CmdAutomationSchedulePreview, Cron: cron, TimeZone: timeZone, RequestID: protocol.Ptr(id)},
				protocol.EventAutomationSchedulePreviewResult, automationAnswer[protocol.AutomationSchedulePreviewResultMessage](id))
		}

		hourly := preview("0 * * * *", "UTC")
		if want := []string{"2000-01-01T01:00:00Z", "2000-01-01T02:00:00Z", "2000-01-01T03:00:00Z", "2000-01-01T04:00:00Z", "2000-01-01T05:00:00Z"}; !hourly.Success || !slices.Equal(hourly.Times, want) {
			t.Errorf("hourly preview = %+v, want %v", hourly, want)
		}
		if zoned := preview("30 9 * * *", "Europe/Stockholm"); !zoned.Success || len(zoned.Times) != 5 || zoned.Times[0] != "2000-01-01T09:30:00+01:00" {
			t.Errorf("zoned preview = %+v, want five times starting at 09:30 Stockholm time", zoned)
		}
		for _, tc := range []struct{ name, cron, timeZone, want string }{
			{"an invalid cron", "99 99 99 99 99", "UTC", "must be a valid cron expression"},
			{"a cron that never occurs", "0 0 31 2 *", "UTC", "never occurs"},
			{"an unknown time zone", "0 * * * *", "Mars/Olympus", "must be an IANA timezone"},
		} {
			refused := preview(tc.cron, tc.timeZone)
			if refused.Success || len(refused.Times) != 0 || !strings.Contains(protocol.Deref(refused.Error), tc.want) {
				t.Errorf("%s previewed as %+v, want an error containing %q", tc.name, refused, tc.want)
			}
		}
	})
}

func TestSavingAnAutomationWithTheSameScheduleKeepsARunThatIsDueAndRunsItOnce(t *testing.T) {
	startsIn2000(t)
	advancesInStepsOf(t, time.Minute)
	t.Setenv("ATTN_AUTOMATION_SCHEDULE_INTERVAL", "5m")
	inBubble(t, func(t *testing.T, w *world) {
		cli, id := w.Client(), 0
		save := func(prompt string) {
			automationUnreachableFolder(t, w, "gone", func() {
				spec := strings.NewReplacer("* * * * *", "3 * * * *", "Tick.", prompt).Replace(automationScheduleSpec(w, "hourly", "gone", "fresh", "latest"))
				if id != 0 {
					spec = automationEditSpec(id, spec)
				}
				id = applyAutomation(t, cli, spec).ID
			})
		}
		save("First.")
		w.advance(4 * time.Minute)
		if early := automationRuns(t, cli, id); len(early) != 0 {
			t.Fatalf("before the tick it ran %v, want its run due and not yet started", automationOccurrenceKeys(early))
		}
		save("Second.")
		w.advance(2 * time.Minute)
		save("Third.")
		w.advance(10 * time.Minute)
		if got, want := automationOccurrenceKeys(automationRuns(t, cli, id)), []string{"scheduled:2000-01-01T00:03:00Z"}; !slices.Equal(got, want) {
			t.Errorf("saved while its run was due and again after it, it ran %v, want %v", got, want)
		}
	})
}

func automationHasDuplicate(values []string) bool {
	seen := map[string]bool{}
	for _, value := range values {
		if seen[value] {
			return true
		}
		seen[value] = true
	}
	return false
}

func TestAfterDowntimeAScheduleCatchesUpOnlyAsItsPolicyAllows(t *testing.T) {
	startsIn2000(t)
	for _, tc := range []struct {
		name     string
		cron     string
		catchUp  string
		downtime time.Duration
		want     []string
	}{
		{"latest fires the newest missed instant once", "0 * * * *", "latest", 2*time.Hour + 33*time.Minute, []string{"scheduled:2000-01-01T02:00:00Z"}},
		{"skip fires nothing long past its instant", "0 * * * *", "skip", 2*time.Hour + 33*time.Minute, nil},
		{"skip fires an instant a minute or two old", "0 * * * *", "skip", time.Hour, []string{"scheduled:2000-01-01T01:00:00Z"}},
		{"skip lets an instant several minutes past its grace go", "0 * * * *", "skip", time.Hour + 7*time.Minute, nil},
		{"a gap of more instants than the cap fires none of them", "@every 1s", "latest", 12 * 24 * time.Hour, nil},
	} {
		t.Run(tc.name, func(t *testing.T) {
			inBubble(t, func(t *testing.T, w *world) {
				automationUnreachableFolder(t, w, "gone", func() {
					applyAutomation(t, w.Client(), fmt.Sprintf(`api_version: attn.dev/automations/v1alpha1
name: Sweep
trigger: {type: scheduled, schedule: {cron: %q, time_zone: UTC}, continuity: fresh, catch_up: %s}
prompt: Sweep.
launch: {driver: claude}
location: {type: directory, path: %q}
`, tc.cron, tc.catchUp, w.Path("gone")))
				})
				back := automation.ScheduledOccurrenceKey(w.now().Add(tc.downtime))
				w.stop()
				w.advance(tc.downtime)
				w.start()
				w.advance(time.Minute)

				missed := slices.DeleteFunc(automationOccurrenceKeys(automationRuns(t, w.Client(), 1)), func(key string) bool { return key > back })
				if !slices.Equal(missed, tc.want) {
					t.Errorf("after %s down the schedule fired %v for the time it was down, want %v", tc.downtime, missed, tc.want)
				}
			})
		})
	}
}

func automationOneTimeSpec(w *world, name, at, catchUp string) string {
	return fmt.Sprintf(`api_version: attn.dev/automations/v1alpha1
name: %s
trigger: {type: scheduled, schedule: {at: %q, time_zone: UTC}, continuity: fresh, catch_up: %s}
prompt: Remind me.
launch: {driver: claude}
location: {type: directory, path: %q}
`, name, at, catchUp, w.Path("gone"))
}

func automationIsListed(t *testing.T, cli *client.Client, id int) bool {
	t.Helper()
	listed, err := cli.AutomationDefinitions()
	if err != nil {
		t.Fatal(err)
	}
	return slices.ContainsFunc(listed.Definitions, func(d protocol.AutomationDefinitionSummary) bool { return d.ID == id })
}

func TestAOneTimeAutomationRunsOnceAtItsTimeAndIsThenGoneWhateverHappened(t *testing.T) {
	startsIn2000(t)
	for _, tc := range []struct {
		name    string
		catchUp string
		between func(t *testing.T, w *world, id int)
		runs    []string
	}{
		{"on, saved less than a minute ahead", "latest", func(*testing.T, *world, int) {}, []string{"scheduled:2000-01-01T00:01:00Z"}},
		{"off at its time", "latest", func(t *testing.T, w *world, id int) { setAutomationEnabled(t, w.Client(), id, false) }, nil},
		{"home down at its time, latest", "latest", func(t *testing.T, w *world, _ int) { w.stop(); w.advance(time.Hour); w.start() }, []string{"scheduled:2000-01-01T00:01:00Z"}},
		{"home down at its time, skip", "skip", func(t *testing.T, w *world, _ int) { w.stop(); w.advance(time.Hour); w.start() }, nil},
	} {
		t.Run(tc.name, func(t *testing.T) {
			inBubble(t, func(t *testing.T, w *world) {
				w.advance(30 * time.Second)
				var saved protocol.AutomationDefinitionSummary
				automationUnreachableFolder(t, w, "gone", func() {
					saved = applyAutomation(t, w.Client(), automationOneTimeSpec(w, "Reminder", "2000-01-01T00:01", tc.catchUp))
				})
				if protocol.Deref(saved.ScheduleAt) != "2000-01-01T00:01" || protocol.Deref(saved.NextRunAt) != "2000-01-01T00:01:00Z" {
					t.Fatalf("saved = %+v, want its one time and that time as its next run", saved)
				}
				tc.between(t, w, saved.ID)

				w.advance(time.Minute)

				if automationIsListed(t, w.Client(), saved.ID) {
					t.Error("the automation is still listed after the tick in which its time had passed")
				}
				w.advance(5 * time.Minute)
				if got := automationOccurrenceKeys(automationRuns(t, w.Client(), saved.ID)); !slices.Equal(got, tc.runs) {
					t.Errorf("it ran %v, want %v", got, tc.runs)
				}
			})
		})
	}
}

func TestAOneTimeAutomationMovedToALaterTimeWaitsForThatTime(t *testing.T) {
	startsIn2000(t)
	inBubble(t, func(t *testing.T, w *world) {
		cli := w.Client()
		w.advance(30 * time.Second)
		id := 0
		automationUnreachableFolder(t, w, "gone", func() {
			id = applyAutomation(t, cli, automationOneTimeSpec(w, "Reminder", "2000-01-01T00:01", "latest")).ID
			applyAutomation(t, cli, automationEditSpec(id, automationOneTimeSpec(w, "Reminder", "2000-01-01T00:04", "latest")))
		})

		w.advance(3 * time.Minute)
		if runs := automationRuns(t, cli, id); len(runs) != 0 || !automationIsListed(t, cli, id) {
			t.Fatalf("before its new time it ran %v, listed=%t; want no run and still listed", automationOccurrenceKeys(runs), automationIsListed(t, cli, id))
		}
		w.advance(time.Minute)
		if got := automationOccurrenceKeys(automationRuns(t, cli, id)); !slices.Equal(got, []string{"scheduled:2000-01-01T00:04:00Z"}) || automationIsListed(t, cli, id) {
			t.Errorf("at its new time it ran %v, listed=%t; want one run and gone", got, automationIsListed(t, cli, id))
		}
	})
}

func TestAOneTimeAutomationStaysListedUntilItsPendingRunIsDelivered(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	if err := os.MkdirAll(w.Path("check"), 0o755); err != nil {
		t.Fatal(err)
	}
	w.SetCodexFolderTrust(w.Path("check"), "trusted")
	at := w.now().UTC().Add(2 * time.Minute).Format("2006-01-02T15:04")
	spec := strings.NewReplacer("driver: claude", "driver: codex", w.Path("gone"), w.Path("check")).Replace(automationOneTimeSpec(w, "Reminder", at, "latest"))
	id := applyAutomation(t, cli, spec).ID
	boot := w.HoldNextBoot()
	w.tickSchedulesUntil("its one run starts", func() bool { return len(automationRuns(t, cli, id)) == 1 })
	boot.Await()
	oneTick := func() bool { return true }

	w.tickSchedulesUntil("a tick after its time", oneTick)
	if runs := automationRuns(t, cli, id); len(runs) != 1 || runs[0].State != "pending" || !automationIsListed(t, cli, id) {
		t.Fatalf("while its run waits for the agent: runs %+v, listed=%t; want one pending run and still listed", runs, automationIsListed(t, cli, id))
	}

	boot.Release()
	if run := awaitOnlyRunSettled(t, w, app); run.State != "delivered" {
		t.Fatalf("the held run settled as %+v, want it delivered", run)
	}
	w.tickSchedulesUntil("the tick after the delivery", oneTick)
	if automationIsListed(t, cli, id) || len(automationRuns(t, cli, id)) != 1 {
		t.Errorf("after the delivery it is listed=%t with runs %+v, want it gone after its one run", automationIsListed(t, cli, id), automationRuns(t, cli, id))
	}
}

func automationUnreachableFolder(t *testing.T, w *world, dir string, apply func()) {
	t.Helper()
	if err := os.MkdirAll(w.Path(dir), 0o755); err != nil {
		t.Fatal(err)
	}
	apply()
	if err := os.Remove(w.Path(dir)); err != nil {
		t.Fatal(err)
	}
}

func automationOccurrenceKeys(runs []protocol.AutomationRunSummary) []string {
	var keys []string
	for _, run := range runs {
		keys = append(keys, protocol.Deref(run.OccurrenceKey))
	}
	return keys
}

func TestEditingAScheduledAutomationKeepsItsSeedAndReplacesItsSessionOnlyForAContractChange(t *testing.T) {
	startsIn2000(t)
	advancesInStepsOf(t, time.Minute)
	inBubble(t, func(t *testing.T, w *world) {
		cli := w.Client()
		definitionID := 0
		edit := func(name, catchUp, dir string) {
			automationUnreachableFolder(t, w, dir, func() {
				spec := automationSingletonSpec(w, name, catchUp, dir)
				if definitionID != 0 {
					spec = automationEditSpec(definitionID, spec)
				}
				definitionID = applyAutomation(t, cli, spec).ID
			})
		}
		edit("Sweep", "latest", "first")
		w.advance(2*time.Minute + 30*time.Second)
		edit("Sweep, renamed", "skip", "first")
		w.advance(2 * time.Minute)
		edit("Sweep, renamed", "skip", "second")
		w.advance(2 * time.Minute)
		edit("Sweep, renamed", "skip", "first")
		w.advance(2 * time.Minute)

		runs := automationRuns(t, cli, 1)
		if got, want := automationOccurrenceKeys(runs), []string{"scheduled:2000-01-01T00:08:00Z", "scheduled:2000-01-01T00:06:00Z", "scheduled:2000-01-01T00:04:00Z", "scheduled:2000-01-01T00:02:00Z"}; !slices.Equal(got, want) {
			t.Fatalf("the automation fired %v, want %v", got, want)
		}
		reverted, moved, renamed, original := runs[0], runs[1], runs[2], runs[3]
		if *renamed.SeedID != *original.SeedID || *renamed.SessionID != *original.SessionID {
			t.Errorf("after a rename the run is on %s/%s, want the thread %s/%s", *renamed.SeedID, *renamed.SessionID, *original.SeedID, *original.SessionID)
		}
		if *moved.SeedID != *original.SeedID || *moved.SessionID == *original.SessionID {
			t.Errorf("after a location change the run is on %s/%s, want a new session continuing seed %s", *moved.SeedID, *moved.SessionID, *original.SeedID)
		}
		if *reverted.SeedID != *original.SeedID || *reverted.SessionID == *original.SessionID || *reverted.SessionID == *moved.SessionID {
			t.Errorf("after moving back to the first location the run is on %s/%s, want a third session continuing seed %s", *reverted.SeedID, *reverted.SessionID, *original.SeedID)
		}
	})
}

func automationSingletonSpec(w *world, name, catchUp, dir string) string {
	return fmt.Sprintf(`api_version: attn.dev/automations/v1alpha1
name: %s
trigger: {type: scheduled, schedule: {cron: "*/2 * * * *", time_zone: UTC}, continuity: singleton, catch_up: %s}
prompt: Sweep.
launch: {driver: claude}
location: {type: directory, path: %q}
`, name, catchUp, w.Path(dir))
}

func TestAutomationSummariesNameTheNextRunOnlyWhileAScheduleIsEnabled(t *testing.T) {
	startsIn2000(t)
	advancesInStepsOf(t, time.Minute)
	inBubble(t, func(t *testing.T, w *world) {
		cli := w.Client()
		if err := os.MkdirAll(w.Path("check"), 0o755); err != nil {
			t.Fatal(err)
		}
		next := func(name string) string {
			t.Helper()
			result, err := cli.AutomationDefinitions()
			if err != nil {
				t.Fatal(err)
			}
			for _, definition := range result.Definitions {
				if definition.Name == name {
					return protocol.Deref(definition.NextRunAt)
				}
			}
			t.Fatalf("no automation named %s in %+v", name, result.Definitions)
			return ""
		}
		spec := func(name, cron string) string {
			return fmt.Sprintf(`api_version: attn.dev/automations/v1alpha1
name: %s
trigger: {type: scheduled, schedule: {cron: %q, time_zone: UTC}, continuity: fresh, catch_up: latest}
prompt: Check.
launch: {driver: codex}
location: {type: directory, path: %q}
`, name, cron, w.Path("gone"))
		}
		var hourly protocol.AutomationDefinitionSummary
		var interval int
		automationUnreachableFolder(t, w, "gone", func() {
			hourly = applyAutomation(t, cli, spec("hourly", "0 * * * *"))
			interval = applyAutomation(t, cli, spec("interval", "@every 90m")).ID
		})
		if got := protocol.Deref(hourly.NextRunAt); got != "2000-01-01T01:00:00Z" {
			t.Errorf("apply reported next run %q, want 01:00", got)
		}
		manual := applyAutomation(t, cli, manualAutomation(w, "Check locally."))
		if protocol.Deref(manual.LocationType) != "directory" {
			t.Errorf("a manual automation's location type = %q, want directory", protocol.Deref(manual.LocationType))
		}

		w.advance(30 * time.Minute)

		predicted := next("interval")
		if got := next("hourly"); got != "2000-01-01T01:00:00Z" {
			t.Errorf("hourly next run = %q, want 01:00", got)
		}
		w.advance(time.Hour + 2*time.Minute)
		if got := automationOccurrenceKeys(automationRuns(t, cli, interval)); !slices.Equal(got, []string{"scheduled:" + predicted}) {
			t.Errorf("@every fired %v, but its next run read %s an hour earlier", got, predicted)
		}
		if got := next("Manual check"); got != "" {
			t.Errorf("a manual automation has next run %q", got)
		}
		if disabled := setAutomationEnabled(t, cli, hourly.ID, false); disabled.NextRunAt != nil {
			t.Errorf("a disabled schedule has next run %q", *disabled.NextRunAt)
		}
		if got := next("hourly"); got != "" {
			t.Errorf("a disabled schedule lists next run %q", got)
		}
	})
}
