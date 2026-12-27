package store

import (
	"database/sql"
	"sync"
)

type MachineStore struct {
	mu        sync.RWMutex
	db        *sql.DB
	fallback  *sql.DB
	machineID string
	settings  map[string]string
}

func (m *MachineStore) HasOwnDB() bool {
	return m != nil && m.db != nil
}

func (m *MachineStore) HandlesSetting(key string) bool {
	return m.HasOwnDB() && isMachineSetting(key)
}

func (m *MachineStore) MachineID() string {
	if m == nil {
		return ""
	}
	return m.machineID
}

func (m *MachineStore) Close() error {
	if m == nil || m.db == nil || m.db == m.fallback {
		return nil
	}
	return m.db.Close()
}

func (m *MachineStore) GetSetting(key string) (string, bool) {
	if m == nil {
		return "", false
	}
	m.mu.RLock()
	defer m.mu.RUnlock()
	val, ok := m.settings[key]
	return val, ok
}
