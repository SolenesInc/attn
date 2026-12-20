package store

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"slices"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

var copyKeys = map[protocol.CopyTable]string{
	protocol.CopyTableSessions:         "id",
	protocol.CopyTableTerminalBindings: "terminal_id",
	protocol.CopyTableSettings:         "key",
	protocol.CopyTableApprovalRules:    "id",
}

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
	return s.writes.outbox.wait()
}

// OutboxBatch reads host's pending copy changes in the order they were written, as the current rows or
// their deletions, up to budget bytes of encoded rows. A binding carries its session's row, so the outpost
// never holds a binding without its session.
func (s *Store) OutboxBatch(host string, budget int) (OutboxBatch, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	seq, err := copySeq(s.db)
	if err != nil {
		return OutboxBatch{}, err
	}
	entries, err := queryOutbox(s.db, host)
	if err != nil {
		return OutboxBatch{}, err
	}
	var batch OutboxBatch
	size := len("[]")
	carried := map[string]bool{}
	for _, entry := range entries {
		rows, err := currentCopyRows(s.db, host, entry, carried)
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
		row, err := copyRow(db, entry.table, entry.key, `SELECT * FROM settings WHERE key = ? AND copied_from = ''`, entry.key)
		return []protocol.CopyRow{row}, err
	case protocol.CopyTableSessions:
		row, err := copyRow(db, entry.table, entry.key, `SELECT * FROM sessions WHERE id = ? AND host = ? AND closed_at = ''`, entry.key, host)
		return []protocol.CopyRow{row}, err
	case protocol.CopyTableApprovalRules:
		row, err := copyRow(db, entry.table, entry.key, `SELECT * FROM approval_rules WHERE id = ? AND copied_from = ''`, entry.key)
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
	encoded, err := json.Marshal(ids)
	if err != nil {
		return err
	}
	_, err = s.db.Exec(`DELETE FROM outpost_outbox WHERE id IN (SELECT value FROM json_each(?))`, string(encoded))
	return err
}

func (s *Store) ApplyCopy(ctx context.Context, home string, rows []protocol.CopyRow) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if err := ctx.Err(); err != nil {
		return err
	}
	rows = slices.DeleteFunc(slices.Clone(rows), func(row protocol.CopyRow) bool {
		return row.Table == protocol.CopyTableSessions && row.Seq < s.copiedSessionSeq[row.Key]
	})
	settingsChanged := false
	err := transactWritingCopies(ctx, s.db, func(tx *sql.Tx) error {
		var err error
		var sessions, bindings, settings, rules []protocol.CopyRow
		var deleted []string
		for _, row := range rows {
			switch {
			case row.Table == protocol.CopyTableSessions && row.Columns == nil:
				deleted = append(deleted, row.Key)
			case row.Table == protocol.CopyTableSessions:
				row.Columns["copied_from"] = home
				sessions = append(sessions, row)
			case row.Table == protocol.CopyTableTerminalBindings:
				bindings = append(bindings, row)
			case row.Table == protocol.CopyTableSettings:
				settingsChanged = true
				if setting.ClassOf(row.Key) != setting.Home {
					return fmt.Errorf("cannot copy machine setting %s", row.Key)
				}
				if row.Columns != nil {
					row.Columns["copied_from"] = home
				}
				settings = append(settings, row)
			case row.Table == protocol.CopyTableApprovalRules:
				if row.Columns != nil {
					row.Columns["copied_from"] = home
				}
				rules = append(rules, row)
			default:
				return fmt.Errorf("copy row names unknown table %q", row.Table)
			}
		}
		columns := map[protocol.CopyTable]map[string]bool{}
		for table := range copyKeys {
			if columns[table], err = tableColumns(tx, string(table)); err != nil {
				return err
			}
		}
		if s.copyEndsAnalyticsGenerationLocked(settings, home) {
			if _, err := clearAnalyticsOutbox(tx); err != nil {
				return err
			}
		}
		for _, row := range slices.Concat(sessions, bindings, settings, rules) {
			if row.Columns == nil {
				switch row.Table {
				case protocol.CopyTableSettings:
					_, err = tx.Exec(`DELETE FROM settings WHERE key = ? AND copied_from = ?`, row.Key, home)
				case protocol.CopyTableApprovalRules:
					_, err = tx.Exec(`DELETE FROM approval_rules WHERE id = ? AND copied_from = ?`, row.Key, home)
				default:
					_, err = tx.Exec(`DELETE FROM terminal_bindings WHERE terminal_id = ?`, row.Key)
				}
			} else {
				err = upsertCopyRow(tx, row, columns[row.Table])
			}
			if err != nil {
				return fmt.Errorf("apply copy of %s %s: %w", row.Table, row.Key, err)
			}
		}
		for _, id := range deleted {
			if err := s.saveUnsavedSessionCostTx(tx, protocol.SessionID(id)); err != nil {
				return err
			}
			var exists bool
			if err := tx.QueryRow(`SELECT EXISTS(SELECT 1 FROM sessions WHERE id = ? AND copied_from = ?)`, id, home).Scan(&exists); err != nil {
				return err
			}
			if exists {
				if err := finalizeSessionCostTx(tx, protocol.SessionID(id)); err != nil {
					return err
				}
			}
		}
		if err := deleteCopiedSessions(tx, `copied_from = ? AND id IN (SELECT value FROM json_each(?))`, home, jsonList(deleted)); err != nil {
			return err
		}
		pausepoint.At(pausepoint.CopyBatchStaged)
		return nil
	})
	if err != nil {
		return err
	}
	for _, row := range rows {
		if row.Table != protocol.CopyTableSessions {
			continue
		}
		if row.Seq > s.copiedSessionSeq[row.Key] {
			s.copiedSessionSeq[row.Key] = row.Seq
		}
		if row.Columns == nil {
			s.forgetSessionCost(protocol.SessionID(row.Key))
		}
	}
	if settingsChanged {
		if err := s.reloadSettingsLocked(); err != nil {
			return err
		}
	}
	s.announceTerminalBindingsLocked()
	return nil
}

func (s *Store) copyEndsAnalyticsGenerationLocked(settings []protocol.CopyRow, home string) bool {
	return slices.ContainsFunc(settings, func(row protocol.CopyRow) bool {
		if row.Key != setting.AnalyticsSubjectSecret.Key && row.Key != setting.AnalyticsClearedAt.Key {
			return false
		}
		value, _ := row.Columns["value"].(string)
		return value != s.homeSettingLocked(row.Key, home)
	})
}

func (s *Store) StartCopyOrder() {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.copiedSessionSeq = make(map[string]int)
}

func (s *Store) DropCopyNotFrom(home string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	var removed []protocol.SessionID
	err := transactWritingCopies(context.Background(), s.db, func(tx *sql.Tx) error {
		rows, err := tx.Query(`SELECT session_id FROM session_runtime WHERE home_id != '' AND home_id != ?
			UNION SELECT id FROM sessions WHERE copied_from != '' AND (copied_from != ? OR closed_at != '')`, home, home)
		if err != nil {
			return err
		}
		for rows.Next() {
			var id protocol.SessionID
			if err := rows.Scan(&id); err != nil {
				rows.Close()
				return err
			}
			removed = append(removed, id)
		}
		err = rows.Err()
		rows.Close()
		if err != nil {
			return err
		}
		if _, err := tx.Exec(`DELETE FROM session_runtime WHERE home_id != '' AND home_id != ?`, home); err != nil {
			return err
		}
		if _, err := tx.Exec(`DELETE FROM session_runtime WHERE session_id IN (SELECT id FROM sessions WHERE copied_from != '' AND (copied_from != ? OR closed_at != ''))`, home); err != nil {
			return err
		}
		if err := deleteCopiedSessions(tx, `copied_from != '' AND (copied_from != ? OR closed_at != '')`, home); err != nil {
			return err
		}
		if _, err := tx.Exec(`DELETE FROM approval_rules WHERE copied_from != '' AND copied_from != ?`, home); err != nil {
			return err
		}
		_, err = tx.Exec(`DELETE FROM settings WHERE copied_from != '' AND copied_from != ?`, home)
		return err
	})
	if err != nil {
		return err
	}
	for _, id := range removed {
		s.forgetSessionCost(id)
	}
	if err := s.reloadSettingsLocked(); err != nil {
		return err
	}
	s.announceTerminalBindingsLocked()
	return nil
}

func (s *Store) AdoptCopySource(from, to string) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	var adopted int64
	err := transactWritingCopies(context.Background(), s.db, func(tx *sql.Tx) error {
		for _, update := range []string{
			`UPDATE sessions SET copied_from = ? WHERE copied_from = ?`,
			`UPDATE settings SET copied_from = ? WHERE copied_from = ?`,
			`UPDATE approval_rules SET copied_from = ? WHERE copied_from = ?`,
			`UPDATE session_runtime SET home_id = ? WHERE home_id = ?`,
		} {
			result, err := tx.Exec(update, to, from)
			if err != nil {
				return err
			}
			rows, err := result.RowsAffected()
			if err != nil {
				return err
			}
			adopted += rows
		}
		return nil
	})
	if err != nil || adopted == 0 {
		return false, err
	}
	return true, s.reloadSettingsLocked()
}

func deleteCopiedSessions(tx *sql.Tx, where string, args ...any) error {
	selected := `SELECT id FROM sessions WHERE ` + where
	for _, table := range append([]string{"terminal_bindings"}, sessionOwnedTables...) {
		if table == "session_runtime" {
			if err := settleOwedTurnsTx(tx, time.Now().UTC().Format(sortableTimeFormat), selected, args...); err != nil {
				return fmt.Errorf("settle copied turns: %w", err)
			}
			if _, err := tx.Exec(`UPDATE session_runtime SET home_id = (SELECT copied_from FROM sessions WHERE id = session_id) WHERE session_id IN (`+selected+`)`, args...); err != nil {
				return err
			}
			continue
		}
		if _, err := tx.Exec(`DELETE FROM `+table+` WHERE session_id IN (`+selected+`)`, args...); err != nil {
			return fmt.Errorf("drop copied %s: %w", table, err)
		}
	}
	if _, err := tx.Exec(`DELETE FROM sessions WHERE `+where, args...); err != nil {
		return fmt.Errorf("drop copied sessions: %w", err)
	}
	return nil
}

func upsertCopyRow(tx *sql.Tx, row protocol.CopyRow, known map[string]bool) error {
	keyColumn := copyKeys[row.Table]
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
	conflict := keyColumn
	if row.Table == protocol.CopyTableSettings {
		conflict += ", copied_from"
	}
	query := `INSERT INTO ` + string(row.Table) + ` (` + strings.Join(names, ", ") + `) VALUES (` + strings.TrimSuffix(strings.Repeat("?, ", len(names)), ", ") + `) ON CONFLICT(` + conflict + `) DO `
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
	s.mu.RLock()
	defer s.mu.RUnlock()
	seq, err := copySeq(s.db)
	if err != nil {
		return nil, err
	}
	row, err := copyRow(s.db, protocol.CopyTableSessions, string(session), `SELECT * FROM sessions WHERE id = ? AND closed_at = ''`, session)
	if err != nil {
		return nil, err
	}
	row.Seq = seq
	return []protocol.CopyRow{row}, nil
}

func (s *Store) LaunchCopy(session protocol.SessionID, terminal protocol.TerminalID) ([]protocol.CopyRow, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	seq, err := copySeq(s.db)
	if err != nil {
		return nil, err
	}
	row, err := copyRow(s.db, protocol.CopyTableSessions, string(session), `SELECT * FROM sessions WHERE id = ? AND closed_at = ''`, session)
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

func (s *Store) RequeueOutpostCopy(host string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.db.Begin()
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
	if _, err = tx.Exec(`INSERT INTO outpost_outbox(host,tbl,key) SELECT ?, 'settings', key FROM settings WHERE copied_from = '' AND attn_home_setting(key) ON CONFLICT(host,tbl,key) DO NOTHING`, host); err != nil {
		return err
	}
	if _, err = tx.Exec(`INSERT INTO outpost_outbox(host,tbl,key) SELECT ?, 'approval_rules', id FROM approval_rules WHERE copied_from = '' ON CONFLICT(host,tbl,key) DO NOTHING`, host); err != nil {
		return err
	}
	if err = tx.Commit(); err != nil {
		return err
	}
	return nil
}

func (s *Store) SessionHost(id protocol.SessionID) (host string, copied, known bool) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if session, copied := s.openSessionLocked(id); session != nil {
		return protocol.Deref(session.Host), copied, true
	}
	if s.db == nil {
		return "", false, false
	}
	var origin string
	if err := s.db.QueryRow(`SELECT host,copied_from FROM sessions WHERE id = ?`, id).Scan(&host, &origin); err != nil {
		return "", false, false
	}
	return host, origin != "", true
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
	settings, copies, err := readSettings(s.db)
	if err != nil {
		return err
	}
	s.settings, s.settingCopies = settings, copies
	return nil
}
