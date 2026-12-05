package store

import (
	"time"
)

type PhonePairing struct {
	PhoneID       string
	ProfileID     string
	PhoneSignPub  []byte
	PhoneNoisePub []byte
	Name          string
	CreatedAt     time.Time
	LastSeenAt    time.Time
}

func (s *Store) PhonePairings() ([]PhonePairing, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	rows, err := s.db.Query(`SELECT device_id, profile_id, device_sign_pub, device_noise_pub, name, created_at, last_seen_at
		FROM phone_pairings ORDER BY created_at, device_id, profile_id`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	pairings := []PhonePairing{}
	for rows.Next() {
		var p PhonePairing
		var created, seen string
		if err := rows.Scan(&p.PhoneID, &p.ProfileID, &p.PhoneSignPub, &p.PhoneNoisePub, &p.Name, &created, &seen); err != nil {
			return nil, err
		}
		p.CreatedAt, _ = time.Parse(time.RFC3339Nano, created)
		p.LastSeenAt, _ = time.Parse(time.RFC3339Nano, seen)
		pairings = append(pairings, p)
	}
	return pairings, rows.Err()
}

func (s *Store) AddPhonePairing(p PhonePairing) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	now := p.CreatedAt.UTC().Format(time.RFC3339Nano)
	_, err := s.db.Exec(`INSERT INTO phone_pairings (device_id, profile_id, device_sign_pub, device_noise_pub, name, created_at, last_seen_at)
		VALUES (?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT(device_id, profile_id) DO UPDATE SET device_sign_pub = excluded.device_sign_pub,
			device_noise_pub = excluded.device_noise_pub, name = excluded.name, created_at = excluded.created_at, last_seen_at = excluded.last_seen_at`,
		p.PhoneID, p.ProfileID, p.PhoneSignPub, p.PhoneNoisePub, p.Name, now, now)
	return err
}

func (s *Store) TouchPhonePairing(phoneID, profileID string, seen time.Time, facts ...BusEvent) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, err := tx.Exec(`UPDATE phone_pairings SET last_seen_at = ? WHERE device_id = ? AND profile_id = ?`,
		seen.UTC().Format(time.RFC3339Nano), phoneID, profileID); err != nil {
		return err
	}
	if _, err := appendBusEventsWith(tx, facts, seen); err != nil {
		return err
	}
	return tx.Commit()
}

func (s *Store) RemovePhonePairing(phoneID, profileID string, facts ...BusEvent) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.db.Begin()
	if err != nil {
		return false, err
	}
	defer tx.Rollback()
	result, err := tx.Exec(`DELETE FROM phone_pairings WHERE device_id = ? AND profile_id = ?`, phoneID, profileID)
	if err != nil {
		return false, err
	}
	n, err := result.RowsAffected()
	if err != nil {
		return false, err
	}
	if n > 0 {
		if _, err := appendBusEventsWith(tx, facts, time.Now()); err != nil {
			return false, err
		}
	}
	if err := tx.Commit(); err != nil {
		return false, err
	}
	return n > 0, nil
}
