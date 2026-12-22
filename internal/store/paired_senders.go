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

var ErrPairedSenderNameTaken = errors.New("a paired sender already has this name")

type PairedSender struct {
	protocol.PairedSender
	ProfileID string
}

func (s *Store) PairedSenders(profileID string) ([]protocol.PairedSender, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	rows, err := s.home.db.Query(`SELECT id, name, created_at, last_used_at FROM paired_senders WHERE profile_id = ? ORDER BY created_at, id`, profileID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	senders := []protocol.PairedSender{}
	for rows.Next() {
		var p protocol.PairedSender
		var used string
		if err := rows.Scan(&p.ID, &p.Name, &p.CreatedAt, &used); err != nil {
			return nil, err
		}
		if used != "" {
			p.LastUsedAt = protocol.Ptr(used)
		}
		senders = append(senders, p)
	}
	return senders, rows.Err()
}

func (s *Store) AddPairedSender(sender PairedSender, tokenHash string, facts ...BusEvent) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, err := tx.Exec(`INSERT INTO paired_senders(id, profile_id, name, token_hash, created_at) VALUES(?,?,?,?,?)`, sender.ID, sender.ProfileID, sender.Name, tokenHash, sender.CreatedAt); err != nil {
		if strings.Contains(err.Error(), "paired_senders.name") {
			return fmt.Errorf("%w: %q", ErrPairedSenderNameTaken, sender.Name)
		}
		return err
	}
	if _, err := appendBusEventsWith(tx, facts, stepclock.Process().Wall()); err != nil {
		return err
	}
	return tx.Commit()
}

func (s *Store) PairedSenderNameTaken(profileID, name string) (bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	var id string
	err := s.home.db.QueryRow(`SELECT id FROM paired_senders WHERE profile_id = ? AND name = ?`, profileID, name).Scan(&id)
	if err == sql.ErrNoRows {
		return false, nil
	}
	return err == nil, err
}

func (s *Store) UsePairedSender(tokenHash string, at time.Time) (*PairedSender, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	var p PairedSender
	err := s.home.db.QueryRow(`SELECT id, profile_id, name, created_at FROM paired_senders WHERE token_hash = ?`, tokenHash).Scan(&p.ID, &p.ProfileID, &p.Name, &p.CreatedAt)
	if err == sql.ErrNoRows {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	used := at.UTC().Format(time.RFC3339)
	if _, err := s.home.db.Exec(`UPDATE paired_senders SET last_used_at = ? WHERE id = ?`, used, p.ID); err != nil {
		return nil, err
	}
	p.LastUsedAt = protocol.Ptr(used)
	return &p, nil
}

func (s *Store) RemovePairedSender(profileID, idOrName string, facts ...BusEvent) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return false, err
	}
	defer tx.Rollback()
	result, err := tx.Exec(`DELETE FROM paired_senders WHERE profile_id = ? AND (id = ? OR name = ?)`, profileID, idOrName, idOrName)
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

func (s *Store) HasPairedSenders() (bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	var exists bool
	err := s.home.db.QueryRow(`SELECT EXISTS(SELECT 1 FROM paired_senders)`).Scan(&exists)
	return exists, err
}
