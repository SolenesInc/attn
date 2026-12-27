package store

import (
	"database/sql"
	"encoding/json"
	"errors"
	"time"

	"github.com/victorarias/attn/internal/who"

	"github.com/victorarias/attn/internal/inbox"
)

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
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err := putNewInbox(tx, item, at); err != nil {
		return err
	}
	return tx.Commit()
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

func withdrawInbox(tx *sql.Tx, key InboxKey) error {
	_, err := tx.Exec("DELETE FROM inbox_items WHERE address=? AND kind=? AND coalesce_key=? AND read_at=''", key.To.String(), key.Kind, key.Key)
	return err
}
