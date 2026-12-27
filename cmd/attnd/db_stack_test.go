package main_test

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/testworld"
)

func TestARunningDaemonHoldsSQLitesLockOnItsDatabases(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	s.Start()
	requireStdout(t, s.Attn("settings", "set", "theme", "light"), "light")

	for _, database := range []string{"home.db", "machine.db"} {
		if holder := programHolding(t, filepath.Join(s.Dir, database)); holder != s.DaemonPID() {
			t.Errorf("another program that closes %s takes itself for its last user and deletes the journal the daemon writes to", database)
		}
	}
}

// sqliteSharedBytes are the bytes of a database that every program with it open locks for reading.
var sqliteSharedBytes = syscall.Flock_t{Type: syscall.F_WRLCK, Start: 0x40000002, Len: 510}

func programHolding(t *testing.T, path string) int {
	t.Helper()
	database, err := os.OpenFile(path, os.O_RDWR, 0)
	if err != nil {
		t.Fatal(err)
	}
	defer database.Close()
	lock := sqliteSharedBytes
	if err := syscall.FcntlFlock(database.Fd(), syscall.F_GETLK, &lock); err != nil {
		t.Fatal(err)
	}
	if lock.Type == syscall.F_UNLCK {
		return 0
	}
	return int(lock.Pid)
}

func writeRestoreFile(t *testing.T, path, content string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(content), 0o644); err != nil {
		t.Fatal(err)
	}
}

func readRestoreFile(t *testing.T, path string) string {
	t.Helper()
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatalf("read %s: %v", path, err)
	}
	return string(data)
}

func assertNoRestoreFile(t *testing.T, paths ...string) {
	t.Helper()
	for _, path := range paths {
		if _, err := os.Stat(path); !os.IsNotExist(err) {
			t.Errorf("%s should not exist (stat: %v)", path, err)
		}
	}
}

func restoredLines(t *testing.T, r testworld.Result) (from, preserved string) {
	t.Helper()
	if r.Code != 0 {
		t.Fatalf("attn db restore exited %d: %s", r.Code, r.Stderr)
	}
	for _, line := range strings.Split(r.Stdout, "\n") {
		if rest, ok := strings.CutPrefix(line, "restored home.db from: "); ok {
			from = rest
		}
		if rest, ok := strings.CutPrefix(line, "previous home.db preserved as: "); ok {
			preserved = rest
		}
	}
	if from == "" {
		t.Fatalf("attn db restore did not say what it restored from:\n%s", r.Stdout)
	}
	return from, preserved
}

func TestACrashDuringABackupLeavesNothingForDBRestoreToPick(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	backups := filepath.Join(s.Dir, "backups")
	backupsTaken := func() []string {
		t.Helper()
		entries, err := os.ReadDir(backups)
		if err != nil {
			t.Fatal(err)
		}
		var names []string
		for _, entry := range entries {
			if !strings.HasPrefix(entry.Name(), "attn-premigration-") {
				names = append(names, entry.Name())
			}
		}
		return names
	}
	starting := s.PauseAt(pausepoint.DatabaseBackupStarting)
	copied := s.PauseAt(pausepoint.DatabaseBackupCopied)
	startAndBackUp := func() {
		t.Helper()
		s.Start()
		starting.Await()
		starting.Release()
		copied.Await()
		copied.Release()
		s.Stop()
	}

	startAndBackUp()
	complete := backupsTaken()
	if len(complete) != 1 {
		t.Fatalf("after one start the backups directory holds %v, want one backup", complete)
	}

	s.StartCrashingAt("database-backup-copied-unnamed")
	starting.Await()
	starting.Release()
	s.AwaitCrash()
	from, _ := restoredLines(t, s.Attn("db", "restore"))
	if want := filepath.Join(backups, complete[0]); from != want {
		t.Errorf("after a crash during a backup, attn db restore restored from %s, want the last complete backup %s", from, want)
	}

	startAndBackUp()
	if names := backupsTaken(); len(names) != 2 || !slices.Contains(names, complete[0]) {
		t.Errorf("after starting on the restored database the backups directory holds %v, want %s and one new backup", names, complete[0])
	}
}

func TestDBRestoreSwapsInTheNewestBackupAndKeepsEveryDatabaseItReplaces(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	db := filepath.Join(s.Dir, "home.db")
	backups := filepath.Join(s.Dir, "backups")

	noBackups := s.Attn("db", "restore")
	if noBackups.Code != 1 || !strings.Contains(noBackups.Stderr, backups) {
		t.Errorf("a restore with no backups directory exited %d: %s", noBackups.Code, noBackups.Stderr)
	}
	assertNoRestoreFile(t, db)

	s.Start()
	running := s.Attn("db", "restore")
	if running.Code != 1 || !strings.Contains(running.Stderr, "stop it first") {
		t.Errorf("a restore under a running daemon exited %d: %s", running.Code, running.Stderr)
	}
	s.Stop()
	live := readRestoreFile(t, db)

	for _, refused := range []struct {
		name, source, stderr string
	}{
		{"the live database", db, "live database"},
		{"a directory", s.Dir, "not a regular file"},
	} {
		t.Run("refuses "+refused.name, func(t *testing.T) {
			r := s.Attn("db", "restore", refused.source)
			if r.Code != 1 || !strings.Contains(r.Stderr, refused.stderr) {
				t.Errorf("exited %d with %q, want 1 and %q", r.Code, r.Stderr, refused.stderr)
			}
			if got := readRestoreFile(t, db); got != live {
				t.Error("a refused restore changed home.db")
			}
			if preserved, _ := filepath.Glob(db + ".pre-restore-*"); len(preserved) != 0 {
				t.Errorf("a refused restore preserved %v", preserved)
			}
		})
	}

	newest := filepath.Join(backups, "attn-20990601-000000-2.db")
	older := filepath.Join(backups, "attn-20990101-000000.db")
	writeRestoreFile(t, older, "older snapshot")
	writeRestoreFile(t, filepath.Join(backups, "attn-20990601-000000.db"), "earlier snapshot in the same second")
	writeRestoreFile(t, newest, "newest snapshot")
	writeRestoreFile(t, filepath.Join(backups, "attn-premigration-99-21000101-000000.db"), "premigration snapshot")
	writeRestoreFile(t, db+"-wal", "live wal")
	writeRestoreFile(t, db+"-shm", "live shm")
	now := time.Now().UTC()
	strays := map[string]string{}
	for at := now; !at.After(now.Add(fakeagent.HangGuard)); at = at.Add(time.Second) {
		stamp := at.Format("20060102-150405")
		strays[stamp] = db + ".pre-restore-" + stamp + "-wal"
		writeRestoreFile(t, strays[stamp], "unrelated file")
	}
	assertCollided := func(preserved string) {
		t.Helper()
		for stamp := range strays {
			if n, ok := strings.CutPrefix(preserved, db+".pre-restore-"+stamp+"-"); ok && n != "" && strings.Trim(n, "0123456789") == "" {
				return
			}
		}
		t.Errorf("preserved as %s, want a numbered name beside the stray for its second", preserved)
	}

	from, first := restoredLines(t, s.Attn("db", "restore"))
	if from != newest {
		t.Errorf("restored from %s, want the newest rotating backup %s", from, newest)
	}
	if first == "" {
		t.Fatal("the live database was not preserved")
	}
	assertCollided(first)
	for path, want := range map[string]string{
		db:             "newest snapshot",
		newest:         "newest snapshot",
		first:          live,
		first + "-wal": "live wal",
		first + "-shm": "live shm",
	} {
		if got := readRestoreFile(t, path); got != want {
			t.Errorf("%s holds %q, want %q", path, got, want)
		}
	}
	assertNoRestoreFile(t, db+"-wal", db+"-shm")

	again, second := restoredLines(t, s.Attn("db", "restore", "latest"))
	if again != newest || second == first {
		t.Errorf("restore latest came from %s and preserved as %s, want %s and a name other than %s", again, second, newest, first)
	}
	assertCollided(second)
	if readRestoreFile(t, first) != live || readRestoreFile(t, second) != "newest snapshot" {
		t.Error("a second restore overwrote the first preserved database")
	}
	for _, stray := range strays {
		if got := readRestoreFile(t, stray); got != "unrelated file" {
			t.Errorf("%s holds %q, want the stray file untouched", stray, got)
		}
	}

	for _, path := range []string{db, filepath.Join(s.Dir, "attn.pid")} {
		if err := os.Remove(path); err != nil && !os.IsNotExist(err) {
			t.Fatal(err)
		}
	}
	writeRestoreFile(t, db+"-wal", "stray wal")
	writeRestoreFile(t, db+"-shm", "stray shm")
	fresh := s.Attn("db", "restore", older)
	if from, preserved := restoredLines(t, fresh); from != older || preserved != "" || !strings.Contains(fresh.Stdout, "no previous home.db existed to preserve") {
		t.Errorf("a restore with no home.db printed:\n%s", fresh.Stdout)
	}
	if got := readRestoreFile(t, db); got != "older snapshot" {
		t.Errorf("home.db holds %q, want the chosen snapshot", got)
	}
	assertNoRestoreFile(t, db+"-wal", db+"-shm")
}

func TestDBRestoreBringsBackTheChatLogTakenWithTheSnapshotAndKeepsTheOneItReplaces(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	chatLog := filepath.Join(s.Dir, "chatlog.db")
	backups := filepath.Join(s.Dir, "backups")
	paired := filepath.Join(backups, "attn-20990601-000000-2.db")
	pairedLog := filepath.Join(backups, "chatlog-20990601-000000-2.db")
	lone := filepath.Join(backups, "attn-20990101-000000.db")
	writeRestoreFile(t, paired, "paired snapshot")
	writeRestoreFile(t, pairedLog, "paired chat log")
	writeRestoreFile(t, filepath.Join(backups, "attn-20990601-000000.db"), "earlier snapshot in the same second")
	writeRestoreFile(t, filepath.Join(backups, "chatlog-20990601-000000.db"), "the chat log of the earlier snapshot")
	writeRestoreFile(t, lone, "lone snapshot")
	writeRestoreFile(t, chatLog, "live chat log")
	writeRestoreFile(t, chatLog+"-wal", "live chat log wal")
	writeRestoreFile(t, chatLog+"-shm", "live chat log shm")

	restored := s.Attn("db", "restore")
	if from, _ := restoredLines(t, restored); from != paired {
		t.Fatalf("restored from %s, want %s", from, paired)
	}
	var logFrom, logPreserved string
	for _, line := range strings.Split(restored.Stdout, "\n") {
		if rest, ok := strings.CutPrefix(line, "restored chatlog.db from: "); ok {
			logFrom = rest
		}
		if rest, ok := strings.CutPrefix(line, "previous chatlog.db preserved as: "); ok {
			logPreserved = rest
		}
	}
	if logFrom != pairedLog || !strings.HasPrefix(logPreserved, chatLog+".pre-restore-") {
		t.Fatalf("restoring a snapshot with a chat log printed:\n%s", restored.Stdout)
	}
	for path, want := range map[string]string{
		chatLog:               "paired chat log",
		pairedLog:             "paired chat log",
		logPreserved:          "live chat log",
		logPreserved + "-wal": "live chat log wal",
		logPreserved + "-shm": "live chat log shm",
	} {
		if got := readRestoreFile(t, path); got != want {
			t.Errorf("%s holds %q, want %q", path, got, want)
		}
	}
	assertNoRestoreFile(t, chatLog+"-wal", chatLog+"-shm")

	alone := s.Attn("db", "restore", lone)
	if from, _ := restoredLines(t, alone); from != lone || !strings.Contains(alone.Stdout, "chatlog.db left untouched") || strings.Contains(alone.Stdout, "restored chatlog.db") {
		t.Errorf("restoring a snapshot with no chat log printed:\n%s", alone.Stdout)
	}
	if got := readRestoreFile(t, chatLog); got != "paired chat log" {
		t.Errorf("restoring a snapshot with no chat log left chatlog.db holding %q, want it untouched", got)
	}
	if preserved, _ := filepath.Glob(chatLog + ".pre-restore-*"); len(preserved) != 3 {
		t.Errorf("after restoring a snapshot with no chat log, the preserved chat logs are %v, want only the first restore's", preserved)
	}
}

func TestADatabaseUpgradeIsToldInTheDaemonsLogAndOnTheStderrOfDBRestore(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	restoreHomeBeforeAttachmentOwners(t, s.Dir)
	s.Start()
	s.AwaitLogged("[store] pre-migration backup written to ")
	s.AwaitLogged("[store] migrated legacy ")
	s.Stop()

	old, err := filepath.Glob(filepath.Join(s.Dir, "backups", "attn-premigration-*.db"))
	if err != nil || len(old) != 1 {
		t.Fatalf("the upgrade left the backups %v (%v), want one from before it", old, err)
	}
	if err := os.MkdirAll(filepath.Join(s.Dir, "conversations"), 0o700); err != nil {
		t.Fatal(err)
	}
	restored := s.Attn("db", "restore", old[0])
	restoredLines(t, restored)
	if !strings.Contains(restored.Stderr, "[store] pre-migration backup written to ") {
		t.Errorf("restoring a database of an older attn printed on stderr:\n%s\nwant the line about its backup", restored.Stderr)
	}
}
