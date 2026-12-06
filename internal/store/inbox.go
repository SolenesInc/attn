package store

import (
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"time"

	"github.com/victorarias/attn/internal/garden/events"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/who"

	"github.com/victorarias/attn/internal/inbox"
)

type InboxItem struct {
	inbox.Item
	Attempts    int
	AttemptedAt string
	NotifiedAt  string
	ReadAt      string
	ReadBy      string
	CreatedAt   string
	BellName    string
	AfterSeq    int64
}

type InboxDelivery struct {
	Item InboxItem
	Peer *inbox.Message
}

func (s *Store) InboxItem(id string) (InboxItem, bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return inboxItemByID(s.db, id)
}

type inboxItemQueryer interface {
	QueryRow(query string, args ...any) *sql.Row
}

func scanInboxItem(row *sql.Row) (InboxItem, bool, error) {
	var item InboxItem
	var address string
	var kind string
	err := row.Scan(
		&item.ID, &address, &kind, &item.Source,
		&item.Key, &item.Hint, &item.Text, &item.CreatedAt,
		&item.NotifiedAt, &item.ReadAt, &item.ReadBy, &item.Attempts, &item.AttemptedAt, &item.BellName, &item.AfterSeq,
	)
	if err == sql.ErrNoRows {
		return InboxItem{}, false, nil
	}
	if err != nil {
		return InboxItem{}, false, err
	}
	item.Kind = inbox.Kind(kind)
	item.To, err = who.ParseAddress(address)
	if err != nil {
		return InboxItem{}, false, err
	}
	return item, true, nil
}

func inboxItemByID(queryer inboxItemQueryer, id string) (InboxItem, bool, error) {
	return scanInboxItem(queryer.QueryRow(`
		SELECT id, address, kind, source_id, coalesce_key,
		       hint, text, created_at, notified_at, read_at, read_by, attempts, attempted_at, bell_name, after_seq
		FROM inbox_items WHERE id = ?
	`, id))
}

type inboxDeliveryScanner interface {
	Scan(dest ...any) error
}

func scanInboxDelivery(row inboxDeliveryScanner) (InboxDelivery, error) {
	var (
		delivery                     InboxDelivery
		kind                         string
		address                      string
		peerID, peerSender, body, at string
		turn                         protocol.PeerTurn
		asUser                       bool
		notice                       string
	)
	if err := row.Scan(
		&delivery.Item.ID, &address, &kind,
		&delivery.Item.Source, &delivery.Item.Key, &delivery.Item.Hint,
		&delivery.Item.Text, &delivery.Item.CreatedAt, &delivery.Item.NotifiedAt,
		&delivery.Item.ReadAt, &delivery.Item.ReadBy, &delivery.Item.Attempts, &delivery.Item.AttemptedAt, &delivery.Item.BellName, &delivery.Item.AfterSeq, &notice, &peerID, &peerSender, &body, &at, &turn, &asUser,
	); err != nil {
		return InboxDelivery{}, err
	}
	if notice != "" {
		if err := json.Unmarshal([]byte(notice), &delivery.Item.Notice); err != nil {
			return InboxDelivery{}, fmt.Errorf("inbox item %s notice: %w", delivery.Item.ID, err)
		}
	}
	delivery.Item.Kind = inbox.Kind(kind)
	var err error
	delivery.Item.To, err = who.ParseAddress(address)
	if err != nil {
		return InboxDelivery{}, err
	}
	if delivery.Item.Kind == inbox.PeerMessage {
		if peerID == "" {
			return InboxDelivery{}, fmt.Errorf("peer mailbox item %s has no peer message", delivery.Item.ID)
		}
		sender, err := who.ParseParty(peerSender)
		if err != nil {
			return InboxDelivery{}, fmt.Errorf("peer message %s: %w", peerID, err)
		}
		delivery.Peer = &inbox.Message{ID: peerID, Sender: sender, Body: body, CreatedAt: at, Turn: turn, AsUser: asUser}
	}
	return delivery, nil
}

func normalizeAgentInboxLimit(limit int) int {
	if limit <= 0 {
		return inbox.DefaultInboxLimit
	}
	if limit > inbox.MaxInboxLimit {
		return inbox.MaxInboxLimit
	}
	return limit
}

func (s *Store) UnreadInboxDeliveries(addresses ...who.Address) ([]InboxDelivery, error) {
	s.mu.Lock()
	defer s.mu.Unlock()

	rows, err := s.db.Query(`
		SELECT `+inboxDeliveryColumns+`
		FROM inbox_items i
		LEFT JOIN peer_messages p ON i.kind = ? AND p.id = i.source_id
		WHERE i.address IN (SELECT value FROM json_each(?)) AND i.read_at = ''
		ORDER BY i.created_at, i.id
	`, inbox.PeerMessage, inboxAddressJSON(addresses))
	if err != nil {
		return nil, fmt.Errorf("list unread inbox items: %w", err)
	}
	defer rows.Close()

	deliveries := []InboxDelivery{}
	for rows.Next() {
		delivery, err := scanInboxDelivery(rows)
		if err != nil {
			return nil, fmt.Errorf("scan unread inbox item: %w", err)
		}
		deliveries = append(deliveries, delivery)
	}
	return deliveries, rows.Err()
}

type InboxBatch struct {
	Deliveries []InboxDelivery
	Read       []InboxDelivery
	Remaining  int
}

const inboxDeliveryColumns = `i.id, i.address, i.kind, i.source_id, i.coalesce_key,
		       i.hint, i.text, i.created_at, i.notified_at, i.read_at, i.read_by, i.attempts, i.attempted_at, i.bell_name, i.after_seq, i.notice,
		       COALESCE(p.id, ''), COALESCE(p.sender, ''),
		       COALESCE(p.body, ''), COALESCE(p.created_at, ''), COALESCE(p.turn, ''), COALESCE(p.as_user, 0)`

func queryInboxDeliveries(tx *sql.Tx, query string, args ...any) ([]InboxDelivery, error) {
	rows, err := tx.Query(query, args...)
	if err != nil {
		return nil, fmt.Errorf("list unread inbox items: %w", err)
	}
	defer rows.Close()
	deliveries := []InboxDelivery{}
	for rows.Next() {
		delivery, err := scanInboxDelivery(rows)
		if err != nil {
			return nil, fmt.Errorf("scan unread inbox item: %w", err)
		}
		deliveries = append(deliveries, delivery)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("list unread inbox items: %w", err)
	}
	return deliveries, nil
}

func (s *Store) ReadInbox(addresses []who.Address, readBy protocol.SessionID, limit int, at time.Time) (InboxBatch, error) {
	addressJSON := inboxAddressJSON(addresses)
	s.mu.Lock()
	defer s.mu.Unlock()

	tx, err := s.db.Begin()
	if err != nil {
		return InboxBatch{}, err
	}
	defer tx.Rollback()
	deliveries, err := queryInboxDeliveries(tx, `
		SELECT `+inboxDeliveryColumns+`
		FROM inbox_items i
		LEFT JOIN peer_messages p ON i.kind = ? AND p.id = i.source_id
		WHERE i.address IN (SELECT value FROM json_each(?)) AND i.read_at = '' AND i.kind NOT IN (SELECT value FROM json_each(?))
		ORDER BY i.created_at, i.id
		LIMIT ?
	`, inbox.PeerMessage, addressJSON, typedKindsJSON(), normalizeAgentInboxLimit(limit))
	if err != nil {
		return InboxBatch{}, err
	}
	var seeds, ids []string
	for _, delivery := range deliveries {
		ids = append(ids, delivery.Item.ID)
		if delivery.Item.Kind == inbox.SeedUpdate {
			seeds = append(seeds, delivery.Item.Source)
		}
	}
	copies, err := queryInboxDeliveries(tx, `
		SELECT `+inboxDeliveryColumns+`
		FROM inbox_items i
		LEFT JOIN peer_messages p ON i.kind = ? AND p.id = i.source_id
		WHERE i.address IN (SELECT value FROM json_each(?)) AND i.read_at = '' AND i.kind = ?
		  AND i.coalesce_key IN (SELECT value FROM json_each(?)) AND i.id NOT IN (SELECT value FROM json_each(?))
		ORDER BY i.created_at, i.id
	`, inbox.PeerMessage, addressJSON, inbox.SeedUpdate, jsonStrings(seeds), jsonStrings(ids))
	if err != nil {
		return InboxBatch{}, err
	}
	deliveries = append(deliveries, copies...)

	stamp := at.UTC().Format(sortableTimeFormat)
	for i := range deliveries {
		res, err := tx.Exec(`
			UPDATE inbox_items
			SET notified_at = CASE WHEN notified_at = '' THEN ? ELSE notified_at END,
			    read_at = ?, read_by = ?
			WHERE id = ? AND address IN (SELECT value FROM json_each(?)) AND read_at = ''
		`, stamp, stamp, readBy, deliveries[i].Item.ID, addressJSON)
		if err != nil {
			return InboxBatch{}, fmt.Errorf("read inbox item %s: %w", deliveries[i].Item.ID, err)
		}
		changed, err := res.RowsAffected()
		if err != nil {
			return InboxBatch{}, err
		}
		if changed != 1 {
			return InboxBatch{}, fmt.Errorf("read inbox item %s: receipt was not written", deliveries[i].Item.ID)
		}
		if deliveries[i].Item.NotifiedAt == "" {
			deliveries[i].Item.NotifiedAt = stamp
		}
		deliveries[i].Item.ReadAt = stamp
		deliveries[i].Item.ReadBy = string(readBy)
	}

	if err := acknowledgeRead(tx, readBy, addresses...); err != nil {
		return InboxBatch{}, err
	}
	var remaining int
	if err := tx.QueryRow(`
		SELECT COUNT(DISTINCT CASE WHEN kind = ? THEN coalesce_key ELSE id END) FROM inbox_items
		WHERE address IN (SELECT value FROM json_each(?)) AND read_at = '' AND kind NOT IN (SELECT value FROM json_each(?))
	`, inbox.SeedUpdate, addressJSON, typedKindsJSON()).Scan(&remaining); err != nil {
		return InboxBatch{}, fmt.Errorf("count unread inbox items: %w", err)
	}
	if err := tx.Commit(); err != nil {
		return InboxBatch{}, err
	}
	return InboxBatch{Deliveries: oneUpdatePerSeed(deliveries), Read: deliveries, Remaining: remaining}, nil
}

func oneUpdatePerSeed(deliveries []InboxDelivery) []InboxDelivery {
	out := make([]InboxDelivery, 0, len(deliveries))
	first := map[string]int{}
	for _, delivery := range deliveries {
		if delivery.Item.Kind != inbox.SeedUpdate {
			out = append(out, delivery)
			continue
		}
		at, seen := first[delivery.Item.Source]
		if !seen {
			first[delivery.Item.Source] = len(out)
			out = append(out, delivery)
			continue
		}
		held := &out[at].Item
		if events.StrongerChange(held.Hint, delivery.Item.Hint) {
			held.Hint, held.Text = delivery.Item.Hint, delivery.Item.Text
		}
		held.AfterSeq = min(held.AfterSeq, delivery.Item.AfterSeq)
	}
	return out
}

func (s *Store) ReadGardenSeedInboxItems(to who.Address, readBy protocol.SessionID, seedID string, at time.Time) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.db.Begin()
	if err != nil {
		return false, err
	}
	defer tx.Rollback()
	stamp := at.UTC().Format(sortableTimeFormat)
	result, err := tx.Exec(`UPDATE inbox_items SET notified_at=CASE WHEN notified_at='' THEN ? ELSE notified_at END,read_at=?,read_by=? WHERE address=? AND kind=? AND coalesce_key=? AND read_at=''`, stamp, stamp, readBy, to.String(), inbox.SeedUpdate, seedID)
	if err != nil {
		return false, err
	}
	changed, err := result.RowsAffected()
	if err != nil {
		return false, err
	}
	if changed > 0 {
		if err := acknowledgeRead(tx, readBy, to); err != nil {
			return false, err
		}
	}
	return changed > 0, tx.Commit()
}

func jsonStrings(values []string) string {
	data, _ := json.Marshal(values)
	return string(data)
}

func typedKindsJSON() string {
	data, _ := json.Marshal(inbox.TypedKinds())
	return string(data)
}

func inboxAddressJSON(addresses []who.Address) string {
	values := make([]string, len(addresses))
	for i, a := range addresses {
		values[i] = a.String()
	}
	data, _ := json.Marshal(values)
	return string(data)
}

type InboxKey struct {
	To   who.Address
	Kind inbox.Kind
	Key  string
}

func (s *Store) PutInbox(item inbox.Item, at time.Time) (string, error) {
	err := s.PutNewInbox(item, at)
	if err != nil && !errors.Is(err, ErrInboxItemExists) {
		return "", err
	}
	return item.ID, nil
}

var ErrInboxItemExists = errors.New("inbox item already exists")

func (s *Store) PutNewInbox(item inbox.Item, at time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err := putNewInbox(tx, item, at); err != nil {
		return err
	}
	return tx.Commit()
}
func (s *Store) PutInboxWithNote(item inbox.Item, note DocumentWrite, fact BusEvent, events []BusEvent, now time.Time) (DocumentWriteResult, []int64, error) {
	results, eventSeqs, err := s.commitDocumentWrites([]DocumentCommit{{Write: note, Fact: fact}}, events, now, true, func(tx *sql.Tx) (bool, error) {
		return true, putNewInbox(tx, item, now)
	})
	if err != nil {
		return DocumentWriteResult{}, nil, err
	}
	return results[0], eventSeqs, nil
}

func putInbox(tx *sql.Tx, item inbox.Item, at time.Time) error {
	err := putNewInbox(tx, item, at)
	if errors.Is(err, ErrInboxItemExists) {
		return nil
	}
	return err
}

func putNewInbox(tx *sql.Tx, item inbox.Item, at time.Time) error {
	if _, err := who.ParseAddress(item.To.String()); err != nil {
		return err
	}
	var exists bool
	if err := tx.QueryRow("SELECT EXISTS(SELECT 1 FROM inbox_items WHERE id=?)", item.ID).Scan(&exists); err != nil {
		return err
	}
	if exists {
		return ErrInboxItemExists
	}
	if item.Key != "" {
		if err := withdrawInbox(tx, InboxKey{To: item.To, Kind: item.Kind, Key: item.Key}); err != nil {
			return err
		}
	}
	notice := ""
	if item.Notice != nil {
		encoded, err := json.Marshal(item.Notice)
		if err != nil {
			return err
		}
		notice = string(encoded)
	}
	_, err := tx.Exec(`INSERT INTO inbox_items(id,address,kind,source_id,coalesce_key,hint,text,notice,created_at) VALUES(?,?,?,?,?,?,?,?,?)`, item.ID, item.To.String(), item.Kind, item.Source, item.Key, item.Hint, item.Text, notice, at.UTC().Format(sortableTimeFormat))
	return err
}
func (s *Store) WithdrawInbox(to who.Address, kind inbox.Kind, key string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err := withdrawInbox(tx, InboxKey{To: to, Kind: kind, Key: key}); err != nil {
		return err
	}
	return tx.Commit()
}

func withdrawInbox(tx *sql.Tx, key InboxKey) error {
	_, err := tx.Exec("DELETE FROM inbox_items WHERE address=? AND kind=? AND coalesce_key=? AND read_at=''", key.To.String(), key.Kind, key.Key)
	return err
}

type InboxAttempt struct {
	Live     int
	Typed    int
	FromUser int
	Unread   int
	Last     time.Time
}

func (s *Store) InboxAttempt(to who.Address) (InboxAttempt, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	result := InboxAttempt{}
	var last string
	if err := s.db.QueryRow(`SELECT COALESCE((SELECT outstanding_at FROM inbox_delivery WHERE address=?),'')`, to.String()).Scan(&last); err != nil {
		return result, err
	}
	result.Last, _ = time.Parse(time.RFC3339Nano, last)
	err := s.db.QueryRow(`
		SELECT COUNT(*),
		       COALESCE(SUM(i.attempts < ?),0),
		       COALESCE(SUM(i.kind IN (SELECT value FROM json_each(?)) OR p.turn <> '' OR p.as_user),0),
		       COALESCE(SUM(i.kind IN (SELECT value FROM json_each(?)) OR p.as_user),0)
		FROM inbox_items i
		LEFT JOIN peer_messages p ON i.kind = ? AND p.id = i.source_id
		WHERE i.address=? AND i.read_at=''`, inbox.MaxAttempts, typedKindsJSON(), typedKindsJSON(), inbox.PeerMessage, to.String()).Scan(&result.Unread, &result.Live, &result.Typed, &result.FromUser)
	return result, err
}

func (s *Store) SessionInbox(session protocol.SessionID, addresses []who.Address) (InboxAttempt, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	result := InboxAttempt{}
	var last string
	if err := s.db.QueryRow(`SELECT COALESCE((SELECT rung_at FROM inbox_doorbells WHERE session_id=?),'')`, session).Scan(&last); err != nil {
		return result, err
	}
	result.Last, _ = time.Parse(time.RFC3339Nano, last)
	err := s.db.QueryRow(`
		SELECT COUNT(*),
		       COALESCE(SUM(i.attempts < ?),0),
		       COALESCE(SUM(i.kind IN (SELECT value FROM json_each(?)) OR p.turn <> '' OR p.as_user),0),
		       COALESCE(SUM(i.kind IN (SELECT value FROM json_each(?)) OR p.as_user),0)
		FROM inbox_items i
		LEFT JOIN peer_messages p ON i.kind = ? AND p.id = i.source_id
		WHERE i.address IN (SELECT value FROM json_each(?)) AND i.read_at=''`, inbox.MaxAttempts, typedKindsJSON(), typedKindsJSON(), inbox.PeerMessage, inboxAddressJSON(addresses)).Scan(&result.Unread, &result.Live, &result.Typed, &result.FromUser)
	return result, err
}

func (s *Store) EndInboxWake(a who.Address) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	_, err := s.db.Exec(`DELETE FROM inbox_delivery WHERE address=?`, a.String())
	return err
}

func (s *Store) StampInboxWake(to who.Address, session protocol.SessionID, at time.Time) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.db.Begin()
	if err != nil {
		return false, err
	}
	defer tx.Rollback()
	result, err := tx.Exec(`UPDATE inbox_items SET attempts=attempts+1,attempted_at=? WHERE address=? AND read_at='' AND attempts<?`, at.UTC().Format(sortableTimeFormat), to.String(), inbox.MaxAttempts)
	if err != nil {
		return false, err
	}
	changed, err := result.RowsAffected()
	if err != nil || changed == 0 {
		return false, err
	}
	if err := setInboxOutstanding(tx, to, at); err != nil {
		return false, err
	}
	if _, err := tx.Exec(`INSERT INTO inbox_doorbells(session_id,rung_at) VALUES(?,?) ON CONFLICT(session_id) DO UPDATE SET rung_at=excluded.rung_at`, session, InboxRingStamp(at)); err != nil {
		return false, err
	}
	return true, tx.Commit()
}

func (s *Store) ForgetDoorbell(session protocol.SessionID) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	_, err := s.db.Exec(`DELETE FROM inbox_doorbells WHERE session_id=?`, session)
	return err
}
func InboxRingStamp(at time.Time) string { return at.UTC().Format(sortableTimeFormat) }

func (s *Store) PendingDoorbellInput(session protocol.SessionID) (string, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	var raw string
	err := s.db.QueryRow(`SELECT COALESCE((SELECT pending_input FROM inbox_doorbells WHERE session_id=?),'')`, session).Scan(&raw)
	return raw, err
}

func (s *Store) SavePendingDoorbellInput(session protocol.SessionID, raw string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	_, err := s.db.Exec(`INSERT INTO inbox_doorbells(session_id,rung_at,pending_input) VALUES(?,'',?) ON CONFLICT(session_id) DO UPDATE SET pending_input=excluded.pending_input`, session, raw)
	return err
}

func clearPendingDoorbellInput(tx *sql.Tx, session protocol.SessionID) error {
	if _, err := tx.Exec(`UPDATE inbox_doorbells SET pending_input='' WHERE session_id=?`, session); err != nil {
		return err
	}
	_, err := tx.Exec(`DELETE FROM inbox_doorbells WHERE session_id=? AND rung_at='' AND pending_input=''`, session)
	return err
}

func (s *Store) ClearPendingDoorbellInput(session protocol.SessionID) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err := clearPendingDoorbellInput(tx, session); err != nil {
		return err
	}
	return tx.Commit()
}

func (s *Store) RingSession(session protocol.SessionID, addresses []who.Address, opened who.Address, typed []string, held bool, notified bool, at time.Time) (string, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	stamp := InboxRingStamp(at)
	addressJSON := inboxAddressJSON(addresses)
	tx, err := s.db.Begin()
	if err != nil {
		return "", err
	}
	defer tx.Rollback()
	for _, id := range typed {
		if _, err := tx.Exec(`UPDATE inbox_items SET notified_at=CASE WHEN notified_at='' THEN ? ELSE notified_at END,read_at=?,read_by=?,held=? WHERE id=? AND address IN (SELECT value FROM json_each(?)) AND read_at=''`, stamp, stamp, session, held, id, addressJSON); err != nil {
			return "", fmt.Errorf("read typed inbox item %s: %w", id, err)
		}
	}
	if err := clearPendingDoorbellInput(tx, session); err != nil {
		return "", err
	}
	var unread bool
	if err := tx.QueryRow(`SELECT EXISTS(SELECT 1 FROM inbox_items WHERE address IN (SELECT value FROM json_each(?)) AND read_at='')`, addressJSON).Scan(&unread); err != nil {
		return "", err
	}
	if !unread {
		if err := acknowledgeRead(tx, session, addresses...); err != nil {
			return "", err
		}
		return stamp, tx.Commit()
	}
	if !notified {
		return stamp, tx.Commit()
	}
	openedAddress := ""
	if !opened.IsZero() {
		openedAddress = opened.String()
	}
	result, err := tx.Exec(`UPDATE inbox_items SET attempts=attempts+CASE WHEN attempts<? AND (address<>? OR attempts=0) THEN 1 ELSE 0 END,attempted_at=?,notified_at=CASE WHEN notified_at='' THEN ? ELSE notified_at END WHERE address IN (SELECT value FROM json_each(?)) AND read_at=''`, inbox.MaxAttempts, openedAddress, stamp, stamp, addressJSON)
	if err != nil {
		return "", err
	}
	changed, err := result.RowsAffected()
	if err != nil {
		return "", err
	}
	if changed > 0 {
		if _, err := tx.Exec(`INSERT INTO inbox_doorbells(session_id,rung_at) VALUES(?,?) ON CONFLICT(session_id) DO UPDATE SET rung_at=excluded.rung_at`, session, stamp); err != nil {
			return "", err
		}
	}
	return stamp, tx.Commit()
}

func (s *Store) ReturnInboxRing(session protocol.SessionID, addresses []who.Address, typed []string, notified bool, stamp string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	addressJSON := inboxAddressJSON(addresses)
	tx, err := s.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	for _, id := range typed {
		if _, err := tx.Exec(`UPDATE inbox_items SET read_at='',read_by='',held=0,notified_at=CASE WHEN notified_at=? THEN '' ELSE notified_at END WHERE id=? AND address IN (SELECT value FROM json_each(?)) AND read_at=?`, stamp, id, addressJSON, stamp); err != nil {
			return fmt.Errorf("return typed inbox item %s: %w", id, err)
		}
	}
	if notified {
		if _, err := tx.Exec(`UPDATE inbox_items SET attempts=MAX(attempts-1,0),attempted_at='',notified_at=CASE WHEN notified_at=? THEN '' ELSE notified_at END WHERE address IN (SELECT value FROM json_each(?)) AND read_at='' AND attempted_at=?`, stamp, addressJSON, stamp); err != nil {
			return err
		}
		if _, err := tx.Exec(`UPDATE inbox_doorbells SET rung_at='' WHERE session_id=? AND rung_at=?`, session, stamp); err != nil {
			return err
		}
		if _, err := tx.Exec(`DELETE FROM inbox_doorbells WHERE session_id=? AND rung_at='' AND pending_input=''`, session); err != nil {
			return err
		}
	}
	return tx.Commit()
}
func setInboxOutstanding(tx *sql.Tx, to who.Address, at time.Time) error {
	_, err := tx.Exec(`INSERT INTO inbox_delivery(address,outstanding_at) VALUES(?,?) ON CONFLICT(address) DO UPDATE SET outstanding_at=excluded.outstanding_at`, to.String(), at.UTC().Format(sortableTimeFormat))
	return err
}

func acknowledgeRead(tx *sql.Tx, reader protocol.SessionID, addresses ...who.Address) error {
	if _, err := tx.Exec(`DELETE FROM inbox_delivery WHERE address IN (SELECT value FROM json_each(?))`, inboxAddressJSON(addresses)); err != nil {
		return err
	}
	return endDoorbell(tx, reader)
}

func endDoorbell(tx *sql.Tx, session protocol.SessionID) error {
	if _, err := tx.Exec(`DELETE FROM inbox_doorbells WHERE session_id=? AND pending_input=''`, session); err != nil {
		return err
	}
	_, err := tx.Exec(`UPDATE inbox_doorbells SET rung_at='' WHERE session_id=?`, session)
	return err
}
func (s *Store) UnreadInboxAddresses() ([]who.Address, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	rows, err := s.db.Query("SELECT DISTINCT address FROM inbox_items WHERE read_at='' ORDER BY address")
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var result []who.Address
	for rows.Next() {
		var value string
		if err := rows.Scan(&value); err != nil {
			return nil, err
		}
		a, err := who.ParseAddress(value)
		if err != nil {
			return nil, err
		}
		result = append(result, a)
	}
	return result, rows.Err()
}

func (s *Store) PendingSeedInboxAddresses() ([]who.Address, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	rows, err := s.db.Query(`SELECT address FROM inbox_items WHERE address >= 'seed:' AND address < 'seed;' AND read_at=''
		UNION SELECT address FROM inbox_delivery WHERE address >= 'seed:' AND address < 'seed;' AND outstanding_at<>'' ORDER BY address`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var addresses []who.Address
	for rows.Next() {
		var value string
		if err := rows.Scan(&value); err != nil {
			return nil, err
		}
		address, err := who.ParseAddress(value)
		if err != nil {
			return nil, err
		}
		addresses = append(addresses, address)
	}
	return addresses, rows.Err()
}

func (s *Store) ReadInboxItem(id, readBy string, addresses []who.Address, at time.Time) (InboxItem, bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.db.Begin()
	if err != nil {
		return InboxItem{}, false, err
	}
	defer tx.Rollback()
	item, found, err := inboxItemByID(tx, id)
	if err != nil {
		return InboxItem{}, false, err
	}
	allowed := false
	for _, address := range addresses {
		if address == item.To {
			allowed = true
		}
	}
	if !found || !allowed {
		return InboxItem{}, false, fmt.Errorf("item %s does not belong to this inbox", id)
	}
	readNow := item.ReadAt == ""
	if readNow {
		stamp := at.UTC().Format(sortableTimeFormat)
		_, err := tx.Exec(`UPDATE inbox_items SET notified_at=CASE WHEN notified_at='' THEN ? ELSE notified_at END,read_at=?,read_by=? WHERE id=?`, stamp, stamp, readBy, id)
		if err != nil {
			return InboxItem{}, false, err
		}
		if item.NotifiedAt == "" {
			item.NotifiedAt = stamp
		}
		item.ReadAt, item.ReadBy = stamp, readBy
		if err := acknowledgeRead(tx, protocol.SessionID(readBy), item.To); err != nil {
			return InboxItem{}, false, err
		}
	}
	return item, readNow, tx.Commit()
}
