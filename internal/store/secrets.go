package store

import (
	"database/sql"
	"errors"
	"fmt"

	"github.com/victorarias/attn/internal/setting"
)

func (s *Store) Secret(key string) (string, error) {
	if s.db == nil {
		return "", errors.New("settings database is unavailable")
	}
	var value string
	err := s.db.QueryRow(`SELECT value FROM secrets WHERE key = ?`, key).Scan(&value)
	if errors.Is(err, sql.ErrNoRows) {
		return "", nil
	}
	if err != nil {
		return "", fmt.Errorf("read secret %q: %w", key, err)
	}
	return value, nil
}

func (s *Store) SetSecret(key, value string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return errors.New("settings database is unavailable")
	}
	shown := ""
	if value != "" {
		shown = setting.SecretSet
	}
	tx, err := s.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if value == "" {
		_, err = tx.Exec(`DELETE FROM secrets WHERE key = ?`, key)
	} else {
		_, err = tx.Exec(`INSERT INTO secrets (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value`, key, value)
	}
	if err != nil {
		return fmt.Errorf("set secret %q: %w", key, err)
	}
	if _, err := tx.Exec(`INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)`, key, shown); err != nil {
		return fmt.Errorf("set setting %q: %w", key, err)
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("set secret %q: %w", key, err)
	}
	s.settings[key] = shown
	return nil
}
