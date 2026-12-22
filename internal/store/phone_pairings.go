package store

import (
	"database/sql"
	"fmt"
	"time"

	"github.com/victorarias/attn/internal/stepclock"
)

type PhonePairing struct {
	PhoneID         string
	ProfileID       string
	PhoneSignPub    []byte
	PhoneNoisePub   []byte
	Name            string
	CreatedAt       time.Time
	LastSeenAt      time.Time
	PushKey         *PhonePushKey
	PushDefault     string
	PushPaused      bool
	PushPausedUntil time.Time
	API             int
}

type PhonePushKey struct {
	ID  []byte
	Key []byte
}

type expiredPhonePause struct {
	phoneID   string
	profileID string
	rawUntil  string
}

func (s *Store) PhonePairings() ([]PhonePairing, error) {
	pairings, _, err := s.scanPhonePairings("", time.Time{})
	return pairings, err
}

func (s *Store) ActivePhonePairings(now time.Time) ([]PhonePairing, error) {
	pairings, expired, err := s.scanPhonePairings("", now)
	if err != nil {
		return nil, err
	}
	if len(expired) > 0 {
		s.purgeExpiredPhonePauses(expired)
	}
	return pairings, nil
}

func (s *Store) PhonePairingsForProfile(profileID string) ([]PhonePairing, error) {
	if profileID == "" {
		return []PhonePairing{}, nil
	}
	pairings, _, err := s.scanPhonePairings(profileID, time.Time{})
	return pairings, err
}

func (s *Store) ActivePhonePairingsForProfile(profileID string, now time.Time) ([]PhonePairing, error) {
	if profileID == "" {
		return []PhonePairing{}, nil
	}
	pairings, expired, err := s.scanPhonePairings(profileID, now)
	if err != nil {
		return nil, err
	}
	if len(expired) > 0 {
		s.purgeExpiredPhonePauses(expired)
	}
	return pairings, nil
}

func (s *Store) scanPhonePairings(profileID string, now time.Time) ([]PhonePairing, []expiredPhonePause, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, nil, sql.ErrConnDone
	}
	var (
		rows *sql.Rows
		err  error
	)
	if profileID != "" {
		rows, err = s.home.db.Query(`SELECT device_id, profile_id, device_sign_pub, device_noise_pub, name, created_at, last_seen_at, push_key_id, push_key, push_default, push_paused, push_paused_until, api
			FROM phone_pairings WHERE profile_id = ? ORDER BY created_at, device_id, profile_id`, profileID)
	} else {
		rows, err = s.home.db.Query(`SELECT device_id, profile_id, device_sign_pub, device_noise_pub, name, created_at, last_seen_at, push_key_id, push_key, push_default, push_paused, push_paused_until, api
			FROM phone_pairings ORDER BY created_at, device_id, profile_id`)
	}
	if err != nil {
		return nil, nil, err
	}
	defer rows.Close()
	pairings := []PhonePairing{}
	var expired []expiredPhonePause
	for rows.Next() {
		var p PhonePairing
		var created, seen, pausedUntil string
		var pushKeyID, pushKey []byte
		var paused int
		if err := rows.Scan(&p.PhoneID, &p.ProfileID, &p.PhoneSignPub, &p.PhoneNoisePub, &p.Name, &created, &seen, &pushKeyID, &pushKey, &p.PushDefault, &paused, &pausedUntil, &p.API); err != nil {
			return nil, nil, err
		}
		if pushKeyID != nil {
			p.PushKey = &PhonePushKey{ID: pushKeyID, Key: pushKey}
		}
		if !ValidPhonePushLevel(p.PushDefault) {
			p.PushDefault = PhonePushLevelAll
		}
		p.PushPaused = paused != 0
		if p.PushPaused && pausedUntil != "" {
			parsed, err := time.Parse(time.RFC3339Nano, pausedUntil)
			if !now.IsZero() && (err != nil || !parsed.After(now)) {
				p.PushPaused = false
				expired = append(expired, expiredPhonePause{phoneID: p.PhoneID, profileID: p.ProfileID, rawUntil: pausedUntil})
			} else if err == nil {
				p.PushPausedUntil = parsed
			}
		}
		p.CreatedAt, _ = time.Parse(time.RFC3339Nano, created)
		p.LastSeenAt, _ = time.Parse(time.RFC3339Nano, seen)
		pairings = append(pairings, p)
	}
	return pairings, expired, rows.Err()
}

func (s *Store) purgeExpiredPhonePauses(expired []expiredPhonePause) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return
	}
	for _, row := range expired {
		_, _ = s.home.db.Exec(`UPDATE phone_pairings SET push_paused = 0, push_paused_until = '' WHERE device_id = ? AND profile_id = ? AND push_paused = 1 AND push_paused_until = ?`,
			row.phoneID, row.profileID, row.rawUntil)
	}
}

func (s *Store) SetPhonePairingPushPrefs(phoneID, profileID, defaultLevel string, paused bool, pausedUntil time.Time, facts ...BusEvent) (bool, error) {
	if !ValidPhonePushLevel(defaultLevel) {
		return false, fmt.Errorf("invalid push level %q", defaultLevel)
	}
	if !paused {
		pausedUntil = time.Time{}
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return false, sql.ErrConnDone
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return false, err
	}
	defer tx.Rollback()
	result, err := tx.Exec(`UPDATE phone_pairings SET push_default = ?, push_paused = ?, push_paused_until = ? WHERE device_id = ? AND profile_id = ?`,
		defaultLevel, boolToInt(paused), formatOptionalTime(pausedUntil), phoneID, profileID)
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

func (s *Store) AddPhonePairing(p PhonePairing) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	now := p.CreatedAt.UTC().Format(time.RFC3339Nano)
	_, err := s.home.db.Exec(`INSERT INTO phone_pairings (device_id, profile_id, device_sign_pub, device_noise_pub, name, created_at, last_seen_at)
		VALUES (?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT(device_id, profile_id) DO UPDATE SET device_sign_pub = excluded.device_sign_pub,
			device_noise_pub = excluded.device_noise_pub, name = excluded.name, created_at = excluded.created_at, last_seen_at = excluded.last_seen_at,
			push_key_id = NULL, push_key = NULL, api = 0`,
		p.PhoneID, p.ProfileID, p.PhoneSignPub, p.PhoneNoisePub, p.Name, now, now)
	return err
}

func (s *Store) SetPhonePairingAPI(phoneID, profileID string, api int) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	_, err := s.home.db.Exec(`UPDATE phone_pairings SET api = ? WHERE device_id = ? AND profile_id = ?`, api, phoneID, profileID)
	return err
}

func (s *Store) PhonePushKey(phoneID, profileID string, fresh PhonePushKey) (PhonePushKey, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if _, err := s.home.db.Exec(`UPDATE phone_pairings SET push_key_id = ?, push_key = ? WHERE device_id = ? AND profile_id = ? AND push_key_id IS NULL`,
		fresh.ID, fresh.Key, phoneID, profileID); err != nil {
		return PhonePushKey{}, err
	}
	var key PhonePushKey
	err := s.home.db.QueryRow(`SELECT push_key_id, push_key FROM phone_pairings WHERE device_id = ? AND profile_id = ?`, phoneID, profileID).Scan(&key.ID, &key.Key)
	return key, err
}

func (s *Store) TouchPhonePairing(phoneID, profileID string, seen time.Time, facts ...BusEvent) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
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
	tx, err := s.home.db.Begin()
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
	if _, err := tx.Exec(`DELETE FROM phone_push_bells WHERE device_id = ? AND profile_id = ?`, phoneID, profileID); err != nil {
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
