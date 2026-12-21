package store

import "database/sql"

type SentPhonePush struct {
	ID          string
	ProfileID   string
	SessionID   string
	PhoneID     string
	SentAtMs    int64
	InlineReply bool
}

func (s *Store) RecordSentPhonePush(p SentPhonePush) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return sql.ErrConnDone
	}
	_, err := s.home.db.Exec(`INSERT INTO sent_phone_pushes (id, profile_id, session_id, phone_id, sent_at_ms, inline_reply) VALUES (?, ?, ?, ?, ?, ?)
		ON CONFLICT (id, profile_id, phone_id) DO UPDATE SET session_id = excluded.session_id, sent_at_ms = excluded.sent_at_ms, inline_reply = excluded.inline_reply`,
		p.ID, p.ProfileID, p.SessionID, p.PhoneID, p.SentAtMs, p.InlineReply)
	return err
}

func (s *Store) SentPhonePushesForID(id string) ([]SentPhonePush, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, sql.ErrConnDone
	}
	return querySentPhonePushes(s.home.db, `SELECT id, profile_id, session_id, phone_id, sent_at_ms, inline_reply
		FROM sent_phone_pushes WHERE id = ? ORDER BY profile_id, phone_id`, id)
}

func (s *Store) SentSessionPhonePushes() ([]SentPhonePush, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, sql.ErrConnDone
	}
	return querySentPhonePushes(s.home.db, `SELECT id, profile_id, session_id, phone_id, sent_at_ms, inline_reply
		FROM sent_phone_pushes WHERE id >= 's:' AND id < 's;' ORDER BY id, profile_id, phone_id`)
}

func querySentPhonePushes(db *sql.DB, query string, args ...any) ([]SentPhonePush, error) {
	rows, err := db.Query(query, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []SentPhonePush
	for rows.Next() {
		var p SentPhonePush
		if err := rows.Scan(&p.ID, &p.ProfileID, &p.SessionID, &p.PhoneID, &p.SentAtMs, &p.InlineReply); err != nil {
			return nil, err
		}
		out = append(out, p)
	}
	return out, rows.Err()
}

func (s *Store) DeleteSentPhonePush(id, profileID, phoneID string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return sql.ErrConnDone
	}
	_, err := s.home.db.Exec(`DELETE FROM sent_phone_pushes WHERE id = ? AND profile_id = ? AND phone_id = ?`, id, profileID, phoneID)
	return err
}

func (s *Store) PruneSentPhonePushesBefore(cutoffMs int64) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return sql.ErrConnDone
	}
	_, err := s.home.db.Exec(`DELETE FROM sent_phone_pushes WHERE sent_at_ms < ?`, cutoffMs)
	return err
}
