package store

import (
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

var ErrDraftOwnerGone = errors.New("what the draft belongs to is gone")

type StaleDraftError struct {
	Generation int
}

func (e *StaleDraftError) Error() string {
	return fmt.Sprintf("the draft is already at generation %d", e.Generation)
}

func (p ProfileStore) Drafts() ([]protocol.Draft, error) {
	if !p.valid() {
		return nil, ErrProfileRequired
	}
	return p.store.drafts(p.profileID)
}

func (p ProfileStore) SaveDraft(draft protocol.Draft, at time.Time) error {
	if !p.valid() {
		return ErrProfileRequired
	}
	return p.store.saveDraft(p.profileID, draft, at)
}

func (s *Store) drafts(profileID string) ([]protocol.Draft, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	drafts := []protocol.Draft{}
	if s.home.db == nil {
		return drafts, nil
	}
	rows, err := s.home.db.Query(`SELECT content FROM drafts WHERE profile_id = ? ORDER BY kind, id`, profileID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	for rows.Next() {
		var content string
		if err := rows.Scan(&content); err != nil {
			return nil, err
		}
		var draft protocol.Draft
		if err := json.Unmarshal([]byte(content), &draft); err != nil {
			return nil, fmt.Errorf("read a draft of profile %s: %w", profileID, err)
		}
		drafts = append(drafts, draft)
	}
	return drafts, rows.Err()
}

func (s *Store) saveDraft(profileID string, draft protocol.Draft, at time.Time) error {
	content, err := json.Marshal(draft)
	if err != nil {
		return err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return ErrDraftOwnerGone
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err := draftOwnerLivesTx(tx, profileID, draft.Owner); err != nil {
		return err
	}
	var stored int
	err = tx.QueryRow(`SELECT generation FROM drafts WHERE kind = ? AND id = ?`, draft.Owner.Kind, draft.Owner.ID).Scan(&stored)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return err
	}
	if err == nil && draft.Generation <= stored {
		return &StaleDraftError{Generation: stored}
	}
	if _, err := tx.Exec(`INSERT INTO drafts (profile_id, kind, id, generation, content, updated_at) VALUES (?, ?, ?, ?, ?, ?)
		ON CONFLICT(kind, id) DO UPDATE SET generation = excluded.generation, content = excluded.content, updated_at = excluded.updated_at`,
		profileID, draft.Owner.Kind, draft.Owner.ID, draft.Generation, string(content), at.UTC().Format(sortableTimeFormat)); err != nil {
		return err
	}
	return tx.Commit()
}

func draftOwnerLivesTx(tx *sql.Tx, profileID string, owner protocol.DraftOwner) error {
	switch owner.Kind {
	case protocol.DraftKindChat:
		var lives bool
		if err := tx.QueryRow(`SELECT EXISTS(SELECT 1 FROM sessions WHERE id = ? AND profile_id = ? AND closed_at = '')`, owner.ID, profileID).Scan(&lives); err != nil {
			return err
		}
		if !lives {
			return ErrDraftOwnerGone
		}
		return nil
	}
	return fmt.Errorf("unknown draft kind %q", owner.Kind)
}
