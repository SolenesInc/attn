package store

import (
	"database/sql"
	"errors"
	"fmt"
	"log"
	"sync"
)

type MachineStore struct {
	mu        sync.RWMutex
	db        *sql.DB
	fallback  *sql.DB
	machineID string
	settings  map[string]string
}

func (m *MachineStore) sql() *sql.DB {
	if m == nil {
		return nil
	}
	if m.db != nil {
		return m.db
	}
	return m.fallback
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

func (m *MachineStore) execLog(query string, args ...any) {
	db := m.sql()
	if db == nil {
		return
	}
	if _, err := db.Exec(query, args...); err != nil {
		log.Printf("[store] machine exec error: %v (query: %.50s...)", err, query)
	}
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

func (m *MachineStore) AllSettings() map[string]string {
	if m == nil {
		return map[string]string{}
	}
	m.mu.RLock()
	defer m.mu.RUnlock()
	out := make(map[string]string, len(m.settings))
	for k, v := range m.settings {
		out[k] = v
	}
	return out
}

func (m *MachineStore) SetSetting(key, value string) error {
	if m == nil || m.db == nil {
		return errors.New("machine settings database is unavailable")
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	if _, err := m.db.Exec(`INSERT OR REPLACE INTO machine_settings (key, value) VALUES (?, ?)`, key, value); err != nil {
		return fmt.Errorf("set setting %q: %w", key, err)
	}
	if m.settings == nil {
		m.settings = make(map[string]string)
	}
	m.settings[key] = value
	return nil
}

func (m *MachineStore) DeleteSetting(key string) error {
	if m == nil || m.db == nil {
		return nil
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	if _, err := m.db.Exec(`DELETE FROM machine_settings WHERE key = ?`, key); err != nil {
		return err
	}
	delete(m.settings, key)
	return nil
}

func (m *MachineStore) ReloadSettings() error {
	if m == nil || m.db == nil {
		return nil
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	settings, err := readMachineSettings(m.db)
	if err != nil {
		return err
	}
	m.settings = settings
	return nil
}
