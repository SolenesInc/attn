package store

import (
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/protocol"
)

type NotificationSeverity string

const (
	NotificationInfo     NotificationSeverity = "info"
	NotificationWarning  NotificationSeverity = "warning"
	NotificationCritical NotificationSeverity = "critical"
)

func NormalizeNotificationSeverity(raw string) NotificationSeverity {
	switch NotificationSeverity(strings.ToLower(strings.TrimSpace(raw))) {
	case NotificationWarning:
		return NotificationWarning
	case NotificationCritical:
		return NotificationCritical
	default:
		return NotificationInfo
	}
}

type NotificationRecord struct {
	ID         string
	Kind       string
	Severity   NotificationSeverity
	Title      string
	Body       string
	Detail     string
	Trigger    string
	Impact     string
	Cause      string
	Diagnostic string
	Actions    []NotificationAction
	SourceKind string
	SourceID   string
	ProfileID  string
	CreatedAt  time.Time
	ReadAt     time.Time
}

type NotificationAction struct {
	Kind     string             `json:"kind"`
	Label    string             `json:"label"`
	TargetID protocol.SessionID `json:"target_id"`
}

func (s *Store) AddNotification(rec NotificationRecord, now time.Time, createdFact ...string) (NotificationRecord, error) {
	rec.ID = uuid.NewString()
	rec, _, err := s.insertNotification("INSERT", rec, now, firstNonEmpty(createdFact))
	return rec, err
}

func (s *Store) EnsureNotification(rec NotificationRecord, now time.Time, createdFact ...string) (NotificationRecord, bool, error) {
	if rec.ID == "" {
		return NotificationRecord{}, false, fmt.Errorf("store: ensure notification needs an id")
	}
	return s.insertNotification("INSERT OR IGNORE", rec, now, firstNonEmpty(createdFact))
}

func (s *Store) insertNotification(insert string, rec NotificationRecord, now time.Time, createdFact string) (NotificationRecord, bool, error) {
	if s.home.db == nil {
		return NotificationRecord{}, false, fmt.Errorf("store: no database")
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return NotificationRecord{}, false, fmt.Errorf("store: add notification: %w", err)
	}
	defer tx.Rollback()
	rec, inserted, err := insertNotificationTx(tx, insert, rec, now, createdFact)
	if err != nil {
		return NotificationRecord{}, false, err
	}
	if err := tx.Commit(); err != nil {
		return NotificationRecord{}, false, fmt.Errorf("store: add notification: %w", err)
	}
	return rec, inserted, nil
}

func insertNotificationTx(x execer, insert string, rec NotificationRecord, now time.Time, createdFact string) (NotificationRecord, bool, error) {
	rec.CreatedAt = now.UTC()
	rec.ReadAt = time.Time{}
	rec.Severity = NormalizeNotificationSeverity(string(rec.Severity))
	actionsJSON, err := json.Marshal(rec.Actions)
	if err != nil {
		return NotificationRecord{}, false, fmt.Errorf("store: encode notification actions: %w", err)
	}
	result, err := x.Exec(
		insert+` INTO notifications (id, kind, severity, title, body, detail, trigger, impact, cause, diagnostic, actions_json, source_kind, source_id, profile_id, created_at, read_at)
		 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, '')`,
		rec.ID, rec.Kind, string(rec.Severity), rec.Title, rec.Body, rec.Detail,
		rec.Trigger, rec.Impact, rec.Cause, rec.Diagnostic, string(actionsJSON), rec.SourceKind, rec.SourceID,
		rec.ProfileID, rec.CreatedAt.Format(sortableTimeFormat),
	)
	if err != nil {
		return NotificationRecord{}, false, fmt.Errorf("store: add notification: %w", err)
	}
	inserted, err := result.RowsAffected()
	if err != nil {
		return NotificationRecord{}, false, fmt.Errorf("store: add notification: %w", err)
	}
	if inserted == 1 && createdFact != "" {
		if _, err := appendBusEventWith(x, BusEvent{Name: createdFact, Subject: rec.ID}, now); err != nil {
			return NotificationRecord{}, false, fmt.Errorf("store: add notification: %w", err)
		}
	}
	return rec, inserted == 1, nil
}

func (s *Store) RaiseNotification(rec NotificationRecord, now time.Time, createdFact ...string) (NotificationRecord, bool, error) {
	if rec.ID == "" {
		return NotificationRecord{}, false, fmt.Errorf("store: raise notification needs an id")
	}
	if s.home.db == nil {
		return NotificationRecord{}, false, fmt.Errorf("store: no database")
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return NotificationRecord{}, false, fmt.Errorf("store: raise notification %s: %w", rec.ID, err)
	}
	defer tx.Rollback()
	if _, err := tx.Exec(`DELETE FROM notifications WHERE id = ? AND read_at != ''`, rec.ID); err != nil {
		return NotificationRecord{}, false, fmt.Errorf("store: raise notification %s: %w", rec.ID, err)
	}
	rec, inserted, err := insertNotificationTx(tx, "INSERT OR IGNORE", rec, now, firstNonEmpty(createdFact))
	if err != nil {
		return NotificationRecord{}, false, err
	}
	if err := tx.Commit(); err != nil {
		return NotificationRecord{}, false, fmt.Errorf("store: raise notification %s: %w", rec.ID, err)
	}
	return rec, inserted, nil
}

const notificationsSeenBy = `profile_id IN ('', ?)`

func (s *Store) ListNotifications(profileID string) ([]NotificationRecord, error) {
	if s.home.db == nil {
		return nil, fmt.Errorf("store: no database")
	}
	rows, err := s.home.db.Query(
		`SELECT id, kind, severity, title, body, detail, trigger, impact, cause, diagnostic, actions_json, source_kind, source_id, profile_id, created_at, read_at
		 FROM notifications WHERE `+notificationsSeenBy+` ORDER BY created_at DESC, id DESC`, profileID)
	if err != nil {
		return nil, fmt.Errorf("store: list notifications: %w", err)
	}
	defer rows.Close()
	var out []NotificationRecord
	for rows.Next() {
		rec, err := scanNotificationRow(rows)
		if err != nil {
			return nil, fmt.Errorf("store: scan notification: %w", err)
		}
		out = append(out, *rec)
	}
	return out, rows.Err()
}

func (s *Store) UnreadNotificationCount(profileID string) (int, error) {
	if s.home.db == nil {
		return 0, fmt.Errorf("store: no database")
	}
	var n int
	if err := s.home.db.QueryRow(`SELECT COUNT(*) FROM notifications WHERE read_at = '' AND `+notificationsSeenBy, profileID).Scan(&n); err != nil {
		return 0, fmt.Errorf("store: unread notification count: %w", err)
	}
	return n, nil
}

func (s *Store) UnreadCriticalNotifications(profileID string) (int, string, error) {
	if s.home.db == nil {
		return 0, "", fmt.Errorf("store: no database")
	}
	var (
		n     int
		title string
	)
	critical := string(NotificationCritical)
	if err := s.home.db.QueryRow(
		`SELECT COUNT(*),
		        COALESCE((SELECT title FROM notifications
		                  WHERE read_at = '' AND severity = ? AND `+notificationsSeenBy+`
		                  ORDER BY created_at DESC, id DESC LIMIT 1), '')
		 FROM notifications WHERE read_at = '' AND severity = ? AND `+notificationsSeenBy,
		critical, profileID, critical, profileID).Scan(&n, &title); err != nil {
		return 0, "", fmt.Errorf("store: unread critical notifications: %w", err)
	}
	return n, title, nil
}

func (s *Store) ResolveNotification(id string, now time.Time, readFact ...string) (bool, error) {
	if s.home.db == nil {
		return false, fmt.Errorf("store: no database")
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return false, fmt.Errorf("store: resolve notification %s: %w", id, err)
	}
	defer tx.Rollback()
	result, err := tx.Exec(
		`UPDATE notifications SET actions_json = '[]', read_at = CASE WHEN read_at = '' THEN ? ELSE read_at END
		 WHERE id = ? AND (read_at = '' OR actions_json NOT IN ('[]', 'null'))`,
		now.UTC().Format(sortableTimeFormat), id)
	if err != nil {
		return false, fmt.Errorf("store: resolve notification %s: %w", id, err)
	}
	resolved, err := result.RowsAffected()
	if err != nil {
		return false, err
	}
	if resolved > 0 {
		if fact := firstNonEmpty(readFact); fact != "" {
			if _, err := appendBusEventWith(tx, BusEvent{Name: fact, Subject: id}, now); err != nil {
				return false, fmt.Errorf("store: resolve notification %s: %w", id, err)
			}
		}
	}
	if err := tx.Commit(); err != nil {
		return false, fmt.Errorf("store: resolve notification %s: %w", id, err)
	}
	return resolved > 0, nil
}

func (s *Store) GetNotification(id string) (*NotificationRecord, error) {
	if s.home.db == nil {
		return nil, fmt.Errorf("store: no database")
	}
	row := s.home.db.QueryRow(
		`SELECT id, kind, severity, title, body, detail, trigger, impact, cause, diagnostic, actions_json, source_kind, source_id, profile_id, created_at, read_at
		 FROM notifications WHERE id = ?`,
		id,
	)
	rec, err := scanNotificationRow(row)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, nil
	}
	if err != nil {
		return nil, fmt.Errorf("store: get notification %s: %w", id, err)
	}
	return rec, nil
}

func (s *Store) MarkNotificationRead(profileID, id string, now time.Time, readFact ...string) (bool, error) {
	if s.home.db == nil {
		return false, fmt.Errorf("store: no database")
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return false, fmt.Errorf("store: mark notification read %s: %w", id, err)
	}
	defer tx.Rollback()
	res, err := tx.Exec(
		`UPDATE notifications SET read_at = ? WHERE id = ? AND read_at = '' AND `+notificationsSeenBy,
		now.UTC().Format(sortableTimeFormat), id, profileID)
	if err != nil {
		return false, fmt.Errorf("store: mark notification read %s: %w", id, err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return false, err
	}
	if n > 0 {
		if fact := firstNonEmpty(readFact); fact != "" {
			if _, err := appendBusEventWith(tx, BusEvent{Name: fact, Subject: id}, now); err != nil {
				return false, fmt.Errorf("store: mark notification read %s: %w", id, err)
			}
		}
	}
	if err := tx.Commit(); err != nil {
		return false, fmt.Errorf("store: mark notification read %s: %w", id, err)
	}
	return n > 0, nil
}

func (s *Store) MarkAllNotificationsRead(profileID string, now time.Time, readFact ...string) ([]string, error) {
	if s.home.db == nil {
		return nil, fmt.Errorf("store: no database")
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return nil, fmt.Errorf("store: mark all notifications read: %w", err)
	}
	defer tx.Rollback()
	ids, err := queryColumn[string](tx,
		`UPDATE notifications SET read_at = ? WHERE read_at = '' AND `+notificationsSeenBy+` RETURNING id`,
		now.UTC().Format(sortableTimeFormat), profileID)
	if err != nil {
		return nil, fmt.Errorf("store: mark all notifications read: %w", err)
	}
	if err := appendFactsForIDs(tx, firstNonEmpty(readFact), ids, now); err != nil {
		return nil, fmt.Errorf("store: mark all notifications read: %w", err)
	}
	if err := tx.Commit(); err != nil {
		return nil, fmt.Errorf("store: mark all notifications read: %w", err)
	}
	return ids, nil
}

func firstNonEmpty(values []string) string {
	for _, value := range values {
		if value != "" {
			return value
		}
	}
	return ""
}

func scanNotificationRow(sc rowScanner) (*NotificationRecord, error) {
	var (
		rec                                           NotificationRecord
		severityStr, actionsJSON, createdStr, readStr string
	)
	if err := sc.Scan(&rec.ID, &rec.Kind, &severityStr, &rec.Title, &rec.Body, &rec.Detail,
		&rec.Trigger, &rec.Impact, &rec.Cause, &rec.Diagnostic, &actionsJSON,
		&rec.SourceKind, &rec.SourceID, &rec.ProfileID, &createdStr, &readStr); err != nil {
		return nil, err
	}
	if actionsJSON != "" {
		if err := json.Unmarshal([]byte(actionsJSON), &rec.Actions); err != nil {
			return nil, fmt.Errorf("decode notification actions: %w", err)
		}
	}
	rec.Severity = NormalizeNotificationSeverity(severityStr)
	rec.CreatedAt = parseStoreTime(createdStr)
	rec.ReadAt = parseStoreTime(readStr)
	return &rec, nil
}
