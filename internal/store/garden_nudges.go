package store

import (
	"database/sql"
	"encoding/json"
	"fmt"
	"time"

	"github.com/victorarias/attn/internal/garden/events"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/who"
)

type GardenSeedWatch struct {
	WatcherSessionID protocol.SessionID
	SeedID           string
}

type SeedWatch struct {
	Watcher who.Party
	SeedID  string
}

func subscribe(watches []SeedWatch, now time.Time) func(*sql.Tx) (bool, error) {
	return func(tx *sql.Tx) (bool, error) {
		subscribed := false
		for _, w := range watches {
			if w.Watcher.IsZero() || w.SeedID == "" {
				continue
			}
			if _, err := tx.Exec(`INSERT OR IGNORE INTO garden_seed_watches(watcher, seed_id, created_at) VALUES (?, ?, ?)`, w.Watcher, w.SeedID, now.UTC().Format(sortableTimeFormat)); err != nil {
				return false, fmt.Errorf("subscribe %s to %s: %w", w.Watcher, w.SeedID, err)
			}
			subscribed = true
		}
		return subscribed, nil
	}
}

type GardenSeedMailboxItem struct {
	To       who.Address
	SeedID   string
	BellName string
}

type GardenSeedBellDelivery struct {
	To     who.Address
	ItemID string
}

func (s *Store) SetGardenSeedWatch(watcher who.Party, seedID string, watching bool, now time.Time) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()

	var (
		res sql.Result
		err error
	)
	if watching {
		res, err = s.home.db.Exec(`
			INSERT OR IGNORE INTO garden_seed_watches(watcher, seed_id, created_at)
			VALUES (?, ?, ?)
		`, watcher, seedID, now.UTC().Format(sortableTimeFormat))
	} else {
		res, err = s.home.db.Exec(`DELETE FROM garden_seed_watches WHERE watcher = ? AND seed_id = ?`,
			watcher, seedID)
	}
	if err != nil {
		return false, fmt.Errorf("set garden seed watch: %w", err)
	}
	n, err := res.RowsAffected()
	return n > 0, err
}

func (s *Store) GardenSeedWatching(watcher who.Party, seedID string) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()

	var watching bool
	if err := s.home.db.QueryRow(`
		SELECT EXISTS(SELECT 1 FROM garden_seed_watches WHERE watcher = ? AND seed_id = ?)
	`, watcher, seedID).Scan(&watching); err != nil {
		return false, fmt.Errorf("read garden seed watch: %w", err)
	}
	return watching, nil
}

func (s *Store) GardenSeedWatches(seedIDs ...string) ([]SeedWatch, error) {
	ids, err := json.Marshal(seedIDs)
	if err != nil {
		return nil, err
	}
	s.mu.Lock()
	defer s.mu.Unlock()

	rows, err := s.home.db.Query(`SELECT watcher, seed_id FROM garden_seed_watches WHERE seed_id IN (SELECT value FROM json_each(?))`, string(ids))
	if err != nil {
		return nil, fmt.Errorf("list garden seed watches: %w", err)
	}
	defer rows.Close()
	var watches []SeedWatch
	for rows.Next() {
		var watch SeedWatch
		if err := rows.Scan(&watch.Watcher, &watch.SeedID); err != nil {
			return nil, fmt.Errorf("scan garden seed watch: %w", err)
		}
		watches = append(watches, watch)
	}
	return watches, rows.Err()
}

func (s *Store) GardenSeedsWatchedBy(watcher who.Party) ([]string, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	rows, err := s.home.db.Query(`SELECT seed_id FROM garden_seed_watches WHERE watcher = ? ORDER BY seed_id`, watcher)
	if err != nil {
		return nil, fmt.Errorf("list seeds watched by %s: %w", watcher, err)
	}
	defer rows.Close()
	var seeds []string
	for rows.Next() {
		var seed string
		if err := rows.Scan(&seed); err != nil {
			return nil, fmt.Errorf("scan watched seed: %w", err)
		}
		seeds = append(seeds, seed)
	}
	return seeds, rows.Err()
}

func (s *Store) HandleGardenSeedEvent(
	eventSeq int64,
	seedID string,
	eventName string,
	text string,
	bellName string,
	deliveries []GardenSeedBellDelivery,
	now time.Time,
) ([]string, bool, error) {
	if eventSeq <= 0 {
		return nil, false, fmt.Errorf("handle Garden seed event: event_seq must be positive, got %d", eventSeq)
	}
	if seedID == "" {
		return nil, false, fmt.Errorf("handle Garden seed event %d: seed id is required", eventSeq)
	}
	if eventName == "" {
		return nil, false, fmt.Errorf("handle Garden seed event %d: event name is required", eventSeq)
	}
	if bellName == "" && len(deliveries) != 0 {
		return nil, false, fmt.Errorf("handle Garden seed event %d: quiet event has %d deliveries", eventSeq, len(deliveries))
	}
	for _, delivery := range deliveries {
		if delivery.To == (who.Address{}) || delivery.ItemID == "" {
			return nil, false, fmt.Errorf("handle Garden seed event %d: delivery recipient and item id are required", eventSeq)
		}
	}

	s.mu.Lock()
	defer s.mu.Unlock()

	tx, err := s.home.db.Begin()
	if err != nil {
		return nil, false, err
	}
	defer func() { _ = tx.Rollback() }()
	stamp := now.UTC().Format(sortableTimeFormat)
	res, err := tx.Exec(`
		INSERT OR IGNORE INTO garden_seed_event_receipts(event_seq, handled_at)
		VALUES (?, ?)
	`, eventSeq, stamp)
	if err != nil {
		return nil, false, fmt.Errorf("handle Garden seed event %d: write receipt: %w", eventSeq, err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return nil, false, err
	}
	if n == 0 {
		if err := tx.Commit(); err != nil {
			return nil, false, err
		}
		return nil, false, nil
	}

	rung := make([]string, 0, len(deliveries))
	seen := make(map[string]bool, len(deliveries))
	for _, delivery := range deliveries {
		if seen[delivery.To.String()] {
			return nil, false, fmt.Errorf("handle Garden seed event %d: duplicate recipient %s", eventSeq, delivery.To.String())
		}
		seen[delivery.To.String()] = true
		var existingID, held string
		err := tx.QueryRow(`SELECT id, hint FROM inbox_items WHERE address=? AND kind=? AND coalesce_key=? AND read_at=''`, delivery.To.String(), inbox.SeedUpdate, seedID).Scan(&existingID, &held)
		if err == sql.ErrNoRows {
			if err := putInbox(tx, inbox.Item{ID: delivery.ItemID, To: delivery.To, Kind: inbox.SeedUpdate, Source: seedID, Key: seedID, Hint: eventName, Text: text}, now); err != nil {
				return nil, false, err
			}
			if _, err := tx.Exec("UPDATE inbox_items SET bell_name=?, after_seq=? WHERE id=?", bellName, eventSeq-1, delivery.ItemID); err != nil {
				return nil, false, err
			}
			rung = append(rung, delivery.To.String())
			continue
		}
		if err != nil {
			return nil, false, err
		}

		if events.StrongerChange(held, eventName) {
			if _, err := tx.Exec(`UPDATE inbox_items SET hint = ?, text = ? WHERE id = ?`, eventName, text, existingID); err != nil {
				return nil, false, fmt.Errorf("handle Garden seed event %d: promote coalesced delivery %s: %w", eventSeq, existingID, err)
			}
			rung = append(rung, delivery.To.String())
		}
	}
	if err := tx.Commit(); err != nil {
		return nil, false, err
	}
	return rung, true, nil
}

func (s *Store) UnreadGardenSeedMailboxItems(to who.Address) ([]GardenSeedMailboxItem, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	rows, err := s.home.db.Query(`SELECT source_id, bell_name FROM inbox_items
  WHERE address = ? AND kind = ? AND read_at = ''`, to.String(), inbox.SeedUpdate)
	if err != nil {
		return nil, fmt.Errorf("read queued Garden seed mailbox items: %w", err)
	}
	defer rows.Close()
	var items []GardenSeedMailboxItem
	for rows.Next() {
		var item GardenSeedMailboxItem
		item.To = to
		if err := rows.Scan(&item.SeedID, &item.BellName); err != nil {
			return nil, err
		}
		items = append(items, item)
	}
	return items, rows.Err()
}

func (s *Store) PendingGardenSeedMailboxItems() ([]GardenSeedMailboxItem, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	rows, err := s.home.db.Query(`SELECT address, source_id, bell_name FROM inbox_items
  WHERE kind = ? AND read_at = '' ORDER BY address, source_id`, inbox.SeedUpdate)
	if err != nil {
		return nil, fmt.Errorf("read all queued Garden seed mailbox items: %w", err)
	}
	defer rows.Close()
	var items []GardenSeedMailboxItem
	for rows.Next() {
		var item GardenSeedMailboxItem
		var address string
		if err := rows.Scan(&address, &item.SeedID, &item.BellName); err != nil {
			return nil, err
		}
		item.To, err = who.ParseAddress(address)
		if err != nil {
			return nil, err
		}
		items = append(items, item)
	}
	return items, rows.Err()
}

func (s *Store) UnreadAuthorizations() ([]InboxKey, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	rows, err := s.home.db.Query(`SELECT address, coalesce_key FROM inbox_items
  WHERE kind = ? AND read_at = ''`, inbox.Authorization)
	if err != nil {
		return nil, fmt.Errorf("read queued authorizations: %w", err)
	}
	defer rows.Close()
	var keys []InboxKey
	for rows.Next() {
		key := InboxKey{Kind: inbox.Authorization}
		var address string
		if err := rows.Scan(&address, &key.Key); err != nil {
			return nil, err
		}
		if key.To, err = who.ParseAddress(address); err != nil {
			return nil, err
		}
		keys = append(keys, key)
	}
	return keys, rows.Err()
}

func (s *Store) PendingGardenSeedBellNames() ([]string, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	rows, err := s.home.db.Query(`SELECT DISTINCT bell_name FROM inbox_items
	  WHERE kind = ? AND read_at = '' ORDER BY bell_name`, inbox.SeedUpdate)
	if err != nil {
		return nil, fmt.Errorf("read queued Garden seed bell definitions: %w", err)
	}
	defer rows.Close()
	var names []string
	for rows.Next() {
		var name string
		if err := rows.Scan(&name); err != nil {
			return nil, err
		}
		names = append(names, name)
	}
	return names, rows.Err()
}

func (s *Store) UnreadGardenSeedMailboxSeeds(sessionID protocol.SessionID) ([]string, error) {
	items, err := s.UnreadGardenSeedMailboxItems(who.ToSession(sessionID))
	if err != nil {
		return nil, err
	}
	seeds := make([]string, 0, len(items))
	for _, item := range items {
		seeds = append(seeds, item.SeedID)
	}
	return seeds, nil
}
