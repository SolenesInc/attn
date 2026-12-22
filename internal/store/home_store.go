package store

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"os"
	"path/filepath"
	"sync"

	"github.com/victorarias/attn/internal/crashpoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
)

type HomeStore struct {
	mu           *sync.RWMutex
	db           *sql.DB
	dbPath       string
	durable      bool
	writes       *tableWrites
	settings     map[string]string
	carrySecrets func(string) error
}

func (h *HomeStore) DatabasePath() string {
	if h == nil {
		return ""
	}
	return h.dbPath
}

func (h *HomeStore) Fence() (lift func()) {
	if h == nil || h.writes == nil {
		return func() {}
	}
	h.writes.documents.fenced.Store(true)
	return func() { h.writes.documents.fenced.Store(false) }
}

func (h *HomeStore) Fenced() bool {
	return h != nil && h.writes != nil && h.writes.documents.fenced.Load()
}

func (h *HomeStore) Close() error {
	if h == nil || h.db == nil {
		return nil
	}
	return h.db.Close()
}

func (h *HomeStore) execLog(query string, args ...any) {
	if h == nil || h.db == nil {
		return
	}
	if _, err := h.db.Exec(query, args...); err != nil {
		log.Printf("[store] exec error: %v (query: %.50s...)", err, query)
	}
}

func (h *HomeStore) appendBusEvents(facts []BusEvent) error {
	if h == nil || h.db == nil || len(facts) == 0 {
		return nil
	}
	_, err := appendBusEventsWith(h.db, facts, stepclock.Process().Wall())
	return err
}

func (h *HomeStore) GetSetting(key string) string {
	if h == nil {
		return ""
	}
	h.mu.RLock()
	defer h.mu.RUnlock()
	return h.getSettingLocked(key)
}

func (h *HomeStore) getSettingLocked(key string) string {
	if h == nil || h.db == nil {
		return ""
	}
	return h.settings[key]
}

func (h *HomeStore) AllSettings() map[string]string {
	if h == nil {
		return map[string]string{}
	}
	h.mu.RLock()
	defer h.mu.RUnlock()
	result := make(map[string]string, len(h.settings))
	for key, value := range h.settings {
		result[key] = value
	}
	return result
}

func (h *HomeStore) SetSettingChecked(key, value string, facts ...BusEvent) error {
	h.mu.Lock()
	defer h.mu.Unlock()
	return h.setSettingLocked(key, value, facts...)
}

func (h *HomeStore) setSettingLocked(key, value string, facts ...BusEvent) error {
	if h == nil || h.db == nil {
		return errors.New("settings database is unavailable")
	}
	if len(facts) == 0 {
		if _, err := h.db.Exec(`INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)`, key, value); err != nil {
			return fmt.Errorf("set setting %q: %w", key, err)
		}
		h.settings[key] = value
		return nil
	}
	tx, err := h.db.Begin()
	if err != nil {
		return fmt.Errorf("set setting %q: %w", key, err)
	}
	defer func() { _ = tx.Rollback() }()
	if _, err := tx.Exec(`INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)`, key, value); err != nil {
		return fmt.Errorf("set setting %q: %w", key, err)
	}
	if _, err := appendBusEventsWith(tx, facts, stepclock.Process().Wall()); err != nil {
		return fmt.Errorf("set setting %q: %w", key, err)
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("set setting %q: %w", key, err)
	}
	h.settings[key] = value
	return nil
}

func (h *HomeStore) DeleteSetting(key string) {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.deleteSettingLocked(key, false)
}

func (h *HomeStore) deleteSettingLocked(key string, legacyCopiedFilter bool) {
	if h == nil || h.db == nil {
		return
	}
	query := `DELETE FROM settings WHERE key = ?`
	if legacyCopiedFilter {
		query += ` AND copied_from = ''`
	}
	if _, err := h.db.Exec(query, key); err != nil {
		log.Printf("[store] DeleteSetting %q: %v", key, err)
		return
	}
	delete(h.settings, key)
}

func (h *HomeStore) reloadSettingsLocked() (map[string]map[string]string, error) {
	settings, copies, err := readSettings(h.db)
	if err != nil {
		return nil, err
	}
	h.settings = settings
	return copies, nil
}

func (h *HomeStore) OutboxChanged() <-chan struct{} {
	return h.writes.outbox.wait()
}

func (h *HomeStore) OutboxBatch(host string, budget int) (OutboxBatch, error) {
	h.mu.RLock()
	defer h.mu.RUnlock()
	seq, err := copySeq(h.db)
	if err != nil {
		return OutboxBatch{}, err
	}
	entries, err := queryOutbox(h.db, host)
	if err != nil {
		return OutboxBatch{}, err
	}
	var batch OutboxBatch
	size := len("[]")
	carried := map[string]bool{}
	for _, entry := range entries {
		rows, err := currentCopyRows(h.db, host, entry, carried)
		if err != nil {
			return OutboxBatch{}, err
		}
		grown := size
		for i := range rows {
			rows[i].Seq = seq
			row := rows[i]
			encoded, err := json.Marshal(row)
			if err != nil {
				return OutboxBatch{}, err
			}
			grown += len(encoded) + len(",")
		}
		if grown > budget {
			if len(batch.IDs) == 0 {
				return OutboxBatch{}, fmt.Errorf("copy of %s %s for outpost %s is %d bytes, over the %d-byte batch budget", entry.table, entry.key, host, grown, budget)
			}
			break
		}
		size = grown
		for _, row := range rows {
			if row.Table == protocol.CopyTableSessions {
				carried[row.Key] = true
			}
		}
		batch.IDs = append(batch.IDs, entry.id)
		batch.Rows = append(batch.Rows, rows...)
	}
	return batch, nil
}

func (h *HomeStore) AckOutbox(ids []int64) error {
	encoded, err := json.Marshal(ids)
	if err != nil {
		return err
	}
	_, err = h.db.Exec(`DELETE FROM outpost_outbox WHERE id IN (SELECT value FROM json_each(?))`, string(encoded))
	return err
}

func (h *HomeStore) SessionCopy(session protocol.SessionID) ([]protocol.CopyRow, error) {
	h.mu.RLock()
	defer h.mu.RUnlock()
	seq, err := copySeq(h.db)
	if err != nil {
		return nil, err
	}
	row, err := copyRow(h.db, protocol.CopyTableSessions, string(session), `SELECT * FROM sessions WHERE id = ? AND closed_at = ''`, session)
	if err != nil {
		return nil, err
	}
	row.Seq = seq
	return []protocol.CopyRow{row}, nil
}

func (h *HomeStore) LaunchCopy(session protocol.SessionID, terminal protocol.TerminalID) ([]protocol.CopyRow, error) {
	h.mu.RLock()
	defer h.mu.RUnlock()
	seq, err := copySeq(h.db)
	if err != nil {
		return nil, err
	}
	row, err := copyRow(h.db, protocol.CopyTableSessions, string(session), `SELECT * FROM sessions WHERE id = ? AND closed_at = ''`, session)
	if err != nil {
		return nil, err
	}
	row.Seq = seq
	if terminal == "" {
		return []protocol.CopyRow{row}, nil
	}
	binding := protocol.CopyRow{Table: protocol.CopyTableTerminalBindings, Key: string(terminal), Columns: map[string]any{"terminal_id": string(terminal), "session_id": string(session)}}
	return []protocol.CopyRow{row, binding}, nil
}

func (h *HomeStore) RequeueOutpostCopy(host string) error {
	h.mu.Lock()
	defer h.mu.Unlock()
	tx, err := h.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, err = tx.Exec(`INSERT INTO outpost_outbox(host,tbl,key) SELECT host,'sessions',id FROM sessions WHERE host = ? AND closed_at = '' ON CONFLICT(host,tbl,key) DO NOTHING`, host); err != nil {
		return err
	}
	if _, err = tx.Exec(`INSERT INTO outpost_outbox(host,tbl,key) SELECT s.host,'terminal_bindings',b.terminal_id FROM terminal_bindings b JOIN sessions s ON s.id = b.session_id WHERE s.host = ? AND s.closed_at = '' ON CONFLICT(host,tbl,key) DO NOTHING`, host); err != nil {
		return err
	}
	if _, err = tx.Exec(`INSERT INTO outpost_outbox(host,tbl,key) SELECT ?, 'settings', key FROM settings WHERE attn_home_setting(key) ON CONFLICT(host,tbl,key) DO NOTHING`, host); err != nil {
		return err
	}
	if _, err = tx.Exec(`INSERT INTO outpost_outbox(host,tbl,key) SELECT ?, 'approval_rules', id FROM approval_rules WHERE true ON CONFLICT(host,tbl,key) DO NOTHING`, host); err != nil {
		return err
	}
	return tx.Commit()
}

func (h *HomeStore) RememberGitHubHost(host string) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.db == nil {
		return
	}
	h.execLog(`INSERT OR IGNORE INTO github_hosts (host) VALUES (?)`, host)
}

func (h *HomeStore) IsGitHubHost(host string) bool {
	h.mu.RLock()
	defer h.mu.RUnlock()
	if h.db == nil {
		return false
	}
	var known bool
	if err := h.db.QueryRow(`SELECT EXISTS (SELECT 1 FROM github_hosts WHERE host = ?)`, host).Scan(&known); err != nil {
		return false
	}
	return known
}

func (h *HomeStore) Snapshot(path string) error {
	if err := os.Remove(path); err != nil && !errors.Is(err, os.ErrNotExist) {
		return err
	}
	if _, err := h.db.Exec("VACUUM INTO ?", path); err != nil {
		return err
	}
	if err := os.Chmod(path, 0o600); err != nil {
		_ = os.Remove(path)
		return err
	}
	if h.carrySecrets != nil {
		return h.carrySecrets(path)
	}
	return nil
}

func (h *HomeStore) BackupNow(ctx context.Context, dir string) (string, error) {
	if h == nil || h.db == nil {
		return "", fmt.Errorf("backup: store has no open database")
	}
	if !h.durable {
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
	next := rotatingBackup{taken: stepclock.Process().Wall().UTC().Format(backupNameLayout), n: 1}
	for _, b := range existing {
		if b.taken == next.taken {
			next.n = b.n + 1
		}
	}
	target := filepath.Join(dir, next.name())

	unfinished := filepath.Join(dir, backupUnfinishedName)
	removeUnfinishedBackup(unfinished)
	if err := copyDatabaseToFile(ctx, h.db, unfinished); err != nil {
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
