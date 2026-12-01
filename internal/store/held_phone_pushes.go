package store

import "time"

type HeldPhonePush struct {
	Fact    string
	Subject string
	Kind    string
	Turn    time.Time
}

func (s *Store) HeldPhonePushes() ([]HeldPhonePush, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	rows, err := s.db.Query(`SELECT fact, subject, kind FROM held_phone_pushes ORDER BY rowid`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var held []HeldPhonePush
	for rows.Next() {
		var h HeldPhonePush
		if err := rows.Scan(&h.Fact, &h.Subject, &h.Kind); err != nil {
			return nil, err
		}
		held = append(held, h)
	}
	return held, rows.Err()
}

func (s *Store) HoldPhonePush(h HeldPhonePush) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	_, err := s.db.Exec(`INSERT INTO held_phone_pushes (fact, subject, kind, turn) VALUES (?, ?, ?, ?)
		ON CONFLICT (fact, subject) DO UPDATE SET kind = excluded.kind, turn = excluded.turn`, h.Fact, h.Subject, h.Kind, unixNanos(h.Turn))
	return err
}

func (s *Store) RemoveHeldPhonePush(fact, subject string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	_, err := s.db.Exec(`DELETE FROM held_phone_pushes WHERE fact = ? AND subject = ?`, fact, subject)
	return err
}

func (s *Store) RemoveHeldPhonePushOfTurn(fact, subject string, turn time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	_, err := s.db.Exec(`DELETE FROM held_phone_pushes WHERE fact = ? AND subject = ? AND turn <= ?`, fact, subject, unixNanos(turn))
	return err
}

func unixNanos(t time.Time) int64 {
	if t.IsZero() {
		return 0
	}
	return t.UnixNano()
}
