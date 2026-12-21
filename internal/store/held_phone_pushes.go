package store

import (
	"database/sql"
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

type HeldPhonePush struct {
	Fact         string
	Subject      string
	Kind         string
	Episode      string
	TurnOpenedAt time.Time
	StateSince   time.Time
}

func (s *Store) HeldPhonePushes() ([]HeldPhonePush, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, sql.ErrConnDone
	}
	rows, err := s.home.db.Query("SELECT fact, subject, kind, episode, turn_opened_at, state_since FROM held_phone_pushes ORDER BY rowid")
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var held []HeldPhonePush
	for rows.Next() {
		var h HeldPhonePush
		var opened, since string
		if err := rows.Scan(&h.Fact, &h.Subject, &h.Kind, &h.Episode, &opened, &since); err != nil {
			return nil, err
		}
		h.TurnOpenedAt, _ = time.Parse(time.RFC3339Nano, opened)
		h.StateSince, _ = time.Parse(time.RFC3339Nano, since)
		held = append(held, h)
	}
	return held, rows.Err()
}

func (s *Store) HoldPhonePush(h HeldPhonePush) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return sql.ErrConnDone
	}
	_, err := s.home.db.Exec(`INSERT INTO held_phone_pushes (fact, subject, kind, episode, turn_opened_at, state_since) VALUES (?, ?, ?, ?, ?, ?)
		ON CONFLICT (fact, subject) DO UPDATE SET kind = excluded.kind, episode = excluded.episode, turn_opened_at = excluded.turn_opened_at, state_since = excluded.state_since`,
		h.Fact, h.Subject, h.Kind, h.Episode, string(protocol.NewTimestamp(h.TurnOpenedAt)), string(protocol.NewTimestamp(h.StateSince)))
	return err
}

func (s *Store) ForgetHeldPhonePush(fact, subject string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return sql.ErrConnDone
	}
	_, err := s.home.db.Exec("DELETE FROM held_phone_pushes WHERE fact = ? AND subject = ?", fact, subject)
	return err
}

func (s *Store) ForgetHeldPhonePushes() error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return sql.ErrConnDone
	}
	_, err := s.home.db.Exec("DELETE FROM held_phone_pushes")
	return err
}
