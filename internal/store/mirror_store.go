package store

import (
	"context"
	"database/sql"
	"fmt"
	"slices"
	"sync"
	"sync/atomic"

	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

type mirrorStoreHooks struct {
	saveUnsavedSessionCostTx func(tx *sql.Tx, id protocol.SessionID) error
	forgetSessionCost        func(id protocol.SessionID)
	clearAnalyticsOutbox     func() error
	homeSettingLocked        func(key, home string) string
	announceTerminalBindings func()
}

type MirrorStore struct {
	mu               *sync.RWMutex
	db               *sql.DB
	homeDBPath       string
	durable          bool
	writes           *tableWrites
	hasData          atomic.Bool
	homeID           string
	sessions         map[protocol.SessionID]bool
	runtimes         map[protocol.SessionID]bool
	settings         map[string]string
	legacyCopies     map[string]map[string]string
	copiedSessionSeq map[string]int
	hooks            mirrorStoreHooks
}

func (m *MirrorStore) Close() error {
	if m == nil || m.db == nil {
		return nil
	}
	return m.db.Close()
}

func (m *MirrorStore) Active() bool {
	if m == nil {
		return false
	}
	m.mu.RLock()
	defer m.mu.RUnlock()
	return m.activeDBLocked() != nil
}

func (m *MirrorStore) HomeID() string {
	if m == nil {
		return ""
	}
	m.mu.RLock()
	defer m.mu.RUnlock()
	return m.homeID
}

func (m *MirrorStore) HasSession(id protocol.SessionID) bool {
	if m == nil {
		return false
	}
	m.mu.RLock()
	defer m.mu.RUnlock()
	return m.hasSessionLocked(id)
}

func (m *MirrorStore) HasRuntime(id protocol.SessionID) bool {
	if m == nil {
		return false
	}
	m.mu.RLock()
	defer m.mu.RUnlock()
	return m.hasRuntimeLocked(id)
}

func (m *MirrorStore) activeDBLocked() *sql.DB {
	if m == nil || !m.hasData.Load() || m.db == nil {
		return nil
	}
	return m.db
}

func (m *MirrorStore) hasSessionLocked(id protocol.SessionID) bool {
	return m != nil && m.hasData.Load() && m.sessions[id]
}

func (m *MirrorStore) hasRuntimeLocked(id protocol.SessionID) bool {
	return m != nil && m.hasData.Load() && (m.sessions[id] || m.runtimes[id])
}

func (m *MirrorStore) sessionDBLocked(id protocol.SessionID) *sql.DB {
	if m.hasSessionLocked(id) && m.db != nil {
		return m.db
	}
	return nil
}

func (m *MirrorStore) runtimeDBLocked(id protocol.SessionID) *sql.DB {
	if m.hasRuntimeLocked(id) && m.db != nil {
		return m.db
	}
	return nil
}

func (m *MirrorStore) markRuntimeLocked(id protocol.SessionID) {
	if m == nil {
		return
	}
	if m.runtimes == nil {
		m.runtimes = make(map[protocol.SessionID]bool)
	}
	m.runtimes[id] = true
	m.hasData.Store(true)
}

func (m *MirrorStore) hasSettingLocked(key string) bool {
	if m == nil || m.homeID == "" {
		return false
	}
	_, ok := m.settings[key]
	return ok
}

func (m *MirrorStore) settingLocked(key, home string) string {
	if m == nil || home == "" {
		return ""
	}
	if m.db != nil {
		if m.homeID != home {
			return ""
		}
		return m.settings[key]
	}
	return m.legacyCopies[home][key]
}

func (m *MirrorStore) CopiedSetting(key, home string) string {
	if m == nil {
		return ""
	}
	m.mu.RLock()
	defer m.mu.RUnlock()
	return m.settingLocked(key, home)
}

func (m *MirrorStore) CopiedSettings(home string) map[string]string {
	if m == nil {
		return map[string]string{}
	}
	m.mu.RLock()
	defer m.mu.RUnlock()
	var src map[string]string
	if m.db != nil {
		if m.homeID == home {
			src = m.settings
		}
	} else {
		src = m.legacyCopies[home]
	}
	result := make(map[string]string, len(src))
	for key, value := range src {
		result[key] = value
	}
	return result
}

func (m *MirrorStore) ensureDBLocked() (*sql.DB, error) {
	if m.db != nil {
		return m.db, nil
	}
	path := ":memory:"
	if m.durable && m.homeDBPath != "" && m.homeDBPath != ":memory:" {
		path = MirrorDBPath(m.homeDBPath)
	}
	db, err := openMirrorDB(path, m.writes)
	if err != nil {
		return nil, err
	}
	m.db = db
	return db, nil
}

func (m *MirrorStore) reloadStateLocked() error {
	state, err := loadMirrorState(m.db)
	if err != nil {
		return err
	}
	m.homeID = state.homeID
	m.sessions = state.sessions
	m.runtimes = state.runtimeSessions
	m.settings = state.settings
	m.legacyCopies = nil
	m.hasData.Store(state.hasData)
	return nil
}

func (m *MirrorStore) setLegacyCopiesLocked(copies map[string]map[string]string) {
	m.legacyCopies = copies
}

func (m *MirrorStore) StartCopyOrder() {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.copiedSessionSeq = make(map[string]int)
}

func (m *MirrorStore) ApplyCopy(ctx context.Context, home string, rows []protocol.CopyRow) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	if err := ctx.Err(); err != nil {
		return err
	}
	mirrorDB, err := m.ensureDBLocked()
	if err != nil {
		return err
	}
	rows = slices.DeleteFunc(slices.Clone(rows), func(row protocol.CopyRow) bool {
		return row.Table == protocol.CopyTableSessions && row.Seq < m.copiedSessionSeq[row.Key]
	})
	var sessions, bindings, settings, rules []protocol.CopyRow
	var deleted []string
	for _, row := range rows {
		switch {
		case row.Table == protocol.CopyTableSessions && row.Columns == nil:
			deleted = append(deleted, row.Key)
		case row.Table == protocol.CopyTableSessions:
			sessions = append(sessions, row)
		case row.Table == protocol.CopyTableTerminalBindings:
			bindings = append(bindings, row)
		case row.Table == protocol.CopyTableSettings:
			if setting.ClassOf(row.Key) != setting.Home {
				return fmt.Errorf("cannot copy machine setting %s", row.Key)
			}
			settings = append(settings, row)
		case row.Table == protocol.CopyTableApprovalRules:
			rules = append(rules, row)
		default:
			return fmt.Errorf("copy row names unknown table %q", row.Table)
		}
	}
	resetAnalytics := m.copyEndsAnalyticsGenerationLocked(settings, home)

	tx, err := mirrorDB.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if home != "" {
		if _, err := tx.Exec(`INSERT OR REPLACE INTO mirror_meta (singleton, home_id) VALUES (1, ?)`, home); err != nil {
			return fmt.Errorf("record mirror home %s: %w", home, err)
		}
	}
	columns := map[protocol.CopyTable]map[string]bool{}
	for _, spec := range mirrorTableSpecs {
		if spec.copyTable == "" {
			continue
		}
		if columns[spec.copyTable], err = tableColumns(tx, spec.name); err != nil {
			return err
		}
	}
	for _, row := range slices.Concat(sessions, bindings, settings, rules) {
		spec, ok := mirrorSpecForCopyTable(row.Table)
		if !ok {
			return fmt.Errorf("apply copy of unknown table %q", row.Table)
		}
		if row.Columns == nil {
			_, err = tx.Exec(`DELETE FROM `+spec.name+` WHERE `+spec.primaryKey+` = ?`, row.Key)
		} else {
			err = upsertCopyRow(tx, spec, row, columns[row.Table])
		}
		if err != nil {
			return fmt.Errorf("apply copy of %s %s: %w", row.Table, row.Key, err)
		}
	}
	for _, id := range deleted {
		if m.hooks.saveUnsavedSessionCostTx != nil {
			if err := m.hooks.saveUnsavedSessionCostTx(tx, protocol.SessionID(id)); err != nil {
				return err
			}
		}
		var exists bool
		if err := tx.QueryRow(`SELECT EXISTS(SELECT 1 FROM sessions WHERE id = ?)`, id).Scan(&exists); err != nil {
			return err
		}
		if exists {
			if err := finalizeSessionCostTx(tx, protocol.SessionID(id)); err != nil {
				return err
			}
		}
	}
	if len(deleted) > 0 {
		if err := deleteMirroredSessionsTx(tx, `id IN (SELECT value FROM json_each(?))`, jsonList(deleted)); err != nil {
			return err
		}
	}
	pausepoint.At(pausepoint.CopyBatchStaged)
	if err := tx.Commit(); err != nil {
		return err
	}
	if resetAnalytics && m.hooks.clearAnalyticsOutbox != nil {
		if err := m.hooks.clearAnalyticsOutbox(); err != nil {
			return err
		}
	}
	for _, row := range rows {
		if row.Table != protocol.CopyTableSessions {
			continue
		}
		if row.Seq > m.copiedSessionSeq[row.Key] {
			m.copiedSessionSeq[row.Key] = row.Seq
		}
		if row.Columns == nil && m.hooks.forgetSessionCost != nil {
			m.hooks.forgetSessionCost(protocol.SessionID(row.Key))
		}
	}
	if err := m.reloadStateLocked(); err != nil {
		return err
	}
	if m.writes != nil {
		m.writes.sessions.Add(1)
	}
	if m.hooks.announceTerminalBindings != nil {
		m.hooks.announceTerminalBindings()
	}
	return nil
}

func (m *MirrorStore) copyEndsAnalyticsGenerationLocked(settings []protocol.CopyRow, home string) bool {
	if m.hooks.homeSettingLocked == nil {
		return false
	}
	return slices.ContainsFunc(settings, func(row protocol.CopyRow) bool {
		if row.Key != setting.AnalyticsSubjectSecret.Key && row.Key != setting.AnalyticsClearedAt.Key {
			return false
		}
		value, _ := row.Columns["value"].(string)
		return value != m.hooks.homeSettingLocked(row.Key, home)
	})
}

func (m *MirrorStore) DropCopyNotFrom(home string) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.db == nil {
		return nil
	}
	var removed []protocol.SessionID
	tx, err := m.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if home == "" || home != m.homeID {
		rows, err := tx.Query(`SELECT session_id FROM session_runtime UNION SELECT id FROM sessions`)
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
		if err := wipeMirrorTx(tx); err != nil {
			return err
		}
	} else {
		rows, err := tx.Query(`SELECT id FROM sessions WHERE closed_at != ''`)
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
		if _, err := tx.Exec(`DELETE FROM session_runtime WHERE session_id IN (SELECT id FROM sessions WHERE closed_at != '')`); err != nil {
			return err
		}
		if err := deleteMirroredSessionsTx(tx, `closed_at != ''`); err != nil {
			return err
		}
	}
	if err := tx.Commit(); err != nil {
		return err
	}
	if m.hooks.forgetSessionCost != nil {
		for _, id := range removed {
			m.hooks.forgetSessionCost(id)
		}
	}
	if err := m.reloadStateLocked(); err != nil {
		return err
	}
	if m.writes != nil {
		m.writes.sessions.Add(1)
	}
	if m.hooks.announceTerminalBindings != nil {
		m.hooks.announceTerminalBindings()
	}
	return nil
}

func (m *MirrorStore) AdoptCopySource(from, to string) (bool, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.db == nil || from == "" || m.homeID != from {
		return false, nil
	}
	result, err := m.db.Exec(`UPDATE mirror_meta SET home_id = ? WHERE singleton = 1 AND home_id = ?`, to, from)
	if err != nil {
		return false, err
	}
	adopted, err := result.RowsAffected()
	if err != nil || adopted == 0 {
		return false, err
	}
	return true, m.reloadStateLocked()
}
