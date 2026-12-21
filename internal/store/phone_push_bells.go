package store

import (
	"database/sql"
	"fmt"
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

const (
	PhonePushLevelAll       = "all"
	PhonePushLevelAttention = "attention"
	PhonePushLevelNone      = "none"
)

func ValidPhonePushLevel(level string) bool {
	switch level {
	case PhonePushLevelAll, PhonePushLevelAttention, PhonePushLevelNone:
		return true
	default:
		return false
	}
}

type PhonePushBell struct {
	ProfileID string
	DeviceID  string
	SessionID string
	Level     string
	Until     time.Time
}

type expiredPhonePushBell struct {
	profileID string
	deviceID  string
	sessionID string
	rawUntil  string
}

func formatOptionalTime(at time.Time) string {
	if at.IsZero() {
		return ""
	}
	return at.UTC().Format(time.RFC3339Nano)
}

func (s *Store) SetPhonePushBell(bell PhonePushBell) error {
	if !ValidPhonePushLevel(bell.Level) {
		return fmt.Errorf("invalid push level %q", bell.Level)
	}
	if bell.ProfileID == "" || bell.SessionID == "" {
		return fmt.Errorf("profile_id and session_id are required")
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return sql.ErrConnDone
	}
	_, err := s.home.db.Exec(`INSERT INTO phone_push_bells (profile_id, device_id, session_id, level, until)
		VALUES (?, ?, ?, ?, ?)
		ON CONFLICT (profile_id, device_id, session_id) DO UPDATE SET level = excluded.level, until = excluded.until`,
		bell.ProfileID, bell.DeviceID, bell.SessionID, bell.Level, formatOptionalTime(bell.Until))
	return err
}

func (s *Store) ClearPhonePushBell(profileID, deviceID, sessionID string) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return false, sql.ErrConnDone
	}
	result, err := s.home.db.Exec(`DELETE FROM phone_push_bells WHERE profile_id = ? AND device_id = ? AND session_id = ?`,
		profileID, deviceID, sessionID)
	if err != nil {
		return false, err
	}
	n, err := result.RowsAffected()
	return n > 0, err
}

func (s *Store) LivePhonePushBells(profileID string, now time.Time) ([]PhonePushBell, error) {
	return s.queryLivePhonePushBells(now, `SELECT profile_id, device_id, session_id, level, until
		FROM phone_push_bells WHERE profile_id = ? ORDER BY session_id, device_id`, profileID)
}

func (s *Store) LiveSessionPhonePushBells(profileID, sessionID string, now time.Time) ([]PhonePushBell, error) {
	return s.queryLivePhonePushBells(now, `SELECT profile_id, device_id, session_id, level, until
		FROM phone_push_bells WHERE profile_id = ? AND session_id = ? ORDER BY device_id`, profileID, sessionID)
}

func (s *Store) LiveAllPhonesSessionBells(now time.Time) (map[protocol.SessionID]PhonePushBell, error) {
	bells, err := s.queryLivePhonePushBells(now, `SELECT profile_id, device_id, session_id, level, until
		FROM phone_push_bells WHERE device_id = '' ORDER BY profile_id, session_id`)
	if err != nil {
		return nil, err
	}
	out := make(map[protocol.SessionID]PhonePushBell, len(bells))
	for _, bell := range bells {
		out[protocol.SessionID(bell.SessionID)] = bell
	}
	return out, nil
}

func (s *Store) queryLivePhonePushBells(now time.Time, query string, args ...any) ([]PhonePushBell, error) {
	s.mu.RLock()
	if s.home.db == nil {
		s.mu.RUnlock()
		return nil, sql.ErrConnDone
	}
	rows, err := s.home.db.Query(query, args...)
	if err != nil {
		s.mu.RUnlock()
		return nil, err
	}
	var live []PhonePushBell
	var expired []expiredPhonePushBell
	for rows.Next() {
		var bell PhonePushBell
		var rawUntil string
		if err := rows.Scan(&bell.ProfileID, &bell.DeviceID, &bell.SessionID, &bell.Level, &rawUntil); err != nil {
			rows.Close()
			s.mu.RUnlock()
			return nil, err
		}
		if rawUntil != "" {
			parsed, err := time.Parse(time.RFC3339Nano, rawUntil)
			if err != nil || !parsed.After(now) {
				expired = append(expired, expiredPhonePushBell{
					profileID: bell.ProfileID,
					deviceID:  bell.DeviceID,
					sessionID: bell.SessionID,
					rawUntil:  rawUntil,
				})
				continue
			}
			bell.Until = parsed
		}
		live = append(live, bell)
	}
	scanErr := rows.Err()
	rows.Close()
	s.mu.RUnlock()
	if scanErr != nil {
		return nil, scanErr
	}
	if len(expired) > 0 {
		s.purgeExpiredPhonePushBells(expired)
	}
	return live, nil
}

func (s *Store) purgeExpiredPhonePushBells(expired []expiredPhonePushBell) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return
	}
	for _, row := range expired {
		_, _ = s.home.db.Exec(`DELETE FROM phone_push_bells WHERE profile_id = ? AND device_id = ? AND session_id = ? AND until = ?`,
			row.profileID, row.deviceID, row.sessionID, row.rawUntil)
	}
}

func EffectivePhonePushBell(bells []PhonePushBell, deviceID string) (PhonePushBell, bool) {
	var sessionBell PhonePushBell
	var hasSessionBell bool
	for _, bell := range bells {
		if deviceID != "" && bell.DeviceID == deviceID {
			return bell, true
		}
		if bell.DeviceID == "" {
			sessionBell = bell
			hasSessionBell = true
		}
	}
	return sessionBell, hasSessionBell
}
