package store

import (
	"database/sql"
	"sync"
	"sync/atomic"

	"github.com/victorarias/attn/internal/protocol"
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

func (m *MirrorStore) activeDBLocked() *sql.DB {
	if m == nil || !m.hasData.Load() || m.db == nil {
		return nil
	}
	return m.db
}

func (m *MirrorStore) hasSessionLocked(id protocol.SessionID) bool {
	return m != nil && m.hasData.Load() && m.sessions[id]
}

func (m *MirrorStore) sessionDBLocked(id protocol.SessionID) *sql.DB {
	if m.hasSessionLocked(id) && m.db != nil {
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
