package store

import (
	"database/sql"
	"encoding/json"
	"errors"
	"time"

	"github.com/victorarias/attn/internal/stepclock"
)

// Tripwire above normal concurrent editing burst (measured max single-session ops < 50);
// clients older than this catch up via a fresh doc_block_snapshot.
const maxAttnDocSidecarOps = 500

type AttnDocSidecarRow struct {
	ProfileID string
	DocKey    string
	Rev       int
	State     json.RawMessage
	UpdatedAt string
}

type AttnDocSidecarOp struct {
	Rev       int
	OpID      string
	ClientID  string
	Ops       json.RawMessage
	Author    json.RawMessage
	CreatedAt string
}

func (s *Store) AttnDocSidecar(profileID, docKey string) (AttnDocSidecarRow, bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	var row AttnDocSidecarRow
	var state string
	err := s.home.db.QueryRow(
		`SELECT profile_id, doc_key, rev, state, updated_at FROM attndoc_sidecar WHERE profile_id = ? AND doc_key = ?`,
		profileID, docKey,
	).Scan(&row.ProfileID, &row.DocKey, &row.Rev, &state, &row.UpdatedAt)
	if errors.Is(err, sql.ErrNoRows) {
		return AttnDocSidecarRow{}, false, nil
	}
	if err != nil {
		return AttnDocSidecarRow{}, false, err
	}
	row.State = json.RawMessage(state)
	return row, true, nil
}

func (s *Store) SaveAttnDocSidecar(profileID, docKey string, rev int, state json.RawMessage) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if len(state) == 0 {
		state = json.RawMessage(`{}`)
	}
	now := stepclock.Process().Wall().UTC().Format(time.RFC3339Nano)
	_, err := s.home.db.Exec(
		`INSERT INTO attndoc_sidecar (profile_id, doc_key, rev, state, updated_at)
		 VALUES (?, ?, ?, ?, ?)
		 ON CONFLICT(profile_id, doc_key) DO UPDATE SET rev = excluded.rev, state = excluded.state, updated_at = excluded.updated_at`,
		profileID, docKey, rev, string(state), now,
	)
	return err
}

func (s *Store) AppendAttnDocSidecarOp(profileID, docKey string, op AttnDocSidecarOp, state json.RawMessage) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if len(state) == 0 {
		state = json.RawMessage(`{}`)
	}
	if len(op.Author) == 0 {
		op.Author = json.RawMessage(`{}`)
	}
	now := stepclock.Process().Wall().UTC().Format(time.RFC3339Nano)
	if op.CreatedAt == "" {
		op.CreatedAt = now
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, err := tx.Exec(
		`INSERT INTO attndoc_sidecar (profile_id, doc_key, rev, state, updated_at)
		 VALUES (?, ?, ?, ?, ?)
		 ON CONFLICT(profile_id, doc_key) DO UPDATE SET rev = excluded.rev, state = excluded.state, updated_at = excluded.updated_at`,
		profileID, docKey, op.Rev, string(state), now,
	); err != nil {
		return err
	}
	if _, err := tx.Exec(
		`INSERT INTO attndoc_sidecar_ops (profile_id, doc_key, rev, op_id, client_id, ops, author, created_at)
		 VALUES (?, ?, ?, ?, ?, ?, ?, ?)`,
		profileID, docKey, op.Rev, op.OpID, op.ClientID, string(op.Ops), string(op.Author), op.CreatedAt,
	); err != nil {
		return err
	}
	if op.Rev > maxAttnDocSidecarOps {
		if _, err := tx.Exec(
			`DELETE FROM attndoc_sidecar_ops WHERE profile_id = ? AND doc_key = ? AND rev <= ?`,
			profileID, docKey, op.Rev-maxAttnDocSidecarOps,
		); err != nil {
			return err
		}
	}
	return tx.Commit()
}

func (s *Store) AttnDocSidecarOpsSince(profileID, docKey string, sinceRev int) ([]AttnDocSidecarOp, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	rows, err := s.home.db.Query(
		`SELECT rev, op_id, client_id, ops, author, created_at
		 FROM attndoc_sidecar_ops
		 WHERE profile_id = ? AND doc_key = ? AND rev > ?
		 ORDER BY rev`,
		profileID, docKey, sinceRev,
	)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []AttnDocSidecarOp
	for rows.Next() {
		var op AttnDocSidecarOp
		var opsRaw, authorRaw string
		if err := rows.Scan(&op.Rev, &op.OpID, &op.ClientID, &opsRaw, &authorRaw, &op.CreatedAt); err != nil {
			return nil, err
		}
		op.Ops = json.RawMessage(opsRaw)
		op.Author = json.RawMessage(authorRaw)
		out = append(out, op)
	}
	return out, rows.Err()
}

func (s *Store) FindAttnDocSidecarOpByID(profileID, docKey, opID string) (AttnDocSidecarOp, bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	var op AttnDocSidecarOp
	var opsRaw, authorRaw string
	err := s.home.db.QueryRow(
		`SELECT rev, op_id, client_id, ops, author, created_at
		 FROM attndoc_sidecar_ops
		 WHERE profile_id = ? AND doc_key = ? AND op_id = ?`,
		profileID, docKey, opID,
	).Scan(&op.Rev, &op.OpID, &op.ClientID, &opsRaw, &authorRaw, &op.CreatedAt)
	if errors.Is(err, sql.ErrNoRows) {
		return AttnDocSidecarOp{}, false, nil
	}
	if err != nil {
		return AttnDocSidecarOp{}, false, err
	}
	op.Ops = json.RawMessage(opsRaw)
	op.Author = json.RawMessage(authorRaw)
	return op, true, nil
}

func (s *Store) DeleteAttnDocSidecar(profileID, docKey string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, err := tx.Exec(`DELETE FROM attndoc_sidecar_ops WHERE profile_id = ? AND doc_key = ?`, profileID, docKey); err != nil {
		return err
	}
	if _, err := tx.Exec(`DELETE FROM attndoc_sidecar WHERE profile_id = ? AND doc_key = ?`, profileID, docKey); err != nil {
		return err
	}
	return tx.Commit()
}
