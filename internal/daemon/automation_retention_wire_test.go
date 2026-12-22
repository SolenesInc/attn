package daemon_test

import (
	"database/sql"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

func TestRetentionPrunesOnlySettledRunsPastTheKeepCountAndMinimumAge(t *testing.T) {
	startsIn2000(t)
	advancesInStepsOf(t, time.Minute)
	t.Setenv("ATTN_AUTOMATION_RETENTION_KEEP", "1")
	t.Setenv("ATTN_AUTOMATION_RETENTION_MIN_AGE", "3m")
	t.Setenv("ATTN_AUTOMATION_RETENTION_SWEEP_INTERVAL", "2m")
	inBubble(t, func(t *testing.T, w *world) {
		cli := w.Client()
		definitions := map[string]int{}
		automationUnreachableFolder(t, w, "gone", func() {
			for _, id := range []string{"failing", "deleted"} {
				definitions[id] = applyAutomation(t, cli, fmt.Sprintf(`api_version: attn.dev/automations/v1alpha1
name: %s
trigger: {type: manual}
prompt: Check the folder.
launch: {driver: claude}
location: {type: directory, path: %q}
`, id, w.Path("gone"))).ID
			}
		})
		for _, id := range []string{"cancelled", "pending"} {
			definitions[id] = applyAutomation(t, cli, automationReviewSpec(id, "manual", "")).ID
		}
		runs := map[string][]string{}
		record := func(id string, n int) {
			for range n {
				request := fmt.Sprintf("%s-%d", id, len(runs[id]))
				input := ""
				if id == "cancelled" || id == "pending" {
					input = automationReviewInput(len(runs[id])+1, "0123456789abcdef0123456789abcdef01234567")
				}
				_, err := cli.AutomationRun(definitions[id], request, input)
				all := automationRuns(t, cli, definitions[id])
				if len(all) != len(runs[id])+1 {
					t.Fatalf("run request %s left runs %+v (err %v), want one new run", request, all, err)
				}
				for _, run := range all {
					if !slices.Contains(runs[id], run.ID) {
						runs[id] = append(runs[id], run.ID)
					}
				}
				w.advance(time.Second)
			}
		}
		record("failing", 3)
		record("cancelled", 2)
		record("pending", 2)
		record("deleted", 2)
		setAutomationEnabled(t, cli, definitions["cancelled"], false)
		if err := cli.AutomationDelete(definitions["deleted"]); err != nil {
			t.Fatal(err)
		}
		w.advance(2*time.Minute + 20*time.Second)
		record("failing", 2)

		w.advance(100 * time.Second)

		for id, want := range map[string][]string{
			"failing":   {runs["failing"][4], runs["failing"][3]},
			"cancelled": {runs["cancelled"][1]},
			"pending":   {runs["pending"][1], runs["pending"][0]},
			"deleted":   {},
		} {
			if got := automationRunIDs(automationRuns(t, cli, definitions[id])); !slices.Equal(got, want) {
				t.Errorf("%s keeps runs %v, want %v", id, got, want)
			}
		}
	})
}

func TestRetentionKeepsAContinuingThreadsRunsWhilePruningFreshOnes(t *testing.T) {
	startsIn2000(t)
	advancesInStepsOf(t, time.Minute)
	t.Setenv("ATTN_AUTOMATION_RETENTION_KEEP", "0")
	t.Setenv("ATTN_AUTOMATION_RETENTION_MIN_AGE", "0s")
	t.Setenv("ATTN_AUTOMATION_RETENTION_SWEEP_INTERVAL", "5m")
	inBubble(t, func(t *testing.T, w *world) {
		cli := w.Client()
		automationUnreachableFolder(t, w, "gone", func() {
			for _, continuity := range []string{"singleton", "fresh"} {
				applyAutomation(t, cli, fmt.Sprintf(`api_version: attn.dev/automations/v1alpha1
name: %s
trigger: {type: scheduled, schedule: {cron: "*/2 * * * *", time_zone: UTC}, continuity: %s, catch_up: latest}
prompt: Continue the thread.
launch: {driver: claude}
location: {type: directory, path: %q}
`, continuity, continuity, w.Path("gone")))
			}
		})

		w.advance(6*time.Minute + 30*time.Second)

		if got, want := automationOccurrenceKeys(automationRuns(t, cli, 2)), []string{"scheduled:2000-01-01T00:06:00Z"}; !slices.Equal(got, want) {
			t.Errorf("the fresh automation keeps %v after the sweep, want only the run since %v", got, want)
		}
		thread := automationRuns(t, cli, 1)
		if got, want := automationOccurrenceKeys(thread), []string{"scheduled:2000-01-01T00:06:00Z", "scheduled:2000-01-01T00:04:00Z", "scheduled:2000-01-01T00:02:00Z"}; !slices.Equal(got, want) {
			t.Fatalf("the continuing thread keeps %v after the sweep, want every run %v", got, want)
		}
		for _, run := range thread[:2] {
			if *run.SeedID != *thread[2].SeedID || *run.SessionID != *thread[2].SessionID {
				t.Errorf("run %s = %+v, want it on its origin's seed and session", protocol.Deref(run.OccurrenceKey), run)
			}
		}
	})
}

func TestRetentionRemovesFinishedCleanCheckoutsAndKeepsDirtyAndLiveOnes(t *testing.T) {
	t.Setenv("ATTN_AUTOMATION_RETENTION_KEEP", "0")
	t.Setenv("ATTN_AUTOMATION_RETENTION_MIN_AGE", "0s")
	t.Setenv("ATTN_AUTOMATION_RETENTION_SWEEP_INTERVAL", "1m")
	r := newAutomationReviewWorld(t)
	applyAutomation(t, r.cli, automationReviewSpec("manual-review", "manual", automationReviewOverride(r.clone)))
	checkouts := map[string]protocol.AutomationRunSummary{}
	for i, name := range []string{"clean", "dirty", "live"} {
		run, err := r.cli.AutomationRun(2, name, automationReviewInput(51+i, r.head))
		if err != nil {
			t.Fatal(err)
		}
		checkouts[name] = *run
		r.w.Launched(string(protocol.Deref(run.SessionID)))
	}
	for _, name := range []string{"clean", "dirty"} {
		if err := r.cli.Unregister(protocol.Deref(checkouts[name].SessionID)); err != nil {
			t.Fatal(err)
		}
	}
	worktree := func(name string) string {
		return filepath.Join(r.w.Dir, "automation", "worktrees", string(protocol.Deref(checkouts[name].SessionID)), "shop")
	}
	input := func(name string) string {
		return filepath.Join(r.w.Dir, "automation", "occurrences", checkouts[name].ID+".json")
	}
	if err := os.WriteFile(filepath.Join(worktree("dirty"), "notes.txt"), []byte("unsaved review notes\n"), 0o644); err != nil {
		t.Fatal(err)
	}

	r.w.tickSchedulesUntil("the sweep prunes the clean run", func() bool {
		return automationRunState(automationRuns(t, r.cli, 2), checkouts["clean"].ID) == ""
	})

	runs := automationRuns(t, r.cli, 2)
	for name, kept := range map[string]bool{"clean": false, "dirty": true, "live": true} {
		if got := automationRunState(runs, checkouts[name].ID) != ""; got != kept {
			t.Errorf("after the sweep the %s run exists=%t, want %t", name, got, kept)
		}
		if _, err := os.Stat(worktree(name)); (err == nil) != kept {
			t.Errorf("after the sweep the %s checkout exists=%t, want %t", name, err == nil, kept)
		}
		if _, err := os.Stat(input(name)); (err == nil) != kept {
			t.Errorf("after the sweep the %s occurrence input exists=%t, want %t", name, err == nil, kept)
		}
	}
	if _, err := os.Stat(filepath.Join(worktree("dirty"), "notes.txt")); err != nil {
		t.Errorf("the sweep lost the dirty checkout's notes: %v", err)
	}
}

func TestARemovedAutomationLeavesNothingBehindAfterFourteenDays(t *testing.T) {
	startsIn2000(t)
	advancesInStepsOf(t, time.Minute)
	inBubble(t, func(t *testing.T, w *world) {
		cli := w.Client()
		if err := os.MkdirAll(w.Path("check"), 0o755); err != nil {
			t.Fatal(err)
		}
		ran := 0
		automationUnreachableFolder(t, w, "gone", func() {
			ran = applyAutomation(t, cli, automationScheduleSpec(w, "ran", "gone", "singleton", "latest")).ID
		})
		neverRan := applyAutomation(t, cli, manualAutomation(w, "Never run.")).ID
		kept := applyAutomation(t, cli, manualAutomation(w, "Kept.")).ID
		w.advance(3 * time.Minute)
		if len(automationRuns(t, cli, ran)) == 0 {
			t.Fatal("the scheduled automation has not run")
		}
		for _, id := range []int{ran, neverRan} {
			if err := cli.AutomationDelete(id); err != nil {
				t.Fatal(err)
			}
		}
		rows := func(id int) map[string]int {
			t.Helper()
			db, err := sql.Open("sqlite3", "file:"+filepath.Join(w.Dir, "home.db")+"?mode=ro")
			if err != nil {
				t.Fatal(err)
			}
			defer db.Close()
			counts := map[string]int{}
			for table, column := range map[string]string{"automation_definitions": "id", "automation_runs": "definition_id", "automation_definition_versions": "definition_id"} {
				count := 0
				if err := db.QueryRow("SELECT COUNT(*) FROM "+table+" WHERE "+column+" = ?", id).Scan(&count); err != nil {
					t.Fatal(err)
				}
				counts[table] = count
			}
			return counts
		}
		sleepThenSweep := func(down time.Duration) {
			w.stop()
			w.elapse(down)
			w.start()
			cli = w.Client()
			w.advance(time.Hour + time.Minute)
		}

		sleepThenSweep(13*24*time.Hour - 2*time.Hour)
		for id, wantRuns := range map[int]bool{ran: true, neverRan: false} {
			left := rows(id)
			t.Logf("automation %d the day before: %v", id, left)
			if left["automation_definitions"] != 1 || left["automation_definition_versions"] != 2 || (left["automation_runs"] > 0) != wantRuns {
				t.Errorf("13 days after its removal automation %d keeps %v, want its row, two versions, runs=%t", id, left, wantRuns)
			}
		}

		sleepThenSweep(24 * time.Hour)
		for _, id := range []int{ran, neverRan} {
			left := rows(id)
			t.Logf("automation %d after 14 days: %v", id, left)
			if left["automation_definitions"]+left["automation_definition_versions"]+left["automation_runs"] != 0 {
				t.Errorf("14 days after its removal automation %d still keeps %v, want nothing", id, left)
			}
			if _, err := cli.AutomationRevert(id); err == nil || !strings.Contains(err.Error(), "not found") {
				t.Errorf("reverting purged automation %d = %v, want it not found", id, err)
			}
		}
		if !automationIsListed(t, cli, kept) {
			t.Error("the sweep took an automation nobody removed")
		}
	})
}

func automationRunIDs(runs []protocol.AutomationRunSummary) []string {
	ids := make([]string, 0, len(runs))
	for _, run := range runs {
		ids = append(ids, run.ID)
	}
	return ids
}
