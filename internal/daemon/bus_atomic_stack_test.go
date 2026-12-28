package daemon_test

import (
	"database/sql"
	"encoding/json"
	"path/filepath"
	"slices"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/analytics"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/faultpoint"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestASettingCommittedBeforeACrashStillReachesDurableConsumersOnRestart(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	s.Start()
	setAnalyticsEnabled(s.App(), "true")
	s.Stop()

	announce := s.PauseAt(pausepoint.BusAnnounce)
	s.Start()
	app := s.App()
	app.Send(protocol.SetSettingMessage{
		Cmd:       protocol.CmdSetSetting,
		Key:       "theme",
		Value:     "light",
		RequestID: protocol.Ptr("crash-setting"),
	})
	announce.Await()
	s.Kill()
	announce.Release()

	handled := s.PassesOf(pausepoint.BusEventHandled)
	s.Start()
	app = s.App()
	if got := app.Initial.Settings["theme"]; got != "light" {
		t.Fatalf("after restart theme = %v, want light", got)
	}

	mirroredTheme := func() bool {
		page := listAnalyticsRecords(app, protocol.ListAnalyticsRecordsMessage{Limit: 1000})
		for _, row := range page.Records {
			var record analytics.Record
			if err := json.Unmarshal([]byte(row.Record), &record); err != nil {
				t.Fatalf("outbox row %d is not a record: %v", row.ID, err)
			}
			if record.Name == "setting.changed" && record.Subject == "theme" {
				return true
			}
		}
		return false
	}
	for !mirroredTheme() {
		select {
		case <-handled:
		case <-time.After(fakeagent.HangGuard):
			t.Fatalf("analytics-mirror did not record theme setting.changed after restart within %s (status=%+v)", fakeagent.HangGuard, busStatus(t, app))
		}
	}
}

func TestAChangeInTheMachinesDatabaseCutOffByACrashReachesTheLogOnceWithItsFact(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	s.Start()
	repo := newRepo(t, "shop")
	logged := func(fact, subject string) int {
		t.Helper()
		db, err := sql.Open("sqlite3", "file:"+filepath.Join(s.Dir, "home.db")+"?mode=ro")
		if err != nil {
			t.Fatal(err)
		}
		defer db.Close()
		var count int
		if err := db.QueryRow(`SELECT count(*) FROM bus_events WHERE name = ? AND subject = ?`, fact, subject).Scan(&count); err != nil {
			t.Fatal(err)
		}
		return count
	}
	for _, point := range []string{pausepoint.FactsWaiting, pausepoint.FactsCarried} {
		shortcut, branch := "cmd+shift+"+point, "feat-"+point
		path := repo + "--" + branch
		for _, change := range []struct {
			fact, subject string
			send          func(app *testworld.Peer)
			saved         func(app *testworld.Peer) bool
		}{
			{
				fact: "setting.changed", subject: "capture.shortcut",
				send: func(app *testworld.Peer) {
					app.Send(protocol.SetSettingMessage{Cmd: protocol.CmdSetSetting, Key: "capture.shortcut", Value: shortcut, RequestID: protocol.Ptr(point)})
				},
				saved: func(app *testworld.Peer) bool { return app.Initial.Settings["capture.shortcut"] == shortcut },
			},
			{
				fact: "worktree.created", subject: path,
				send: func(app *testworld.Peer) {
					app.Send(protocol.CreateWorktreeMessage{Cmd: protocol.CmdCreateWorktree, MainRepo: repo, Branch: branch, Path: protocol.Ptr(path)})
				},
				saved: func(app *testworld.Peer) bool {
					return slices.Contains(worktreeCreatePaths(listWorktrees(app, repo).Worktrees), path)
				},
			},
		} {
			before := logged(change.fact, change.subject)
			s.Stop()
			s.StartCrashingAt(point)
			change.send(s.App())
			s.AwaitCrash()
			s.Start()
			if !change.saved(s.App()) {
				t.Errorf("%s: the change behind %s is gone after the restart", point, change.fact)
			}
			if gained := logged(change.fact, change.subject) - before; gained != 1 {
				t.Errorf("%s: the log gained %d facts %s of %s across the crash, want 1", point, gained, change.fact, change.subject)
			}
		}
	}
}

// The first wait of a bus consumer that failed: RETRY_BASE in rust/attn-rt/src/bus.rs.
const busRetryBase = time.Second

func TestAMachineSettingIsSavedWhileTheLogRefusesItsFactWhichFollowsInOrder(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	s.Start()
	app := s.App()
	setAnalyticsEnabled(app, "true")
	s.Stop()
	handled := s.PassesOf(pausepoint.BusEventHandled)
	s.Start()
	app = s.App()

	lift := s.Refuse(faultpoint.DatabaseCommits)
	setSetting(t, app, "capture.shortcut", "cmd+shift+k")
	setSetting(t, app, "editor_in_terminal_enabled", "true")
	lift()
	s.Advance(busRetryBase)
	setSetting(t, app, "worktree_sweep_dirty_enabled", "true")

	want := []string{"capture.shortcut", "editor_in_terminal_enabled", "worktree_sweep_dirty_enabled"}
	mirrored := func() []string {
		var subjects []string
		for _, row := range listAnalyticsRecords(app, protocol.ListAnalyticsRecordsMessage{Limit: 1000}).Records {
			var record analytics.Record
			if err := json.Unmarshal([]byte(row.Record), &record); err != nil {
				t.Fatalf("outbox row %d is not a record: %v", row.ID, err)
			}
			if record.Name == "setting.changed" && slices.Contains(want, record.Subject) {
				subjects = append(subjects, record.Subject)
			}
		}
		return subjects
	}
	for len(mirrored()) < len(want) {
		select {
		case <-handled:
		case <-time.After(fakeagent.HangGuard):
			t.Fatalf("the consumer heard only %v within %s", mirrored(), fakeagent.HangGuard)
		}
	}
	got := mirrored()
	slices.Reverse(got)
	if !slices.Equal(got, want) {
		t.Errorf("the consumer heard %v, want %v", got, want)
	}
}
