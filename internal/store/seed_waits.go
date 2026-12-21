package store

import (
	"database/sql"
	"encoding/json"
	"errors"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/who"
)

type SeedWait struct {
	ProfileID string
	Tender    who.Party
	garden.Wait
	Ended         *garden.WaitEnd
	ResumeBlocked string
}

func (w *SeedWait) Open() bool { return w != nil && w.Ended == nil }

const seedWaitColumns = `seed_id, profile_id, tender, note, deadline, conditions, set_at, set_by, ended`

const seedWaitReadColumns = seedWaitColumns + `, resume_blocked_reason`

func scanSeedWait(scan func(...any) error) (string, SeedWait, error) {
	var seedID, conditions, setAt, ended string
	var deadline int64
	var wait SeedWait
	if err := scan(&seedID, &wait.ProfileID, &wait.Tender, &wait.Note, &deadline, &conditions, &setAt, &wait.SetBy, &ended, &wait.ResumeBlocked); err != nil {
		return "", SeedWait{}, err
	}
	at, err := time.Parse(time.RFC3339Nano, setAt)
	if err != nil {
		return "", SeedWait{}, err
	}
	wait.SetAt = at
	wait.Deadline = time.Unix(deadline, 0).UTC()
	if err := json.Unmarshal([]byte(conditions), &wait.Conditions); err != nil {
		return "", SeedWait{}, err
	}
	if ended != "" {
		wait.Ended = &garden.WaitEnd{}
		if err := json.Unmarshal([]byte(ended), wait.Ended); err != nil {
			return "", SeedWait{}, err
		}
	}
	return seedID, wait, nil
}

func (s *Store) SeedWait(seedID string) (*SeedWait, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	_, wait, err := scanSeedWait(s.home.db.QueryRow(`SELECT `+seedWaitReadColumns+` FROM seed_waits WHERE seed_id = ?`, seedID).Scan)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	return &wait, nil
}

func (s *Store) SeedWaits(endedSince time.Time) (map[string]SeedWait, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	rows, err := s.home.db.Query(`SELECT `+seedWaitReadColumns+` FROM seed_waits
		WHERE ended = '' OR julianday(json_extract(ended, '$.at')) >= julianday(?)`, endedSince.UTC().Format(time.RFC3339Nano))
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := map[string]SeedWait{}
	for rows.Next() {
		seedID, wait, err := scanSeedWait(rows.Scan)
		if err != nil {
			return nil, err
		}
		out[seedID] = wait
	}
	return out, rows.Err()
}

func (s *Store) AnyOpenSeedWait() (bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	var open bool
	err := s.home.db.QueryRow(`SELECT EXISTS(SELECT 1 FROM seed_waits WHERE ended = '')`).Scan(&open)
	return open, err
}

func (s *Store) BlockSeedWaitResume(seedID, reason string) (bool, error) {
	return s.changeSeedWaitResumeBlock(`UPDATE seed_waits SET resume_blocked_reason = ? WHERE seed_id = ? AND ended = '' AND resume_blocked_reason != ?`, reason, seedID, reason)
}

func (s *Store) UnblockSeedWaitResume(seedID string) (bool, error) {
	return s.changeSeedWaitResumeBlock(`UPDATE seed_waits SET resume_blocked_reason = '' WHERE seed_id = ? AND resume_blocked_reason != ''`, seedID)
}

func (s *Store) changeSeedWaitResumeBlock(query string, args ...any) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	result, err := s.home.db.Exec(query, args...)
	if err != nil {
		return false, err
	}
	changed, err := result.RowsAffected()
	return changed > 0, err
}

func (s *Store) DueSeedWaits(now time.Time) ([]string, error) {
	return s.seedIDs(`SELECT seed_id FROM seed_waits WHERE ended = '' AND deadline <= ? ORDER BY seed_id`, now.Unix())
}

func (s *Store) PostWaitWake(item inbox.Item, seedID string, setAt, at time.Time, replace bool, existingWakeID string) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return false, err
	}
	defer tx.Rollback()
	var open bool
	if err := tx.QueryRow(`SELECT EXISTS(SELECT 1 FROM seed_waits WHERE seed_id = ? AND ended = '' AND set_at = ?)`,
		seedID, setAt.UTC().Format(time.RFC3339Nano)).Scan(&open); err != nil || !open {
		return false, err
	}
	if !replace {
		var exists bool
		if err := tx.QueryRow(`SELECT EXISTS(SELECT 1 FROM inbox_items WHERE id = ? OR (? != '' AND id = ? AND read_at = ''))`,
			item.ID, existingWakeID, existingWakeID).Scan(&exists); err != nil || exists {
			return false, err
		}
		if err := putInbox(tx, item, at); err != nil {
			return false, err
		}
		return true, tx.Commit()
	}
	var readAt string
	err = tx.QueryRow(`SELECT read_at FROM inbox_items WHERE id = ?`, item.ID).Scan(&readAt)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return false, err
	}
	if err == nil {
		if readAt != "" {
			return false, nil
		}
		if _, err := tx.Exec(`UPDATE inbox_items SET attempts = 0, attempted_at = '' WHERE id = ? AND read_at = ''`, item.ID); err != nil {
			return false, err
		}
	} else {
		if err := putInbox(tx, item, at); err != nil {
			return false, err
		}
	}
	if _, err := tx.Exec(`DELETE FROM inbox_delivery WHERE address = ?`, item.To.String()); err != nil {
		return false, err
	}
	return true, tx.Commit()
}

func (s *Store) WaitsNaming(closedSeedID string) ([]string, error) {
	return s.seedIDs(`SELECT seed_id FROM seed_waits, json_each(seed_waits.conditions)
		WHERE ended = '' AND json_extract(json_each.value, '$.kind') = ? AND json_extract(json_each.value, '$.target') = ?
		ORDER BY seed_id`, garden.WaitSeedCloses, closedSeedID)
}

func (s *Store) OpenWaitsTendedBy(profileID string, tender who.Party) ([]string, error) {
	return s.seedIDs(`SELECT seed_id FROM seed_waits WHERE ended = '' AND profile_id = ? AND tender = ? ORDER BY seed_id`, profileID, tender)
}

func (s *Store) seedIDs(query string, args ...any) ([]string, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	rows, err := s.home.db.Query(query, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var ids []string
	for rows.Next() {
		var id string
		if err := rows.Scan(&id); err != nil {
			return nil, err
		}
		ids = append(ids, id)
	}
	return ids, rows.Err()
}

func (s *Store) InboxItemsByID(ids []string) ([]inbox.Item, error) {
	if len(ids) == 0 {
		return nil, nil
	}
	s.mu.RLock()
	defer s.mu.RUnlock()
	args := make([]any, len(ids))
	for i, id := range ids {
		args[i] = id
	}
	rows, err := s.home.db.Query(`SELECT id, address, kind, source_id, coalesce_key, hint, text FROM inbox_items WHERE id IN (`+strings.TrimSuffix(strings.Repeat("?,", len(ids)), ",")+`)`, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var items []inbox.Item
	for rows.Next() {
		var item inbox.Item
		var address string
		if err := rows.Scan(&item.ID, &address, &item.Kind, &item.Source, &item.Key, &item.Hint, &item.Text); err != nil {
			return nil, err
		}
		if item.To, err = who.ParseAddress(address); err != nil {
			return nil, err
		}
		items = append(items, item)
	}
	return items, rows.Err()
}

func putSeedWait(tx *sql.Tx, seedID string, wait SeedWait) error {
	conditions := wait.Conditions
	if conditions == nil {
		conditions = []garden.WaitCondition{}
	}
	stored, err := json.Marshal(conditions)
	if err != nil {
		return err
	}
	_, err = tx.Exec(`INSERT INTO seed_waits (`+seedWaitColumns+`) VALUES (?, ?, ?, ?, ?, ?, ?, ?, '')
		ON CONFLICT(seed_id) DO UPDATE SET profile_id = excluded.profile_id, tender = excluded.tender, note = excluded.note,
			deadline = excluded.deadline, conditions = excluded.conditions, set_at = excluded.set_at, set_by = excluded.set_by, ended = '', resume_blocked_reason = ''`,
		seedID, wait.ProfileID, wait.Tender, wait.Note, wait.Deadline.Unix(), string(stored), wait.SetAt.UTC().Format(time.RFC3339Nano), wait.SetBy)
	if err != nil {
		return err
	}
	return withdrawInbox(tx, InboxKey{To: who.ToTenderOf(seedID), Kind: inbox.Notice, Key: garden.WaitWakeKey})
}

func endSeedWait(tx *sql.Tx, seedID string, end WaitEnding) error {
	stored, err := json.Marshal(end.End)
	if err != nil {
		return err
	}
	var result sql.Result
	if end.UnlessTender == nil {
		result, err = tx.Exec(`UPDATE seed_waits SET ended = ?, resume_blocked_reason = '' WHERE seed_id = ? AND ended = ''`, string(stored), seedID)
	} else {
		result, err = tx.Exec(`UPDATE seed_waits SET ended = ?, resume_blocked_reason = '' WHERE seed_id = ? AND ended = '' AND tender != ?`, string(stored), seedID, *end.UnlessTender)
	}
	if err != nil {
		return err
	}
	if ended, err := result.RowsAffected(); err != nil || ended == 0 {
		return err
	}
	return withdrawInbox(tx, InboxKey{To: who.ToTenderOf(seedID), Kind: inbox.Notice, Key: garden.WaitWakeKey})
}

type WaitEnding struct {
	End          garden.WaitEnd
	UnlessTender *who.Party
}

func WaitEndingFor(tender who.Party, now time.Time) WaitEnding {
	ending := WaitEnding{End: garden.WaitEnd{At: now.UTC(), Cause: garden.WaitEndNewTender}}
	if !tender.IsZero() {
		ending.UnlessTender = &tender
	}
	return ending
}

type SeedChangeEffects struct {
	SeedID   string
	Post     *inbox.Item
	Withdraw *InboxKey
	Wait     *SeedWait
	End      *WaitEnding
}

func (s *Store) CommitSeedChange(
	commits []DocumentCommit, events []BusEvent, effects SeedChangeEffects, now time.Time,
) ([]DocumentWriteResult, []int64, error) {
	return s.commitDocumentWrites(commits, events, now, false, func(tx *sql.Tx) (bool, error) {
		if effects.Post != nil {
			if err := putInbox(tx, *effects.Post, now); err != nil {
				return false, err
			}
		}
		if effects.Withdraw != nil {
			if err := withdrawInbox(tx, *effects.Withdraw); err != nil {
				return false, err
			}
		}
		if effects.End != nil {
			if err := endSeedWait(tx, effects.SeedID, *effects.End); err != nil {
				return false, err
			}
		}
		if effects.Wait != nil {
			if err := putSeedWait(tx, effects.SeedID, *effects.Wait); err != nil {
				return false, err
			}
		}
		return true, nil
	})
}
