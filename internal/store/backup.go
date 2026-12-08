package store

import (
	"cmp"
	"context"
	"database/sql"
	"fmt"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/mattn/go-sqlite3"
	"github.com/victorarias/attn/internal/crashpoint"
)

const (
	backupNamePrefix = "attn-"
	backupNameLayout = "20060102-150405"
	backupNameSuffix = ".db"
)

const chatLogBackupPrefix = "chatlog-"

const backupPremigrationKeep = 5

const premigrationNamePrefix = "attn-premigration-"

const premigrationTimestampLen = len(backupNameLayout)

const backupUnfinishedName = "unfinished-backup"

const allRemainingPages = -1

func (s *Store) BackupNow(ctx context.Context, dir string) (string, error) {
	if s == nil || s.db == nil {
		return "", fmt.Errorf("backup: store has no open database")
	}
	if !s.durable {
		return "", fmt.Errorf("backup: store is not durably backed (in-memory fallback), skipping backup")
	}
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return "", fmt.Errorf("backup: create dir %s: %w", dir, err)
	}
	if err := os.Chmod(dir, 0o700); err != nil {
		return "", fmt.Errorf("backup: chmod dir %s: %w", dir, err)
	}

	existing, err := listRotatingBackups(dir)
	if err != nil {
		return "", fmt.Errorf("backup: %w", err)
	}
	next := rotatingBackup{taken: time.Now().UTC().Format(backupNameLayout), n: 1}
	for _, b := range existing {
		if b.taken == next.taken {
			next.n = b.n + 1
		}
	}
	target := filepath.Join(dir, next.name())

	unfinished := filepath.Join(dir, backupUnfinishedName)
	removeUnfinishedBackup(unfinished)
	if err := copyDatabaseToFile(ctx, s.db, unfinished); err != nil {
		removeUnfinishedBackup(unfinished)
		return "", fmt.Errorf("backup: copy into %s: %w", unfinished, err)
	}
	crashpoint.At("database-backup-copied-unnamed")
	if err := os.Rename(unfinished, target); err != nil {
		removeUnfinishedBackup(unfinished)
		return "", fmt.Errorf("backup: %w", err)
	}

	return target, nil
}

func removeUnfinishedBackup(path string) {
	_ = os.Remove(path)
	_ = os.Remove(path + "-journal")
}

func copyDatabaseToFile(ctx context.Context, source *sql.DB, target string) error {
	f, err := os.OpenFile(target, os.O_CREATE|os.O_RDWR|os.O_TRUNC, 0o600)
	if err != nil {
		return err
	}
	if err := f.Close(); err != nil {
		return err
	}
	if err := os.Chmod(target, 0o600); err != nil {
		return err
	}
	conn, err := source.Conn(ctx)
	if err != nil {
		return err
	}
	defer conn.Close()
	destination, err := (&sqlite3.SQLiteDriver{}).Open((&url.URL{Scheme: "file", Path: target}).String())
	if err != nil {
		return err
	}
	defer destination.Close()
	if err := conn.Raw(func(driverConn any) error {
		return copyDatabase(destination.(*sqlite3.SQLiteConn), driverConn.(*sqliteConnection).SQLiteConn)
	}); err != nil {
		return err
	}
	return os.Chmod(target, 0o600)
}

func copyDatabase(destination, source *sqlite3.SQLiteConn) error {
	backup, err := destination.Backup("main", source, "main")
	if err != nil {
		return err
	}
	if _, err := backup.Step(allRemainingPages); err != nil {
		backup.Finish()
		return err
	}
	return backup.Finish()
}

func PruneBackups(dir string, keep int, protected map[string]struct{}) error {
	if keep < 0 {
		keep = 0
	}

	names, err := RotatingBackups(dir)
	if err != nil {
		return err
	}

	if len(names) <= keep {
		return nil
	}

	toRemove := names[:len(names)-keep]
	var firstErr error
	for _, name := range toRemove {
		path := filepath.Clean(filepath.Join(dir, name))
		if _, ok := protected[path]; ok {
			continue
		}
		if err := os.Remove(path); err != nil {
			if firstErr == nil {
				firstErr = fmt.Errorf("remove %s: %w", name, err)
			}
			continue
		}
		if err := os.Remove(ChatLogBackup(path)); err != nil && !os.IsNotExist(err) && firstErr == nil {
			firstErr = fmt.Errorf("remove the chat log taken with %s: %w", name, err)
		}
	}
	return firstErr
}

// ChatLogBackup is the chat log's copy taken with the rotating attn.db backup at backup: chatlog-<timestamp>.db
// beside attn-<timestamp>.db. It is empty when backup is not a rotating backup.
func ChatLogBackup(backup string) string {
	name := filepath.Base(backup)
	if _, ok := parseRotatingBackupName(name); !ok {
		return ""
	}
	return filepath.Join(filepath.Dir(backup), chatLogBackupPrefix+strings.TrimPrefix(name, backupNamePrefix))
}

func backupPreMigration(db *sql.DB, dbPath string, version int) (string, error) {
	dir := filepath.Join(filepath.Dir(dbPath), "backups")
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return "", fmt.Errorf("create dir %s: %w", dir, err)
	}
	if err := os.Chmod(dir, 0o700); err != nil {
		return "", fmt.Errorf("chmod dir %s: %w", dir, err)
	}

	stamp := time.Now().UTC().Format(backupNameLayout)
	target := filepath.Join(dir, fmt.Sprintf("%s%d-%s%s", premigrationNamePrefix, version, stamp, backupNameSuffix))
	for attempt := 2; ; attempt++ {
		_, err := os.Stat(target)
		if os.IsNotExist(err) {
			break
		}
		if err != nil {
			return "", fmt.Errorf("stat target %s: %w", target, err)
		}
		target = filepath.Join(dir, fmt.Sprintf("%s%d.%d-%s%s", premigrationNamePrefix, version, attempt, stamp, backupNameSuffix))
	}

	if _, err := db.Exec("VACUUM INTO ?", target); err != nil {
		return "", fmt.Errorf("vacuum into %s: %w", target, err)
	}
	if err := os.Chmod(target, 0o600); err != nil {
		_ = os.Remove(target)
		return "", fmt.Errorf("chmod %s: %w", target, err)
	}

	return target, nil
}

func PrunePremigrationBackups(dir string, keep int, protected map[string]struct{}) error {
	if keep < 0 {
		keep = 0
	}

	entries, err := os.ReadDir(dir)
	if err != nil {
		return fmt.Errorf("read dir %s: %w", dir, err)
	}

	type snapshot struct {
		name string
		ts   string
	}
	var snapshots []snapshot
	for _, e := range entries {
		if e.IsDir() {
			continue
		}
		name := e.Name()
		if !strings.HasPrefix(name, premigrationNamePrefix) || !strings.HasSuffix(name, backupNameSuffix) {
			continue
		}
		stem := strings.TrimSuffix(name, backupNameSuffix)
		if len(stem) < premigrationTimestampLen {
			continue
		}
		ts := stem[len(stem)-premigrationTimestampLen:]
		if _, err := time.Parse(backupNameLayout, ts); err != nil {
			continue
		}
		snapshots = append(snapshots, snapshot{name: name, ts: ts})
	}

	sort.Slice(snapshots, func(i, j int) bool {
		return snapshots[i].ts < snapshots[j].ts
	})

	if len(snapshots) <= keep {
		return nil
	}

	toRemove := snapshots[:len(snapshots)-keep]
	var firstErr error
	for _, s := range toRemove {
		path := filepath.Clean(filepath.Join(dir, s.name))
		if _, ok := protected[path]; ok {
			continue
		}
		if err := os.Remove(path); err != nil && firstErr == nil {
			firstErr = fmt.Errorf("remove %s: %w", s.name, err)
		}
	}
	return firstErr
}

type rotatingBackup struct {
	taken string
	n     int
}

func (b rotatingBackup) name() string {
	if b.n == 1 {
		return backupNamePrefix + b.taken + backupNameSuffix
	}
	return fmt.Sprintf("%s%s-%d%s", backupNamePrefix, b.taken, b.n, backupNameSuffix)
}

func parseRotatingBackupName(name string) (rotatingBackup, bool) {
	stem, ok := strings.CutPrefix(name, backupNamePrefix)
	if !ok {
		return rotatingBackup{}, false
	}
	if stem, ok = strings.CutSuffix(stem, backupNameSuffix); !ok || len(stem) < len(backupNameLayout) {
		return rotatingBackup{}, false
	}
	taken, rest := stem[:len(backupNameLayout)], stem[len(backupNameLayout):]
	if _, err := time.Parse(backupNameLayout, taken); err != nil {
		return rotatingBackup{}, false
	}
	n := 1
	if rest != "" {
		digits, ok := strings.CutPrefix(rest, "-")
		parsed, err := strconv.Atoi(digits)
		if !ok || err != nil || parsed < 2 || strconv.Itoa(parsed) != digits {
			return rotatingBackup{}, false
		}
		n = parsed
	}
	return rotatingBackup{taken: taken, n: n}, true
}

func RotatingBackups(dir string) ([]string, error) {
	backups, err := listRotatingBackups(dir)
	if err != nil {
		return nil, err
	}
	names := make([]string, len(backups))
	for i, b := range backups {
		names[i] = b.name()
	}
	return names, nil
}

func listRotatingBackups(dir string) ([]rotatingBackup, error) {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return nil, fmt.Errorf("read dir %s: %w", dir, err)
	}
	var backups []rotatingBackup
	for _, e := range entries {
		if e.IsDir() {
			continue
		}
		if b, ok := parseRotatingBackupName(e.Name()); ok {
			backups = append(backups, b)
		}
	}
	slices.SortFunc(backups, func(a, b rotatingBackup) int {
		return cmp.Or(strings.Compare(a.taken, b.taken), cmp.Compare(a.n, b.n))
	})
	return backups, nil
}

func PremigrationBackupKeep() int { return backupPremigrationKeep }

func BackupDirForDatabase(dbPath string) string {
	return filepath.Join(filepath.Dir(dbPath), "backups")
}
