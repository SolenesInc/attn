package store

import (
	"database/sql"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
)

const clientLastUsedInterval = 60 * time.Second

var ErrPairedSenderNameTaken = errors.New("a paired sender already has this name")

type Client struct {
	ID         string
	ProfileID  string
	Name       string
	Kind       string
	CreatedAt  string
	LastUsedAt string
	RevokedAt  string
}

type PairedSender struct {
	protocol.PairedSender
	ProfileID string
}

func (s *Store) Clients(profileID, kind string) ([]Client, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	var (
		rows *sql.Rows
		err  error
	)
	if kind == "" {
		rows, err = s.home.db.Query(`SELECT id, profile_id, name, kind, created_at, last_used_at, revoked_at FROM clients WHERE profile_id = ? AND revoked_at = '' ORDER BY created_at, id`, profileID)
	} else {
		rows, err = s.home.db.Query(`SELECT id, profile_id, name, kind, created_at, last_used_at, revoked_at FROM clients WHERE profile_id = ? AND kind = ? AND revoked_at = '' ORDER BY created_at, id`, profileID, kind)
	}
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	clients := []Client{}
	for rows.Next() {
		var c Client
		if err := rows.Scan(&c.ID, &c.ProfileID, &c.Name, &c.Kind, &c.CreatedAt, &c.LastUsedAt, &c.RevokedAt); err != nil {
			return nil, err
		}
		clients = append(clients, c)
	}
	return clients, rows.Err()
}

func (s *Store) AddClient(client Client, tokenHash string, facts ...BusEvent) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, err := tx.Exec(`INSERT INTO clients(id, profile_id, name, kind, token_hash, created_at) VALUES(?,?,?,?,?,?)`, client.ID, client.ProfileID, client.Name, client.Kind, tokenHash, client.CreatedAt); err != nil {
		if strings.Contains(err.Error(), "clients.name") {
			return fmt.Errorf("%w: %q", ErrPairedSenderNameTaken, client.Name)
		}
		return err
	}
	if _, err := appendBusEventsWith(tx, facts, stepclock.Process().Wall()); err != nil {
		return err
	}
	return tx.Commit()
}

func (s *Store) ClientNameTaken(profileID, name string) (bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	var id string
	err := s.home.db.QueryRow(`SELECT id FROM clients WHERE profile_id = ? AND name = ? AND revoked_at = ''`, profileID, name).Scan(&id)
	if err == sql.ErrNoRows {
		return false, nil
	}
	return err == nil, err
}

func (s *Store) UseClient(tokenHash, kind string, at time.Time) (*Client, error) {
	var c Client
	s.mu.RLock()
	err := s.home.db.QueryRow(`SELECT id, profile_id, name, kind, created_at, last_used_at, revoked_at FROM clients WHERE token_hash = ? AND kind = ? AND revoked_at = ''`, tokenHash, kind).Scan(&c.ID, &c.ProfileID, &c.Name, &c.Kind, &c.CreatedAt, &c.LastUsedAt, &c.RevokedAt)
	s.mu.RUnlock()
	if err == sql.ErrNoRows {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	needsUpdate := c.LastUsedAt == ""
	if !needsUpdate {
		if last, parseErr := time.Parse(time.RFC3339, c.LastUsedAt); parseErr != nil || at.Sub(last) >= clientLastUsedInterval {
			needsUpdate = true
		}
	}
	if needsUpdate {
		used := at.UTC().Format(time.RFC3339)
		s.mu.Lock()
		result, err := s.home.db.Exec(`UPDATE clients SET last_used_at = ? WHERE id = ? AND revoked_at = ''`, used, c.ID)
		s.mu.Unlock()
		if err != nil {
			return nil, err
		}
		n, err := result.RowsAffected()
		if err != nil {
			return nil, err
		}
		if n == 0 {
			return nil, nil
		}
		c.LastUsedAt = used
	}
	return &c, nil
}

func (s *Store) RevokeClient(profileID, idOrName, kind string, facts ...BusEvent) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return false, err
	}
	defer tx.Rollback()
	now := stepclock.Process().Wall().UTC().Format(time.RFC3339)
	var result sql.Result
	if kind == "" {
		result, err = tx.Exec(`UPDATE clients SET token_hash = NULL, revoked_at = ? WHERE profile_id = ? AND (id = ? OR name = ?) AND revoked_at = ''`, now, profileID, idOrName, idOrName)
	} else {
		result, err = tx.Exec(`UPDATE clients SET token_hash = NULL, revoked_at = ? WHERE profile_id = ? AND kind = ? AND (id = ? OR name = ?) AND revoked_at = ''`, now, profileID, kind, idOrName, idOrName)
	}
	if err != nil {
		return false, err
	}
	n, err := result.RowsAffected()
	if err != nil {
		return false, err
	}
	if n > 0 {
		if _, err := appendBusEventsWith(tx, facts, stepclock.Process().Wall()); err != nil {
			return false, err
		}
	}
	if err := tx.Commit(); err != nil {
		return false, err
	}
	return n > 0, nil
}

func (s *Store) RevokeAllClients(profileID, kind string, facts ...BusEvent) (int, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return 0, err
	}
	defer tx.Rollback()
	now := stepclock.Process().Wall().UTC().Format(time.RFC3339)
	var result sql.Result
	if kind == "" {
		result, err = tx.Exec(`UPDATE clients SET token_hash = NULL, revoked_at = ? WHERE profile_id = ? AND revoked_at = ''`, now, profileID)
	} else {
		result, err = tx.Exec(`UPDATE clients SET token_hash = NULL, revoked_at = ? WHERE profile_id = ? AND kind = ? AND revoked_at = ''`, now, profileID, kind)
	}
	if err != nil {
		return 0, err
	}
	n, err := result.RowsAffected()
	if err != nil {
		return 0, err
	}
	if n > 0 {
		if _, err := appendBusEventsWith(tx, facts, stepclock.Process().Wall()); err != nil {
			return 0, err
		}
	}
	if err := tx.Commit(); err != nil {
		return 0, err
	}
	return int(n), nil
}

func (s *Store) DeleteClient(profileID, id string, facts ...BusEvent) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return false, err
	}
	defer tx.Rollback()
	result, err := tx.Exec(`DELETE FROM clients WHERE profile_id = ? AND id = ?`, profileID, id)
	if err != nil {
		return false, err
	}
	n, err := result.RowsAffected()
	if err != nil {
		return false, err
	}
	if n > 0 {
		if _, err := appendBusEventsWith(tx, facts, stepclock.Process().Wall()); err != nil {
			return false, err
		}
	}
	if err := tx.Commit(); err != nil {
		return false, err
	}
	return n > 0, nil
}

func (s *Store) ClientName(id string) (string, bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	var name string
	err := s.home.db.QueryRow(`SELECT name FROM clients WHERE id = ?`, id).Scan(&name)
	if err == sql.ErrNoRows {
		return "", false, nil
	}
	if err != nil {
		return "", false, err
	}
	return name, true, nil
}

func (s *Store) ClientTokenLive(tokenHash, kind string) (bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	var live bool
	err := s.home.db.QueryRow(`SELECT EXISTS(SELECT 1 FROM clients WHERE token_hash = ? AND kind = ? AND revoked_at = '')`, tokenHash, kind).Scan(&live)
	return live, err
}

func (s *Store) UsePairedSender(tokenHash string, at time.Time) (*PairedSender, error) {
	c, err := s.UseClient(tokenHash, "sender", at)
	if err != nil || c == nil {
		return nil, err
	}
	p := PairedSender{
		PairedSender: protocol.PairedSender{ID: c.ID, Name: c.Name, CreatedAt: c.CreatedAt},
		ProfileID:    c.ProfileID,
	}
	if c.LastUsedAt != "" {
		p.LastUsedAt = protocol.Ptr(c.LastUsedAt)
	}
	return &p, nil
}

func (s *Store) HasPairedSenders() (bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	var exists bool
	err := s.home.db.QueryRow(`SELECT EXISTS(SELECT 1 FROM clients WHERE kind = 'sender' AND revoked_at = '')`).Scan(&exists)
	return exists, err
}
