package store

import (
	"database/sql"
	"encoding/json"
	"errors"
)

// LiveDoc is a live Notebook document's row: Written is the document as of WrittenRev, whose text the
// file held when the daemon last wrote or read it, and Ops are the entries confirmed since, in rev
// order. Reconcile is what the daemon knows about outside writes between write-outs.
type LiveDoc struct {
	Path       string
	WrittenRev int
	Written    json.RawMessage
	Reconcile  json.RawMessage
	Ops        []LiveDocOp
}

type LiveDocOp struct {
	Rev   int
	Entry json.RawMessage
}

// LiveDocCollabRow holds only the persisted collab snapshot field and subsequent collab journal
// entries for a live document row, avoiding loading document text when querying Collab state.
type LiveDocCollabRow struct {
	Path          string
	WrittenCollab json.RawMessage
	CollabOps     []json.RawMessage
}

// HasLiveDoc answers whether a row exists in live_docs for path.
func (s *Store) HasLiveDoc(path string) (bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	var exists int
	err := s.db.QueryRow(`SELECT 1 FROM live_docs WHERE path = ?`, path).Scan(&exists)
	if errors.Is(err, sql.ErrNoRows) {
		return false, nil
	}
	return err == nil, err
}

// LiveDocCollab answers the persisted collab metadata for path without decoding document text.
func (s *Store) LiveDocCollab(path string) (LiveDocCollabRow, bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	var writtenRev int
	var writtenCollab sql.NullString
	err := s.db.QueryRow(`SELECT written_rev, json_extract(written, '$.collab') FROM live_docs WHERE path = ?`, path).
		Scan(&writtenRev, &writtenCollab)
	if errors.Is(err, sql.ErrNoRows) {
		return LiveDocCollabRow{}, false, nil
	}
	if err != nil {
		return LiveDocCollabRow{}, false, err
	}
	out := LiveDocCollabRow{Path: path}
	if writtenCollab.Valid {
		out.WrittenCollab = json.RawMessage(writtenCollab.String)
	}
	rows, err := s.db.Query(`SELECT json_extract(entry, '$.collab') FROM live_doc_ops
		WHERE path = ? AND rev > ? AND json_extract(entry, '$.kind') = 'collab' ORDER BY rev`, path, writtenRev)
	if err != nil {
		return LiveDocCollabRow{}, false, err
	}
	defer rows.Close()
	for rows.Next() {
		var raw sql.NullString
		if err := rows.Scan(&raw); err != nil {
			return LiveDocCollabRow{}, false, err
		}
		if raw.Valid {
			out.CollabOps = append(out.CollabOps, json.RawMessage(raw.String))
		} else {
			out.CollabOps = append(out.CollabOps, nil)
		}
	}
	return out, true, rows.Err()
}

// ListCollabLiveDocs returns rows that carry persisted collab metadata or uncompacted collab ops.
func (s *Store) ListCollabLiveDocs() ([]LiveDocCollabRow, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	rows, err := s.db.Query(`SELECT path, written_rev, json_extract(written, '$.collab') FROM live_docs
		WHERE json_extract(written, '$.collab.active') = 1
		   OR EXISTS (
		       SELECT 1 FROM live_doc_ops
		       WHERE live_doc_ops.path = live_docs.path
		         AND live_doc_ops.rev > live_docs.written_rev
		         AND json_extract(live_doc_ops.entry, '$.kind') = 'collab'
		   )`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	type seed struct {
		row        LiveDocCollabRow
		writtenRev int
	}
	var seeds []seed
	for rows.Next() {
		var item seed
		var writtenCollab sql.NullString
		if err := rows.Scan(&item.row.Path, &item.writtenRev, &writtenCollab); err != nil {
			return nil, err
		}
		if writtenCollab.Valid {
			item.row.WrittenCollab = json.RawMessage(writtenCollab.String)
		}
		seeds = append(seeds, item)
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	out := make([]LiveDocCollabRow, 0, len(seeds))
	for _, item := range seeds {
		opRows, err := s.db.Query(`SELECT json_extract(entry, '$.collab') FROM live_doc_ops
			WHERE path = ? AND rev > ? AND json_extract(entry, '$.kind') = 'collab' ORDER BY rev`, item.row.Path, item.writtenRev)
		if err != nil {
			return nil, err
		}
		for opRows.Next() {
			var raw sql.NullString
			if err := opRows.Scan(&raw); err != nil {
				_ = opRows.Close()
				return nil, err
			}
			if raw.Valid {
				item.row.CollabOps = append(item.row.CollabOps, json.RawMessage(raw.String))
			} else {
				item.row.CollabOps = append(item.row.CollabOps, nil)
			}
		}
		err = opRows.Err()
		_ = opRows.Close()
		if err != nil {
			return nil, err
		}
		out = append(out, item.row)
	}
	return out, nil
}

// LiveDoc answers the row of the document at path, with its journal, or false when it has none.
func (s *Store) LiveDoc(path string) (LiveDoc, bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	doc := LiveDoc{Path: path}
	var written, reconcile string
	err := s.db.QueryRow(`SELECT written_rev, written, reconcile FROM live_docs WHERE path = ?`, path).
		Scan(&doc.WrittenRev, &written, &reconcile)
	if errors.Is(err, sql.ErrNoRows) {
		return LiveDoc{}, false, nil
	}
	if err != nil {
		return LiveDoc{}, false, err
	}
	doc.Written, doc.Reconcile = json.RawMessage(written), json.RawMessage(reconcile)
	rows, err := s.db.Query(`SELECT rev, entry FROM live_doc_ops WHERE path = ? AND rev > ? ORDER BY rev`, path, doc.WrittenRev)
	if err != nil {
		return LiveDoc{}, false, err
	}
	defer rows.Close()
	for rows.Next() {
		var op LiveDocOp
		var entry string
		if err := rows.Scan(&op.Rev, &entry); err != nil {
			return LiveDoc{}, false, err
		}
		op.Entry = json.RawMessage(entry)
		doc.Ops = append(doc.Ops, op)
	}
	return doc, true, rows.Err()
}

// AppendLiveDocOp journals one confirmed entry and stores the reconcile state as it stands after it,
// in one transaction.
func (s *Store) AppendLiveDocOp(path string, op LiveDocOp, reconcile json.RawMessage) error {
	return s.liveDocTx(func(tx *sql.Tx) error {
		if _, err := tx.Exec(`INSERT INTO live_doc_ops (path, rev, entry) VALUES (?, ?, ?)`, path, op.Rev, string(op.Entry)); err != nil {
			return err
		}
		_, err := tx.Exec(`UPDATE live_docs SET reconcile = ? WHERE path = ?`, string(reconcile), path)
		return err
	})
}

// WriteLiveDoc stores the document as written at rev and drops the journal up to it, creating the
// row when there is none.
func (s *Store) WriteLiveDoc(path string, rev int, written, reconcile json.RawMessage) error {
	return s.liveDocTx(func(tx *sql.Tx) error {
		if _, err := tx.Exec(`INSERT INTO live_docs (path, written_rev, written, reconcile) VALUES (?, ?, ?, ?)
			ON CONFLICT(path) DO UPDATE SET written_rev = excluded.written_rev, written = excluded.written, reconcile = excluded.reconcile`,
			path, rev, string(written), string(reconcile)); err != nil {
			return err
		}
		_, err := tx.Exec(`DELETE FROM live_doc_ops WHERE path = ? AND rev <= ?`, path, rev)
		return err
	})
}

func (s *Store) SetLiveDocReconcile(path string, reconcile json.RawMessage) error {
	return s.liveDocTx(func(tx *sql.Tx) error {
		_, err := tx.Exec(`UPDATE live_docs SET reconcile = ? WHERE path = ?`, string(reconcile), path)
		return err
	})
}

func (s *Store) DeleteLiveDoc(path string) error {
	return s.liveDocTx(func(tx *sql.Tx) error {
		if _, err := tx.Exec(`DELETE FROM live_doc_ops WHERE path = ?`, path); err != nil {
			return err
		}
		_, err := tx.Exec(`DELETE FROM live_docs WHERE path = ?`, path)
		return err
	})
}

// MoveLiveDoc gives the row at from, with its journal, to the path to, replacing any row there.
func (s *Store) MoveLiveDoc(from, to string) error {
	return s.liveDocTx(func(tx *sql.Tx) error {
		for _, table := range []string{"live_doc_ops", "live_docs"} {
			if _, err := tx.Exec(`DELETE FROM `+table+` WHERE path = ?`, to); err != nil {
				return err
			}
		}
		if _, err := tx.Exec(`UPDATE live_docs SET path = ? WHERE path = ?`, to, from); err != nil {
			return err
		}
		_, err := tx.Exec(`UPDATE live_doc_ops SET path = ? WHERE path = ?`, to, from)
		return err
	})
}

// LiveDocPathsAt answers the rows at each of paths or inside a folder among them.
func (s *Store) LiveDocPathsAt(paths []string) ([]string, error) {
	if len(paths) == 0 {
		return nil, nil
	}
	encoded, err := json.Marshal(paths)
	if err != nil {
		return nil, err
	}
	s.mu.RLock()
	defer s.mu.RUnlock()
	rows, err := s.db.Query(`SELECT DISTINCT live_docs.path FROM live_docs, json_each(?) AS changed
		WHERE live_docs.path = changed.value OR substr(live_docs.path, 1, length(changed.value) + 1) = changed.value || '/'
		ORDER BY live_docs.path`, string(encoded))
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []string
	for rows.Next() {
		var path string
		if err := rows.Scan(&path); err != nil {
			return nil, err
		}
		out = append(out, path)
	}
	return out, rows.Err()
}

func (s *Store) liveDocTx(write func(*sql.Tx) error) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.db.Begin()
	if err != nil {
		return err
	}
	if err := write(tx); err != nil {
		_ = tx.Rollback()
		return err
	}
	return tx.Commit()
}
