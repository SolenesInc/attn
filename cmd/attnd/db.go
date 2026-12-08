package main

import (
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/daemonctl"
	"github.com/victorarias/attn/internal/store"
)

func runDB() {
	if len(os.Args) < 3 || os.Args[2] == "-h" || os.Args[2] == "--help" {
		writeDBHelp(os.Stdout)
		return
	}
	switch os.Args[2] {
	case "restore":
		setCommandPath("db restore")
		if hasHelpFlag(os.Args[3:]) {
			writeDBHelp(os.Stdout)
			return
		}
		runDBRestore(os.Args[3:])
	default:
		recordUsageError("db", usageErrorUnknownCommand)
		fmt.Fprintf(os.Stderr, "db: unknown command %q\n", os.Args[2])
		writeDBHelp(os.Stderr)
		exit(2)
	}
}

func writeDBHelp(w io.Writer) {
	fmt.Fprint(w, `usage: attn db <command>

commands:
  restore [path|latest]
        restore attn.db from a rotating backup (default: latest). The daemon
        must be stopped first. The current attn.db is preserved (renamed, never
        deleted) as attn.db.pre-restore-<UTC timestamp> before the backup is
        copied into place.

        Conversation archives stay on disk. Archives known to the restored
        database are pinned again, including copies it records as deleted or
        released. Use attn conversation unkeep or attn conversation forget
        to release them again. Unreferenced archives absent from the snapshot
        stay on disk without being added to the conversation list.

        path defaults to "latest": the newest rotating attn-<timestamp>.db
        snapshot in the instance's backups directory. Pass an explicit path to
        restore from any snapshot, including a pre-migration one
        (attn-premigration-<version>-<timestamp>.db).

        chatlog.db, the chat log beside attn.db, is restored with it when the
        snapshot has a chatlog-<timestamp>.db twin in its directory; the daemon
        takes one with each rotating backup once a chat has opened the chat
        log. The current chatlog.db is preserved the same way, as
        chatlog.db.pre-restore-<UTC timestamp>. A snapshot with no twin leaves
        chatlog.db untouched.
`)
}

func runDBRestore(args []string) {
	source := "latest"
	if len(args) > 0 {
		source = args[0]
	}

	if err := config.ValidateSessionHome(); err != nil {
		fmt.Fprintf(os.Stderr, "attn db restore: %v\n", err)
		exit(1)
	}

	dbPath := config.DBPath()
	backupsDir := filepath.Join(config.DataDir(), "backups")
	pidPath := filepath.Join(config.DataDir(), "attn.pid")

	database, chatLog, err := restoreDatabase(dbPath, backupsDir, source, pidPath)
	if err != nil {
		fmt.Fprintf(os.Stderr, "attn db restore: %v\n", err)
		exit(1)
	}

	database.report("attn.db")
	if chatLog.from == "" {
		fmt.Printf("chatlog.db left untouched: no chat log backup was taken with %s\n", database.from)
	} else {
		chatLog.report(chatlog.FileName)
	}
	fmt.Println("conversation archives preserved; known archives are pinned until you unkeep or forget them")
	fmt.Println("start the daemon when ready (e.g. `attn daemon ensure`, or reopen the app)")
}

type restoredFile struct {
	live        string
	from        string
	staged      string
	preservedAs string
}

func (f restoredFile) report(name string) {
	fmt.Printf("restored %s from: %s\n", name, f.from)
	if f.preservedAs != "" {
		fmt.Printf("previous %s preserved as: %s\n", name, f.preservedAs)
	} else {
		fmt.Printf("no previous %s existed to preserve\n", name)
	}
}

func (f restoredFile) unpreserve() {
	if f.preservedAs == "" {
		return
	}
	_ = os.Rename(f.preservedAs, f.live)
	for _, suffix := range []string{"-wal", "-shm"} {
		_ = os.Rename(f.preservedAs+suffix, f.live+suffix)
	}
}

func restoreDatabase(dbPath, backupsDir, source, pidPath string) (database, chatLog restoredFile, err error) {
	release, err := acquireDaemonLock(pidPath)
	if err != nil {
		return database, chatLog, err
	}
	defer release()

	srcPath := strings.TrimSpace(source)
	if srcPath == "" || srcPath == "latest" {
		srcPath, err = latestRotatingBackup(backupsDir)
		if err != nil {
			return database, chatLog, err
		}
	}

	srcInfo, statErr := os.Stat(srcPath)
	if statErr != nil {
		return database, chatLog, fmt.Errorf("backup file %s: %w", srcPath, statErr)
	}
	if !srcInfo.Mode().IsRegular() {
		return database, chatLog, fmt.Errorf("backup source %s is not a regular file", srcPath)
	}
	if dstInfo, statErr := os.Stat(dbPath); statErr == nil && os.SameFile(srcInfo, dstInfo) {
		return database, chatLog, fmt.Errorf("backup source %s is the live database at %s; choose a snapshot from the backups directory instead", srcPath, dbPath)
	}

	database = restoredFile{live: dbPath, from: srcPath}
	files := []*restoredFile{&database}
	if twin := store.ChatLogBackup(srcPath); twin != "" {
		if info, err := os.Stat(twin); err == nil && info.Mode().IsRegular() {
			chatLog = restoredFile{live: filepath.Join(filepath.Dir(dbPath), chatlog.FileName), from: twin}
			files = append(files, &chatLog)
		}
	}

	placed := 0
	defer func() {
		if err == nil {
			return
		}
		for _, f := range files[:placed] {
			_ = os.Rename(f.live, f.staged)
		}
		for _, f := range files {
			f.unpreserve()
			if f.staged != "" {
				_ = os.Remove(f.staged)
			}
		}
	}()

	for _, f := range files {
		if f.staged, err = stageBackupCopy(f.from, f.live); err != nil {
			return database, chatLog, fmt.Errorf("stage backup %s: %w", f.from, err)
		}
	}
	if err = pinRestoredConversationArchives(database.staged); err != nil {
		return database, chatLog, fmt.Errorf("preserve conversation archives: %w", err)
	}

	for _, f := range files {
		if _, statErr := os.Stat(f.live); os.IsNotExist(statErr) {
			for _, suffix := range []string{"-wal", "-shm"} {
				_ = os.Remove(f.live + suffix)
			}
			continue
		} else if statErr != nil {
			err = fmt.Errorf("stat existing db %s: %w", f.live, statErr)
			return database, chatLog, err
		}
		if f.preservedAs, err = preserveExistingDB(f.live); err != nil {
			return database, chatLog, err
		}
	}

	for _, f := range files {
		if err = os.Rename(f.staged, f.live); err != nil {
			return database, chatLog, fmt.Errorf("move staged backup into place: %w", err)
		}
		placed++
	}
	return database, chatLog, nil
}

func pinRestoredConversationArchives(dbPath string) (err error) {
	if _, err := os.Stat(config.ConversationsDir()); os.IsNotExist(err) {
		return nil
	} else if err != nil {
		return err
	}
	s, err := store.NewWithDB(dbPath)
	if err != nil {
		return err
	}
	defer func() { err = errors.Join(err, s.Close()) }()
	kept, err := s.KeptConversations()
	if err != nil {
		return err
	}
	pins, err := s.ConversationPins()
	if err != nil {
		return err
	}
	for _, previous := range kept {
		_, err := os.Stat(filepath.Join(config.ConversationsDir(), previous.Agent, previous.ResumeID+".tar.zst"))
		if os.IsNotExist(err) {
			continue
		}
		copy := previous
		copy.DeletedAt, copy.ReleasedAt, copy.DeletedBy = time.Time{}, time.Time{}, ""
		if err := s.PutKeptConversation(copy); err != nil {
			return err
		}
		pinned := false
		for _, pin := range pins {
			if pin.Agent == copy.Agent && pin.ResumeID == copy.ResumeID {
				pinned = true
				break
			}
		}
		if !pinned {
			if err := s.PinConversation(copy.Agent, copy.ResumeID, "", time.Now()); err != nil {
				return err
			}
		}
	}
	return nil
}

func preserveExistingDB(dbPath string) (preservedAs string, err error) {
	base := dbPath + ".pre-restore-" + time.Now().UTC().Format("20060102-150405")
	preservedAs = base
	for n := 2; ; n++ {
		free, err := preserveTargetFree(preservedAs)
		if err != nil {
			return "", fmt.Errorf("check preserve target %s: %w", preservedAs, err)
		}
		if free {
			break
		}
		preservedAs = fmt.Sprintf("%s-%d", base, n)
	}

	type move struct{ from, to string }
	var moved []move
	rollback := func() error {
		var rbErr error
		for i := len(moved) - 1; i >= 0; i-- {
			if err := os.Rename(moved[i].to, moved[i].from); err != nil {
				rbErr = errors.Join(rbErr, fmt.Errorf("restore %s: %w", moved[i].from, err))
			}
		}
		return rbErr
	}

	if err := os.Rename(dbPath, preservedAs); err != nil {
		return "", fmt.Errorf("preserve existing db %s: %w", dbPath, err)
	}
	moved = append(moved, move{from: dbPath, to: preservedAs})

	for _, suffix := range []string{"-wal", "-shm"} {
		from, to := dbPath+suffix, preservedAs+suffix
		if err := os.Rename(from, to); err != nil {
			if os.IsNotExist(err) {
				continue
			}
			if rbErr := rollback(); rbErr != nil {
				return "", fmt.Errorf("preserve existing db sidecar %s: %w (rollback also failed: %v)", from, err, rbErr)
			}
			return "", fmt.Errorf("preserve existing db sidecar %s: %w", from, err)
		}
		moved = append(moved, move{from: from, to: to})
	}
	return preservedAs, nil
}

func preserveTargetFree(candidate string) (bool, error) {
	for _, suffix := range []string{"", "-wal", "-shm"} {
		if _, err := os.Stat(candidate + suffix); err == nil {
			return false, nil
		} else if !os.IsNotExist(err) {
			return false, fmt.Errorf("stat %s: %w", candidate+suffix, err)
		}
	}
	return true, nil
}

func latestRotatingBackup(dir string) (string, error) {
	names, err := store.RotatingBackups(dir)
	if err != nil {
		return "", fmt.Errorf("read backups: %w", err)
	}
	if len(names) == 0 {
		return "", fmt.Errorf("no rotating backups found in %s", dir)
	}
	return filepath.Join(dir, names[len(names)-1]), nil
}

func stageBackupCopy(src, dstPath string) (stagedPath string, err error) {
	in, err := os.Open(src)
	if err != nil {
		return "", err
	}
	defer in.Close()

	info, err := in.Stat()
	if err != nil {
		return "", err
	}

	tmp, err := os.CreateTemp(filepath.Dir(dstPath), filepath.Base(dstPath)+".restore-tmp-*")
	if err != nil {
		return "", err
	}
	tmpPath := tmp.Name()
	succeeded := false
	defer func() {
		if !succeeded {
			_ = os.Remove(tmpPath)
		}
	}()

	if err := tmp.Chmod(info.Mode().Perm()); err != nil {
		tmp.Close()
		return "", err
	}
	if _, err := io.Copy(tmp, in); err != nil {
		tmp.Close()
		return "", err
	}
	if err := tmp.Sync(); err != nil {
		tmp.Close()
		return "", err
	}
	if err := tmp.Close(); err != nil {
		return "", err
	}

	succeeded = true
	return tmpPath, nil
}

func acquireDaemonLock(pidPath string) (release func(), err error) {
	lockFile, err := os.OpenFile(pidPath, os.O_RDWR|os.O_CREATE, 0644)
	if err != nil {
		return nil, fmt.Errorf("open pid file %s: %w", pidPath, err)
	}
	if flockErr := syscall.Flock(int(lockFile.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); flockErr != nil {
		lockFile.Close()
		if errors.Is(flockErr, syscall.EWOULDBLOCK) {
			return nil, fmt.Errorf("the attn daemon is running; stop it first (quit the app, or `attn daemon stop`) before restoring the database")
		}
		return nil, fmt.Errorf("cannot determine daemon state: %w", flockErr)
	}
	if err := lockFile.Truncate(0); err != nil {
		_ = syscall.Flock(int(lockFile.Fd()), syscall.LOCK_UN)
		lockFile.Close()
		return nil, fmt.Errorf("stamp non-daemon holder sentinel: %w", err)
	}
	if _, err := lockFile.WriteAt([]byte(daemonctl.NonDaemonHolderSentinel), 0); err != nil {
		_ = syscall.Flock(int(lockFile.Fd()), syscall.LOCK_UN)
		lockFile.Close()
		return nil, fmt.Errorf("stamp non-daemon holder sentinel: %w", err)
	}
	if err := lockFile.Sync(); err != nil {
		_ = syscall.Flock(int(lockFile.Fd()), syscall.LOCK_UN)
		lockFile.Close()
		return nil, fmt.Errorf("stamp non-daemon holder sentinel: %w", err)
	}
	var once sync.Once
	release = func() {
		once.Do(func() {
			_ = syscall.Flock(int(lockFile.Fd()), syscall.LOCK_UN)
			_ = lockFile.Close()
		})
	}
	return release, nil
}
