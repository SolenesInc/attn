package store

import (
	"database/sql"
	"time"
)

type HeldPhonePush struct {
	Fact         string
	Subject      string
	Kind         string
	Episode      string
	TurnOpenedAt time.Time
	Run          uint64
}

func (s *Store) HeldPhonePushes() ([]HeldPhonePush, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		return nil, sql.ErrConnDone
	}
	rows, err := s.db.Query("SELECT fact, subject, kind, episode, turn_opened_at, run FROM held_phone_pushes ORDER BY rowid")
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var held []HeldPhonePush
	for rows.Next() {
		var h HeldPhonePush
		var opened string
		if err := rows.Scan(&h.Fact, &h.Subject, &h.Kind, &h.Episode, &opened, &h.Run); err != nil {
			return nil, err
		}
		h.TurnOpenedAt, _ = time.Parse(time.RFC3339Nano, opened)
		held = append(held, h)
	}
	return held, rows.Err()
}

func (s *Store) HoldPhonePush(h HeldPhonePush) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return sql.ErrConnDone
	}
	opened := ""
	if !h.TurnOpenedAt.IsZero() {
		opened = h.TurnOpenedAt.UTC().Format(time.RFC3339Nano)
	}
	_, err := s.db.Exec(`INSERT INTO held_phone_pushes (fact, subject, kind, episode, turn_opened_at, run) VALUES (?, ?, ?, ?, ?, ?)
		ON CONFLICT (fact, subject) DO UPDATE SET kind = excluded.kind, episode = excluded.episode, turn_opened_at = excluded.turn_opened_at, run = excluded.run`,
		h.Fact, h.Subject, h.Kind, h.Episode, opened, h.Run)
	return err
}

func (s *Store) ForgetHeldPhonePush(fact, subject string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return sql.ErrConnDone
	}
	_, err := s.db.Exec("DELETE FROM held_phone_pushes WHERE fact = ? AND subject = ?", fact, subject)
	return err
}

func (s *Store) ForgetHeldPhonePushes() error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return sql.ErrConnDone
	}
	_, err := s.db.Exec("DELETE FROM held_phone_pushes")
	return err
}
