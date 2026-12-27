package store

import (
	"database/sql"
	"sync"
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

func (h *HomeStore) Close() error {
	if h == nil || h.db == nil {
		return nil
	}
	return h.db.Close()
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
