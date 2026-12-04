package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"sync/atomic"
	"time"

	"github.com/victorarias/attn/internal/keychain"
	"github.com/victorarias/attn/internal/setting"
)

// A healthy macOS Keychain or unlocked Linux Secret Service answers in milliseconds; 5 s is a tripwire
// for a locked or headless prompt nobody answers, so boot and bridge finish never hang.
const movedSecretKeychainTimeout = 5 * time.Second

// KeepSecretsInKeychainOf has the store keep secrets in this machine's keychain, in the items of daemonID, whenever
// it finds one. Until it is called the store keeps them in its database.
func (s *Store) KeepSecretsInKeychainOf(daemonID string) {
	s.keychainOf = daemonID
}

func (s *Store) KeychainDaemonID() string {
	return s.keychainOf
}

func ReadSecretInKeychain(daemonID, key string) (string, error) {
	k, found := keychainOf(daemonID)
	if !found {
		return "", fmt.Errorf("%s is in the keychain, and attn finds no keychain on this machine", key)
	}
	return k.Get(key)
}

func (s *Store) keychain() (keychain.Keychain, bool) {
	return keychainOf(s.keychainOf)
}

func keychainOf(daemonID string) (keychain.Keychain, bool) {
	if daemonID == "" {
		return keychain.Keychain{}, false
	}
	return keychain.Find(daemonID)
}

// ForgetSecretsInKeychain deletes every secret this machine's keychain holds in the items of daemonID. A target that
// rolls back a move it took, or an old home once its move is done, runs it: an outpost holds no home secrets.
func ForgetSecretsInKeychain(daemonID string) error {
	if daemonID == "" {
		return nil
	}
	ctx, cancel := context.WithTimeout(context.Background(), movedSecretKeychainTimeout)
	defer cancel()
	done := make(chan error, 1)
	go func() {
		k, found := keychainOf(daemonID)
		if !found {
			done <- nil
			return
		}
		var refused []error
		for _, s := range setting.All() {
			if s.Kind != setting.Secret {
				continue
			}
			if err := k.Delete(s.Key); err != nil {
				refused = append(refused, fmt.Errorf("the keychain refused to delete %s: %w", s.Key, err))
			}
		}
		done <- errors.Join(refused...)
	}()
	select {
	case err := <-done:
		return err
	case <-ctx.Done():
		return fmt.Errorf("the keychain did not answer within %s: %w", movedSecretKeychainTimeout, ctx.Err())
	}
}

// Secret reads a secret's value from the store that holds it. A keychain read can wait on the keychain for as long as
// it takes to answer, so call it only off any path that must not wait.
func (s *Store) Secret(key string) (string, error) {
	switch s.GetSetting(key) {
	case "":
		return "", nil
	case setting.SecretInKeychain:
		return ReadSecretInKeychain(s.keychainOf, key)
	}
	s.mu.RLock()
	defer s.mu.RUnlock()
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

func (s *Store) secretWritable() error {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		return errors.New("settings database is unavailable")
	}
	if s.writes != nil && s.writes.documents.fenced.Load() {
		return ErrFenced
	}
	return nil
}

// SetSecret stores a secret in this machine's keychain when the store finds one, and in its database otherwise, and
// answers what settings show for it. An empty value clears the secret from the store that holds it. A keychain that
// refuses the write refuses the set, and the database keeps what it had.
func (s *Store) SetSecret(key, value string) (string, error) {
	s.secretWrites.Lock()
	defer s.secretWrites.Unlock()
	if err := s.secretWritable(); err != nil {
		return "", err
	}
	k, found := s.keychain()
	switch {
	case value == "":
		if s.GetSetting(key) == setting.SecretInKeychain {
			if !found {
				return "", fmt.Errorf("%s is in the keychain, and attn finds no keychain on this machine to delete it from", key)
			}
			if err := k.Delete(key); err != nil {
				return "", fmt.Errorf("the keychain refused to delete %s: %w", key, err)
			}
		}
		return "", s.writeSecret(key, "", "")
	case found:
		if err := k.Set(key, value); err != nil {
			return "", fmt.Errorf("the keychain refused %s: %w", key, err)
		}
		if err := s.writeSecret(key, "", setting.SecretInKeychain); err != nil {
			return "", err
		}
		return setting.SecretInKeychain, nil
	default:
		if s.GetSetting(key) == setting.SecretInKeychain {
			return "", fmt.Errorf("%s is in the keychain, and attn finds no keychain on this machine to replace it", key)
		}
		if err := s.writeSecret(key, value, setting.SecretInDatabase); err != nil {
			return "", err
		}
		return setting.SecretInDatabase, nil
	}
}

func (s *Store) writeSecret(key, inDatabase, shown string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return errors.New("settings database is unavailable")
	}
	if s.writes != nil && s.writes.documents.fenced.Load() {
		return ErrFenced
	}
	tx, err := s.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if inDatabase == "" {
		_, err = tx.Exec(`DELETE FROM secrets WHERE key = ?`, key)
	} else {
		_, err = tx.Exec(`INSERT INTO secrets (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value`, key, inDatabase)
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

// carryKeychainSecrets writes into the database at path the value of each secret this home keeps in its keychain, so
// the copy holds every secret of the home.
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

// keepMovedSecrets stores each secret of a moved home by where this machine keeps secrets: the keychain of daemonID
// when it finds one and it answers in time, otherwise the database the home moved in.
func keepMovedSecrets(ctx context.Context, tx *sql.Tx, daemonID string, logf func(string, ...any)) error {
	rows, err := tx.Query(`SELECT key, value FROM main.secrets`)
	if err != nil {
		return err
	}
	moved := map[string]string{}
	for rows.Next() {
		var key, value string
		if err := rows.Scan(&key, &value); err != nil {
			rows.Close()
			return err
		}
		moved[key] = value
	}
	rows.Close()
	if err := rows.Err(); err != nil || len(moved) == 0 {
		return err
	}
	skipKeychain := daemonID == ""
	for key, value := range moved {
		shown := setting.SecretInDatabase
		if !skipKeychain {
			stored, found, err := setMovedSecretInKeychain(ctx, daemonID, key, value)
			switch {
			case err != nil:
				if logf != nil {
					logf("home move: keeping secret %s in attn database because the keychain did not take it: %v", key, err)
				}
				if errors.Is(err, context.DeadlineExceeded) || errors.Is(err, context.Canceled) {
					skipKeychain = true
				}
			case !found:
				skipKeychain = true
			case stored:
				if _, err := tx.Exec(`DELETE FROM main.secrets WHERE key = ?`, key); err != nil {
					return err
				}
				shown = setting.SecretInKeychain
			}
		}
		if _, err := tx.Exec(`UPDATE main.settings SET value = ? WHERE key = ? AND copied_from = ''`, shown, key); err != nil {
			return err
		}
	}
	return nil
}

func setMovedSecretInKeychain(ctx context.Context, daemonID, key, value string) (stored, found bool, err error) {
	ctx, cancel := context.WithTimeout(ctx, movedSecretKeychainTimeout)
	defer cancel()
	type outcome struct {
		stored bool
		found  bool
		err    error
	}
	var claimed atomic.Bool
	done := make(chan outcome, 1)
	go func() {
		k, ok := keychainOf(daemonID)
		if !ok {
			if claimed.CompareAndSwap(false, true) {
				done <- outcome{}
			}
			return
		}
		if err := k.Set(key, value); err != nil {
			if claimed.CompareAndSwap(false, true) {
				done <- outcome{found: true, err: err}
			}
			return
		}
		if !claimed.CompareAndSwap(false, true) {
			_ = k.Delete(key)
			return
		}
		done <- outcome{stored: true, found: true}
	}()
	select {
	case result := <-done:
		return result.stored, result.found, result.err
	case <-ctx.Done():
		if claimed.CompareAndSwap(false, true) {
			return false, true, fmt.Errorf("timed out waiting for keychain: %w", ctx.Err())
		}
		result := <-done
		return result.stored, result.found, result.err
	}
}
