package daemon_test

import (
	"database/sql"
	"fmt"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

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

// chatsTaken are the folders of chats that attn took with its backups, without the known ones.
func chatsTaken(t *testing.T, backups string, known ...string) []string {
	t.Helper()
	taken, err := filepath.Glob(filepath.Join(backups, "chat-sessions-*"))
	if err != nil {
		t.Fatal(err)
	}
	return slices.DeleteFunc(taken, func(path string) bool { return slices.Contains(known, path) })
}

func requireChatIn(t *testing.T, folder, chat string) {
	t.Helper()
	path := filepath.Join(folder, chat+".db")
	db, err := sql.Open("sqlite3", "file:"+path+"?mode=ro")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	var entries int
	if err := db.QueryRow("SELECT count(*) FROM entries").Scan(&entries); err != nil || entries == 0 {
		t.Errorf("the copy of the chat at %s has %d entries (%v), want what was said", path, entries, err)
	}
	assertMode(t, path, 0o600)
}

func TestABackupAfterARestartTakesTheChatsAlongBeforeAnyChatIsOpened(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Codex, "find the flaky test")
	idleRows(t, app, session, 0)
	backups := filepath.Join(w.Dir, "backups")
	w.advance(0)
	earlier := chatsTaken(t, backups)
	removing := w.PauseAt(pausepoint.ChatAgentEnded)
	closeSessions(t, app, session)
	awaitClosed(app, session)
	removing.Await()

	w.stack.Kill()
	w.start()
	w.advance(0)

	taken := chatsTaken(t, backups, earlier...)
	if len(taken) != 1 {
		t.Fatalf("with its chat closed before the restart, the backup at start took the chats as %v, want one folder", taken)
	}
	requireChatIn(t, taken[0], session)
}

func TestABackupTakesTheChatsAlongOnceThereIsOneAndRotatesThemWithTheirTwin(t *testing.T) {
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
	if taken := chatsTaken(t, backups); len(taken) != 0 {
		t.Fatalf("with no chat, the backup at start took chats as %v", taken)
	}

	session := acpChat(t, w, app, fakeagent.Codex, "find the flaky test")
	idleRows(t, app, session, 0)
	// An earlier attn kept every chat in one chat log, and took that along.
	plantBackup(t, backups, "chatlog-19991201-000000.db")
	var older []string
	for day := 1; day <= backupRotationKeep; day++ {
		stamp := fmt.Sprintf("199912%02d-000000.db", day)
		plantBackup(t, backups, "attn-"+stamp)
		folder := filepath.Join(backups, "chat-sessions-"+strings.TrimSuffix(stamp, ".db"))
		plantBackup(t, folder, "a-chat.db")
		older = append(older, folder)
	}
	w.awaitTimer(daemon.BackupTimer)
	w.advance(daemon.BackupInterval)
	testworld.Await(app, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
		return lastBackup(m.Settings).Equal(started.Add(daemon.BackupInterval))
	})

	taken := chatsTaken(t, backups, older...)
	if len(taken) != 1 {
		t.Fatalf("after a chat, the backup took the chats as %v, want one folder", taken)
	}
	if twin := "attn-" + strings.TrimPrefix(filepath.Base(taken[0]), "chat-sessions-") + ".db"; !slices.Contains(backupsNamed(t, backups, "attn-"), twin) {
		t.Errorf("the chats' copy %s has no attn.db backup %s taken with it", taken[0], twin)
	}
	requireChatIn(t, taken[0], session)
	if kept := chatsTaken(t, backups, taken...); !slices.Equal(kept, older[2:]) {
		t.Errorf("the rotation kept the chats %v, want %v: the two pruned with their attn.db backups", kept, older[2:])
	}
	if kept := backupsNamed(t, backups, "chatlog-"); len(kept) != 0 {
		t.Errorf("the rotation kept the chat logs %v, want none, as their attn.db backup is pruned", kept)
	}
}
