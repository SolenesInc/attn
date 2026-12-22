package daemon_test

import (
	"database/sql"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
)

func revertAutomation(t *testing.T, cli *client.Client, id int) (removed bool) {
	t.Helper()
	result, err := cli.AutomationRevert(id)
	if err != nil {
		t.Fatalf("revert %d: %v", id, err)
	}
	if result.ID != id || result.Removed == (result.Definition != nil) {
		t.Fatalf("revert %d answered %+v, want either the automation or its removal", id, result)
	}
	return result.Removed
}

func TestRevertUndoesTheNewestChangeToAnAutomationARemovalIncluded(t *testing.T) {
	w := newWorld(t)
	cli := w.Client()
	if err := os.MkdirAll(w.Path("check"), 0o755); err != nil {
		t.Fatal(err)
	}
	prompt := func(id int) string {
		t.Helper()
		shown, err := cli.AutomationDefinition(id)
		if err != nil {
			t.Fatal(err)
		}
		for _, line := range strings.Split(shown.SpecYaml, "\n") {
			if value, ok := strings.CutPrefix(line, "prompt: "); ok {
				return value
			}
		}
		t.Fatalf("no prompt in %s", shown.SpecYaml)
		return ""
	}
	id := applyAutomation(t, cli, manualAutomation(w, "First.")).ID
	second := automationEditSpec(id, manualAutomation(w, "Second."))
	applyAutomation(t, cli, second)
	setAutomationEnabled(t, cli, id, false)
	applyAutomation(t, cli, second)

	for _, want := range []string{"First.", "Second.", "First."} {
		if revertAutomation(t, cli, id); prompt(id) != want {
			t.Fatalf("after a revert the prompt is %q, want %q", prompt(id), want)
		}
	}

	if err := cli.AutomationDelete(id); err != nil {
		t.Fatal(err)
	}
	if removed := revertAutomation(t, cli, id); removed || !automationIsListed(t, cli, id) || prompt(id) != "First." {
		t.Fatalf("reverting a removal: removed=%t listed=%t, want it back as it was", removed, automationIsListed(t, cli, id))
	}
	if removed := revertAutomation(t, cli, id); !removed || automationIsListed(t, cli, id) {
		t.Fatalf("reverting the return: removed=%t listed=%t, want it removed again", removed, automationIsListed(t, cli, id))
	}

	fresh := applyAutomation(t, cli, manualAutomation(w, "Only.")).ID
	if removed := revertAutomation(t, cli, fresh); !removed || automationIsListed(t, cli, fresh) {
		t.Fatalf("reverting the change that made it: removed=%t listed=%t, want it removed", removed, automationIsListed(t, cli, fresh))
	}
	if removed := revertAutomation(t, cli, fresh); removed || prompt(fresh) != "Only." {
		t.Fatalf("reverting that removal: removed=%t, want it back", removed)
	}
	if _, err := cli.AutomationRevert(999); err == nil || !strings.Contains(err.Error(), "not found") {
		t.Errorf("reverting an unknown automation = %v, want it not found", err)
	}
}

func TestRevertRefusesAOneTimeScheduleWhoseTimeHasPassed(t *testing.T) {
	inProcess(t, needsTrace)
	inBubble(t, func(t *testing.T, w *world) {
		cli := w.Client()
		if err := os.MkdirAll(w.Path("gone"), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.MkdirAll(w.Path("check"), 0o755); err != nil {
			t.Fatal(err)
		}
		id := applyAutomation(t, cli, automationOneTimeSpec(w, "Reminder", "2000-01-01T00:02", "latest")).ID
		applyAutomation(t, cli, automationEditSpec(id, manualAutomation(w, "By hand.")))
		w.advance(3 * time.Minute)

		_, err := cli.AutomationRevert(id)
		if err == nil || !strings.Contains(err.Error(), "2000-01-01T00:02 has passed. It is now Sat 1 Jan 2000 00:03 UTC. Give a time that is still to come.") {
			t.Errorf("reverting to a passed time = %v, want it refused naming the time and now", err)
		}
		if shown, err := cli.AutomationDefinition(id); err != nil || !strings.Contains(shown.SpecYaml, "By hand.") {
			t.Errorf("after the refusal it reads %+v (%v), want it unchanged", shown, err)
		}
	})
}

func TestAScheduleBroughtBackStartsNoRunForATimeThatPassedWhileItWasRemoved(t *testing.T) {
	inProcess(t, needsTrace)
	inBubble(t, func(t *testing.T, w *world) {
		cli := w.Client()
		id := 0
		automationUnreachableFolder(t, w, "check", func() {
			id = applyAutomation(t, cli, strings.Replace(manualAutomation(w, "Hourly."), "{type: manual}",
				"{type: scheduled, schedule: {cron: '0 * * * *', time_zone: UTC}, continuity: fresh, catch_up: latest}", 1)).ID
		})
		w.advance(time.Minute)
		if err := cli.AutomationDelete(id); err != nil {
			t.Fatal(err)
		}
		w.advance(90 * time.Minute)
		automationUnreachableFolder(t, w, "check", func() { revertAutomation(t, cli, id) })

		w.advance(5 * time.Minute)
		if runs := automationRuns(t, cli, id); len(runs) != 0 {
			t.Fatalf("brought back at 01:31 it ran %v, want nothing before 02:00", automationOccurrenceKeys(runs))
		}
		w.advance(25 * time.Minute)
		if got := automationOccurrenceKeys(automationRuns(t, cli, id)); !slices.Equal(got, []string{"scheduled:2000-01-01T02:00:00Z"}) {
			t.Errorf("after 02:00 it ran %v, want that hour's run", got)
		}
	})
}

func TestAnAutomationFromBeforeVersionsRevertsOnlyAfterItsFirstChange(t *testing.T) {
	w := newWorld(t)
	if err := os.MkdirAll(w.Path("check"), 0o755); err != nil {
		t.Fatal(err)
	}
	id := applyAutomation(t, w.Client(), manualAutomation(w, "Old.")).ID
	w.stop()
	db, err := sql.Open("sqlite3", filepath.Join(w.Dir, "home.db"))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec("DELETE FROM automation_definition_versions"); err != nil {
		t.Fatal(err)
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}
	w.start()
	cli := w.Client()

	if _, err := cli.AutomationRevert(id); err == nil || !strings.Contains(err.Error(), "no kept version") {
		t.Fatalf("reverting an automation unchanged since before versions = %v, want it refused", err)
	}
	applyAutomation(t, cli, automationEditSpec(id, manualAutomation(w, "New.")))
	revertAutomation(t, cli, id)
	if shown, err := cli.AutomationDefinition(id); err != nil || !strings.Contains(shown.SpecYaml, "Old.") {
		t.Errorf("after a change and a revert it reads %+v (%v), want the definition from before versions", shown, err)
	}
}
