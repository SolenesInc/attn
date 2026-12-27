package store

import (
	"database/sql"
	"errors"
	"fmt"

	"github.com/victorarias/attn/internal/keychain"
	"github.com/victorarias/attn/internal/setting"
)

func ReadSecretInKeychain(daemonID, key string) (string, error) {
	k, found := keychainOf(daemonID)
	if !found {
		return "", fmt.Errorf("%s is in the keychain, and attn finds no keychain on this machine", key)
	}
	return k.Get(key)
}

func keychainOf(daemonID string) (keychain.Keychain, bool) {
	if daemonID == "" {
		return keychain.Keychain{}, false
	}
	return keychain.Find(daemonID)
}

func (s *Store) Secret(key string) (string, error) {
	switch s.GetSetting(key) {
	case "":
		return "", nil
	case setting.SecretInKeychain:
		return ReadSecretInKeychain(s.keychainOf, key)
	}
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return "", errors.New("settings database is unavailable")
	}
	var value string
	err := s.home.db.QueryRow(`SELECT value FROM secrets WHERE key = ?`, key).Scan(&value)
	if errors.Is(err, sql.ErrNoRows) {
		return "", nil
	}
	if err != nil {
		return "", fmt.Errorf("read secret %q: %w", key, err)
	}
	return value, nil
}

func (s *Store) carryKeychainSecrets(path string) error {
	var held []string
	for _, spec := range setting.All() {
		if spec.Kind == setting.Secret && s.GetSetting(spec.Key) == setting.SecretInKeychain {
			held = append(held, spec.Key)
		}
	}
	if len(held) == 0 {
		return nil
	}
	values := make(map[string]string, len(held))
	for _, key := range held {
		value, err := s.Secret(key)
		if err != nil {
			return err
		}
		values[key] = value
	}
	db, err := sql.Open("sqlite3", "file:"+path)
	if err != nil {
		return err
	}
	defer db.Close()
	for key, value := range values {
		if _, err := db.Exec(`INSERT INTO secrets (key, value) VALUES (?, ?)`, key, value); err != nil {
			return fmt.Errorf("carry secret %q: %w", key, err)
		}
	}
	return nil
}
