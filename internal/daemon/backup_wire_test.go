package daemon_test

import (
	"context"
	"database/sql"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestBackupsTakenWithinOneSecondKeepTheLaterStateThroughRotation(t *testing.T) {
	startsIn2000(t)
	var backups string
	var earlier []string
	preparedBackupUpgrade(t, func(dir string) {
		backups = filepath.Join(dir, "backups")
		earlier = append(earlier, plantBackup(t, backups, "attn-20000101-000000.db"))
		for n := 2; n <= backupRotationKeep; n++ {
			earlier = append(earlier, plantBackup(t, backups, fmt.Sprintf("attn-20000101-000000-%d.db", n)))
		}
	}, func(t *testing.T, w *world) {
		takenSince := func(known ...string) []string {
			return slices.DeleteFunc(backupsNamed(t, backups, "attn-2000"), func(name string) bool {
				return slices.Contains(earlier, name) || slices.Contains(known, name)
			})
		}
		w.advance(0)
		first := takenSince()
		if len(first) != 1 {
			t.Fatalf("after starting within the second that already holds %d backups, the daemon has taken %v, want one", len(earlier), first)
		}

		setSetting(t, w.App(), "theme", "light")
		w.restart()
		w.advance(0)

		later := takenSince(first[0])
		if len(later) != 1 {
			t.Fatalf("after a restart within the same second, the backups are %v, want the one taken after the restart beside %s", backupsNamed(t, backups, "attn-2000"), first[0])
		}
		if kept := backupsNamed(t, backups, "attn-2000"); len(kept) != backupRotationKeep || !slices.Contains(kept, first[0]) {
			t.Errorf("the rotation kept %v, want %d backups including %s", kept, backupRotationKeep, first[0])
		}
		if got := backedUpSetting(t, filepath.Join(backups, first[0]), "theme"); got != "" {
			t.Errorf("the backup taken at the first start holds theme %q, want the state from before the change", got)
		}
		if got := backedUpSetting(t, filepath.Join(backups, later[0]), "theme"); got != "light" {
			t.Errorf("the backup taken after the restart holds theme %q, want the changed value", got)
		}
	})
}

func backedUpSetting(t *testing.T, path, key string) string {
	t.Helper()
	db, err := sql.Open("sqlite3", "file:"+path+"?mode=ro")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	var value string
	if err := db.QueryRow(`SELECT value FROM settings WHERE key = ?`, key).Scan(&value); err != nil && err != sql.ErrNoRows {
		t.Fatalf("read %s from the backup %s: %v", key, path, err)
	}
	return value
}

func TestReadsKeepWorkingAfterABackupWhileTheDatabaseRefusesWrites(t *testing.T) {
	points := []string{pausepoint.DatabaseBackupStarting, pausepoint.DatabaseBackupCopied}
	inWorldHeldAt(t, points, func(t *testing.T, w *world, held map[string]*testworld.Pause) {
		cli := w.Client()
		starting, copied := held[pausepoint.DatabaseBackupStarting], held[pausepoint.DatabaseBackupCopied]
		starting.Await()
		starting.Release()
		copied.Await()

		restore := w.RefuseDatabaseCommits()
		defer restore()
		if _, err := cli.AutomationDefinitions(); err != nil {
			t.Fatalf("listing automations after a backup while the database refuses writes: %v, want the list", err)
		}
		restore()
		copied.Release()
	})
}

func TestTheDaemonBacksUpEveryIntervalAndTheAppsSettingsShowIt(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	lastBackup := func(settings map[string]any) time.Time {
		shown, _ := settings["db.last_backup_at"].(string)
		at, _ := time.Parse(time.RFC3339, shown)
		return at
	}
	started := lastBackup(app.Initial.Settings)
	if started.IsZero() {
		started = lastBackup(testworld.Await(app, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
			return !lastBackup(m.Settings).IsZero()
		}).Settings)
	}
	w.awaitTimer(daemon.BackupTimer)
	w.advance(daemon.BackupInterval)
	testworld.Await(app, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
		return lastBackup(m.Settings).Equal(started.Add(daemon.BackupInterval))
	})
}

func TestABackupAfterARestartTakesTheChatLogAlongBeforeAnyChatIsOpened(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Codex, "find the flaky test")
	idleRows(t, app, session, 0)
	backups := filepath.Join(w.Dir, "backups")
	w.advance(0)
	earlier := backupsNamed(t, backups, "chatlog-")
	removing := w.PauseAt(pausepoint.ChatAgentEnded)
	closeSessions(t, app, session)
	awaitClosed(app, session)
	removing.Await()

	w.stack.Kill()
	w.start()
	w.advance(0)

	taken := slices.DeleteFunc(backupsNamed(t, backups, "chatlog-"), func(name string) bool { return slices.Contains(earlier, name) })
	if len(taken) != 1 {
		t.Fatalf("with its chat closed before the restart, the backup at start took the chat log as %v, want one copy", taken)
	}
	copied, err := chatlog.Open(filepath.Join(backups, taken[0]))
	if err != nil {
		t.Fatal(err)
	}
	defer copied.Close()
	if head, err := copied.Chat(session).Head(context.Background()); err != nil || head.Position == 0 {
		t.Errorf("the chat log's copy holds the closed chat at %+v (%v), want its commits", head, err)
	}
}

func TestABackupTakesTheChatLogAlongOnceAChatHasOpenedItAndRotatesItWithItsTwin(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	backups := filepath.Join(w.Dir, "backups")
	lastBackup := func(settings map[string]any) time.Time {
		shown, _ := settings["db.last_backup_at"].(string)
		at, _ := time.Parse(time.RFC3339, shown)
		return at
	}
	started := lastBackup(app.Initial.Settings)
	if started.IsZero() {
		started = lastBackup(testworld.Await(app, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
			return !lastBackup(m.Settings).IsZero()
		}).Settings)
	}
	if taken := backupsNamed(t, backups, "chatlog-"); len(taken) != 0 {
		t.Fatalf("with no chat, the backup at start took the chat log as %v", taken)
	}
	if _, err := os.Stat(filepath.Join(w.Dir, chatlog.FileName)); !os.IsNotExist(err) {
		t.Fatalf("with no chat, the backup at start made %s (stat: %v)", chatlog.FileName, err)
	}

	session := acpChat(t, w, app, fakeagent.Codex, "find the flaky test")
	idleRows(t, app, session, 0)
	var older []string
	for day := 1; day <= backupRotationKeep; day++ {
		stamp := fmt.Sprintf("199912%02d-000000.db", day)
		plantBackup(t, backups, "attn-"+stamp)
		older = append(older, plantBackup(t, backups, "chatlog-"+stamp))
	}
	w.awaitTimer(daemon.BackupTimer)
	w.advance(daemon.BackupInterval)
	testworld.Await(app, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
		return lastBackup(m.Settings).Equal(started.Add(daemon.BackupInterval))
	})

	taken := slices.DeleteFunc(backupsNamed(t, backups, "chatlog-"), func(name string) bool { return strings.HasPrefix(name, "chatlog-1999") })
	if len(taken) != 1 {
		t.Fatalf("after a chat, the backup took the chat log as %v, want one copy", taken)
	}
	if twin := "attn-" + strings.TrimPrefix(taken[0], "chatlog-"); !slices.Contains(backupsNamed(t, backups, "attn-"), twin) {
		t.Errorf("the chat log's copy %s has no attn.db backup %s taken with it", taken[0], twin)
	}
	assertMode(t, filepath.Join(backups, taken[0]), 0o600)
	copied, err := chatlog.Open(filepath.Join(backups, taken[0]))
	if err != nil {
		t.Fatal(err)
	}
	defer copied.Close()
	if head, err := copied.Chat(session).Head(context.Background()); err != nil || head.Position == 0 {
		t.Errorf("the chat log's copy holds the chat at %+v (%v), want its commits", head, err)
	}
	if kept := backupsNamed(t, backups, "chatlog-1999"); !slices.Equal(kept, older[2:]) {
		t.Errorf("the rotation kept the chat log copies %v, want %v: the two pruned with their attn.db backups", kept, older[2:])
	}
}
