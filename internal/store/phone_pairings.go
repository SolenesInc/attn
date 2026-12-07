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
	PushKey       *PhonePushKey
}

type PhonePushKey struct {
	ID  []byte
	Key []byte
}

func (s *Store) PhonePairings() ([]PhonePairing, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	rows, err := s.db.Query(`SELECT device_id, profile_id, device_sign_pub, device_noise_pub, name, created_at, last_seen_at, push_key_id, push_key
		FROM phone_pairings ORDER BY created_at, device_id, profile_id`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	pairings := []PhonePairing{}
	for rows.Next() {
		var p PhonePairing
		var created, seen string
		var pushKeyID, pushKey []byte
		if err := rows.Scan(&p.PhoneID, &p.ProfileID, &p.PhoneSignPub, &p.PhoneNoisePub, &p.Name, &created, &seen, &pushKeyID, &pushKey); err != nil {
			return nil, err
		}
		if pushKeyID != nil {
			p.PushKey = &PhonePushKey{ID: pushKeyID, Key: pushKey}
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
			device_noise_pub = excluded.device_noise_pub, name = excluded.name, created_at = excluded.created_at, last_seen_at = excluded.last_seen_at,
			push_key_id = NULL, push_key = NULL`,
		p.PhoneID, p.ProfileID, p.PhoneSignPub, p.PhoneNoisePub, p.Name, now, now)
	return err
}

// PhonePushKey returns the pairing's push key, storing fresh first when the pairing has none. A pairing keeps its key
// until it is paired again.
func (s *Store) PhonePushKey(phoneID, profileID string, fresh PhonePushKey) (PhonePushKey, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if _, err := s.db.Exec(`UPDATE phone_pairings SET push_key_id = ?, push_key = ? WHERE device_id = ? AND profile_id = ? AND push_key_id IS NULL`,
		fresh.ID, fresh.Key, phoneID, profileID); err != nil {
		return PhonePushKey{}, err
	}
	var key PhonePushKey
	err := s.db.QueryRow(`SELECT push_key_id, push_key FROM phone_pairings WHERE device_id = ? AND profile_id = ?`, phoneID, profileID).Scan(&key.ID, &key.Key)
	return key, err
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
	if _, err := tx.Exec(`DELETE FROM sent_phone_pushes WHERE phone_id = ? AND profile_id = ?`, phoneID, profileID); err != nil {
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
