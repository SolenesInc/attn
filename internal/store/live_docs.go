package store

import (
	"database/sql"
	"encoding/json"
	"errors"
)

// Tripwire matching maxAttnDocSidecarOps (measured max single-session ops < 50);
// keeps recent committed op IDs for exact-once reconnect replay and catch-up.
const maxLiveDocOps = 500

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

type LiveDocCollabRow struct {
	Path          string
	WrittenCollab json.RawMessage
	CollabOps     []json.RawMessage
}

func (s *Store) HasLiveDoc(path string) (bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	var exists int
	err := s.home.db.QueryRow(`SELECT 1 FROM live_docs WHERE path = ?`, path).Scan(&exists)
	if errors.Is(err, sql.ErrNoRows) {
		return false, nil
	}
	return err == nil, err
}

func (s *Store) LiveDocCollab(path string) (LiveDocCollabRow, bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	var writtenRev int
	var writtenCollab sql.NullString
	err := s.home.db.QueryRow(`SELECT written_rev, json_extract(written, '$.collab') FROM live_docs WHERE path = ?`, path).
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
	rows, err := s.home.db.Query(`SELECT json_extract(entry, '$.collab') FROM live_doc_ops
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

func (s *Store) ListCollabLiveDocs() ([]LiveDocCollabRow, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	rows, err := s.home.db.Query(`SELECT path, written_rev, json_extract(written, '$.collab') FROM live_docs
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
		opRows, err := s.home.db.Query(`SELECT json_extract(entry, '$.collab') FROM live_doc_ops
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

func (s *Store) LiveDoc(path string) (LiveDoc, bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	doc := LiveDoc{Path: path}
	var written, reconcile string
	err := s.home.db.QueryRow(`SELECT written_rev, written, reconcile FROM live_docs WHERE path = ?`, path).
		Scan(&doc.WrittenRev, &written, &reconcile)
	if errors.Is(err, sql.ErrNoRows) {
		return LiveDoc{}, false, nil
	}
	if err != nil {
		return LiveDoc{}, false, err
	}
	doc.Written, doc.Reconcile = json.RawMessage(written), json.RawMessage(reconcile)
	rows, err := s.home.db.Query(`SELECT rev, entry FROM live_doc_ops WHERE path = ? AND rev > ? ORDER BY rev`, path, doc.WrittenRev)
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

func (s *Store) AppendLiveDocOp(path string, op LiveDocOp, reconcile json.RawMessage) error {
	return s.liveDocTx(func(tx *sql.Tx) error {
		if _, err := tx.Exec(`INSERT INTO live_doc_ops (path, rev, entry) VALUES (?, ?, ?)`, path, op.Rev, string(op.Entry)); err != nil {
			return err
		}
		if _, err := tx.Exec(`UPDATE live_docs SET reconcile = ? WHERE path = ?`, string(reconcile), path); err != nil {
			return err
		}
		if op.Rev > maxLiveDocOps {
			_, err := tx.Exec(
				`DELETE FROM live_doc_ops WHERE path = ? AND rev <= ? AND rev <= (SELECT written_rev FROM live_docs WHERE path = ?)`,
				path, op.Rev-maxLiveDocOps, path,
			)
			return err
		}
		return nil
	})
}

func (s *Store) WriteLiveDoc(path string, rev int, written, reconcile json.RawMessage) error {
	return s.liveDocTx(func(tx *sql.Tx) error {
		if _, err := tx.Exec(`INSERT INTO live_docs (path, written_rev, written, reconcile) VALUES (?, ?, ?, ?)
			ON CONFLICT(path) DO UPDATE SET written_rev = excluded.written_rev, written = excluded.written, reconcile = excluded.reconcile`,
			path, rev, string(written), string(reconcile)); err != nil {
			return err
		}
		if rev > maxLiveDocOps {
			_, err := tx.Exec(`DELETE FROM live_doc_ops WHERE path = ? AND rev <= ?`, path, rev-maxLiveDocOps)
			return err
		}
		return nil
	})
}

func (s *Store) FindLiveDocOpByID(path, opID string) (LiveDocOp, bool, error) {
	if opID == "" {
		return LiveDocOp{}, false, nil
	}
	s.mu.RLock()
	defer s.mu.RUnlock()
	var op LiveDocOp
	var entry string
	err := s.home.db.QueryRow(
		`SELECT rev, entry FROM live_doc_ops WHERE path = ? AND json_extract(entry, '$.op.id') = ? ORDER BY rev DESC LIMIT 1`,
		path, opID,
	).Scan(&op.Rev, &entry)
	if errors.Is(err, sql.ErrNoRows) {
		return LiveDocOp{}, false, nil
	}
	if err != nil {
		return LiveDocOp{}, false, err
	}
	op.Entry = json.RawMessage(entry)
	return op, true, nil
}

func (s *Store) LiveDocOpsSince(path string, sinceRev int) ([]LiveDocOp, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	rows, err := s.home.db.Query(
		`SELECT rev, entry FROM live_doc_ops WHERE path = ? AND rev > ? ORDER BY rev`,
		path, sinceRev,
	)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []LiveDocOp
	for rows.Next() {
		var op LiveDocOp
		var entry string
		if err := rows.Scan(&op.Rev, &entry); err != nil {
			return nil, err
		}
		op.Entry = json.RawMessage(entry)
		out = append(out, op)
	}
	return out, rows.Err()
}

func (s *Store) SetLiveDocReconcile(path string, reconcile json.RawMessage) error {
	return s.liveDocTx(func(tx *sql.Tx) error {
		_, err := tx.Exec(`UPDATE live_docs SET reconcile = ? WHERE path = ?`, string(reconcile), path)
		return err
	})
}

func (s *Store) MaxLiveDocOpRev(path string) (int, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	var maxRev sql.NullInt64
	if err := s.home.db.QueryRow(`SELECT MAX(rev) FROM live_doc_ops WHERE path = ?`, path).Scan(&maxRev); err != nil {
		return 0, err
	}
	if !maxRev.Valid {
		return 0, nil
	}
	return int(maxRev.Int64), nil
}

func (s *Store) CloseLiveDocKeepOps(path string) error {
	return s.liveDocTx(func(tx *sql.Tx) error {
		if _, err := tx.Exec(`DELETE FROM live_docs WHERE path = ?`, path); err != nil {
			return err
		}
		_, err := tx.Exec(`DELETE FROM live_doc_ops
			WHERE path = ?
			  AND (
				json_extract(entry, '$.op.id') IS NULL
				OR json_extract(entry, '$.op.id') = ''
				OR rev NOT IN (
					SELECT rev FROM live_doc_ops
					WHERE path = ?
					  AND json_extract(entry, '$.op.id') IS NOT NULL
					  AND json_extract(entry, '$.op.id') != ''
					ORDER BY rev DESC
					LIMIT ?
				)
			  )`, path, path, maxLiveDocOps)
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
	rows, err := s.home.db.Query(`SELECT DISTINCT live_docs.path FROM live_docs, json_each(?) AS changed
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
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	if err := write(tx); err != nil {
		_ = tx.Rollback()
		return err
	}
	return tx.Commit()
}
