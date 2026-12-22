package store

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"strings"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
)

type OutboxBatch struct {
	IDs  []int64
	Rows []protocol.CopyRow
}

type outboxEntry struct {
	id    int64
	table protocol.CopyTable
	key   string
}

func (s *Store) OutboxChanged() <-chan struct{} {
	return s.home.OutboxChanged()
}

func (s *Store) OutboxBatch(host string, budget int) (OutboxBatch, error) {
	return s.home.OutboxBatch(host, budget)
}

func copySeq(db *sql.DB) (int, error) {
	var seq int
	err := db.QueryRow(`SELECT COALESCE((SELECT seq FROM sqlite_sequence WHERE name = 'outpost_outbox'), 0)`).Scan(&seq)
	return seq, err
}

func queryOutbox(db *sql.DB, host string) ([]outboxEntry, error) {
	rows, err := db.Query(`SELECT id, tbl, key FROM outpost_outbox WHERE host = ? ORDER BY id`, host)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var entries []outboxEntry
	for rows.Next() {
		var entry outboxEntry
		if err := rows.Scan(&entry.id, &entry.table, &entry.key); err != nil {
			return nil, err
		}
		entries = append(entries, entry)
	}
	return entries, rows.Err()
}

func currentCopyRows(db *sql.DB, host string, entry outboxEntry, carried map[string]bool) ([]protocol.CopyRow, error) {
	switch entry.table {
	case protocol.CopyTableSettings:
		row, err := copyRow(db, entry.table, entry.key, `SELECT * FROM settings WHERE key = ?`, entry.key)
		return []protocol.CopyRow{row}, err
	case protocol.CopyTableSessions:
		row, err := copyRow(db, entry.table, entry.key, `SELECT * FROM sessions WHERE id = ? AND host = ? AND closed_at = ''`, entry.key, host)
		return []protocol.CopyRow{row}, err
	case protocol.CopyTableApprovalRules:
		row, err := copyRow(db, entry.table, entry.key, `SELECT * FROM approval_rules WHERE id = ?`, entry.key)
		return []protocol.CopyRow{row}, err
	case protocol.CopyTableTerminalBindings:
		row, err := copyRow(db, entry.table, entry.key, `SELECT b.* FROM terminal_bindings b JOIN sessions s ON s.id = b.session_id WHERE b.terminal_id = ? AND s.host = ? AND s.closed_at = ''`, entry.key, host)
		if err != nil || row.Columns == nil {
			return []protocol.CopyRow{row}, err
		}
		session, _ := row.Columns["session_id"].(string)
		if carried[session] {
			return []protocol.CopyRow{row}, nil
		}
		owner, err := copyRow(db, protocol.CopyTableSessions, session, `SELECT * FROM sessions WHERE id = ? AND closed_at = ''`, session)
		return []protocol.CopyRow{owner, row}, err
	}
	return nil, fmt.Errorf("outpost outbox entry %d names unknown table %q", entry.id, entry.table)
}

func copyRow(db *sql.DB, table protocol.CopyTable, key, query string, args ...any) (protocol.CopyRow, error) {
	row := protocol.CopyRow{Table: table, Key: key}
	rows, err := db.Query(query, args...)
	if err != nil {
		return row, err
	}
	defer rows.Close()
	if !rows.Next() {
		return row, rows.Err()
	}
	names, err := rows.Columns()
	if err != nil {
		return row, err
	}
	values := make([]any, len(names))
	targets := make([]any, len(names))
	for i := range values {
		targets[i] = &values[i]
	}
	if err := rows.Scan(targets...); err != nil {
		return row, err
	}
	row.Columns = make(protocol.RecordUnknown, len(names))
	for i, name := range names {
		row.Columns[name] = values[i]
	}
	return row, rows.Err()
}

func (s *Store) AckOutbox(ids []int64) error {
	return s.home.AckOutbox(ids)
}

func (s *Store) ApplyCopy(ctx context.Context, home string, rows []protocol.CopyRow) error {
	return s.mirror.ApplyCopy(ctx, home, rows)
}

func (s *Store) StartCopyOrder() {
	s.mirror.StartCopyOrder()
}

func (s *Store) DropCopyNotFrom(home string) error {
	return s.mirror.DropCopyNotFrom(home)
}

func (s *Store) AdoptCopySource(from, to string) (bool, error) {
	return s.mirror.AdoptCopySource(from, to)
}

func deleteMirroredSessionsTx(tx *sql.Tx, where string, args ...any) error {
	selected := `SELECT id FROM sessions WHERE ` + where
	if err := settleOwedTurnsTx(tx, stepclock.Process().Wall().UTC().Format(sortableTimeFormat), selected, args...); err != nil {
		return fmt.Errorf("settle copied turns: %w", err)
	}
	if _, err := tx.Exec(`DELETE FROM terminal_bindings WHERE session_id IN (`+selected+`)`, args...); err != nil {
		return fmt.Errorf("drop copied terminal_bindings: %w", err)
	}
	if _, err := tx.Exec(`DELETE FROM sessions WHERE `+where, args...); err != nil {
		return fmt.Errorf("drop copied sessions: %w", err)
	}
	return nil
}

func upsertCopyRow(tx *sql.Tx, spec mirrorTableSpec, row protocol.CopyRow, known map[string]bool) error {
	keyColumn := spec.primaryKey
	if key, _ := row.Columns[keyColumn].(string); key != row.Key {
		return fmt.Errorf("column %s is %v, not the row key", keyColumn, row.Columns[keyColumn])
	}
	var names, updates []string
	var values []any
	for name, value := range row.Columns {
		if !known[name] {
			continue
		}
		names = append(names, name)
		values = append(values, value)
		if name != keyColumn {
			updates = append(updates, name+" = excluded."+name)
		}
	}
	query := `INSERT INTO ` + spec.name + ` (` + strings.Join(names, ", ") + `) VALUES (` + strings.TrimSuffix(strings.Repeat("?, ", len(names)), ", ") + `) ON CONFLICT(` + keyColumn + `) DO `
	if len(updates) == 0 {
		query += `NOTHING`
	} else {
		query += `UPDATE SET ` + strings.Join(updates, ", ")
	}
	_, err := tx.Exec(query, values...)
	return err
}

func tableColumns(tx *sql.Tx, table string) (map[string]bool, error) {
	rows, err := tx.Query(`SELECT name FROM pragma_table_info(?)`, table)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	names := map[string]bool{}
	for rows.Next() {
		var name string
		if err := rows.Scan(&name); err != nil {
			return nil, err
		}
		names[name] = true
	}
	if len(names) == 0 {
		return nil, errors.New("no columns for " + table)
	}
	return names, rows.Err()
}

func jsonList(values []string) string {
	if values == nil {
		return "[]"
	}
	encoded, _ := json.Marshal(values)
	return string(encoded)
}

func (s *Store) SessionCopy(session protocol.SessionID) ([]protocol.CopyRow, error) {
	return s.home.SessionCopy(session)
}

func (s *Store) LaunchCopy(session protocol.SessionID, terminal protocol.TerminalID) ([]protocol.CopyRow, error) {
	return s.home.LaunchCopy(session, terminal)
}

func (s *Store) RequeueOutpostCopy(host string) error {
	return s.home.RequeueOutpostCopy(host)
}

func (s *Store) SessionHost(id protocol.SessionID) (host string, copied, known bool) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if session, copied := s.openSessionLocked(id); session != nil {
		return protocol.Deref(session.Host), copied, true
	}
	if s.home.db == nil {
		return "", false, false
	}
	if mdb := s.mirror.activeDBLocked(); mdb != nil {
		if err := mdb.QueryRow(`SELECT host FROM sessions WHERE id = ?`, id).Scan(&host); err == nil {
			return host, true, true
		}
	}
	if err := s.home.db.QueryRow(`SELECT host FROM sessions WHERE id = ?`, id).Scan(&host); err != nil {
		return "", false, false
	}
	return host, false, true
}

func transactWritingCopies(ctx context.Context, db *sql.DB, apply func(*sql.Tx) error) error {
	conn, err := db.Conn(ctx)
	if err != nil {
		return err
	}
	defer conn.Close()
	if err := conn.Raw(func(raw any) error { raw.(*sqliteConnection).writesCopies = true; return nil }); err != nil {
		return err
	}
	defer conn.Raw(func(raw any) error { raw.(*sqliteConnection).writesCopies = false; return nil })
	tx, err := conn.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err := apply(tx); err != nil {
		return err
	}
	return tx.Commit()
}

func (s *Store) reloadSettingsLocked() error {
	copies, err := s.home.reloadSettingsLocked()
	if err != nil {
		return err
	}
	if err := s.machine.ReloadSettings(); err != nil {
		return err
	}
	if s.mirror.db != nil {
		return s.mirror.reloadStateLocked()
	}
	s.mirror.setLegacyCopiesLocked(copies)
	return nil
}
