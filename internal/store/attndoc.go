package store

import (
	"database/sql"
	"encoding/json"
	"errors"
	"time"
)

// Tripwire above normal concurrent editing burst (measured max single-session ops < 50);
// clients older than this catch up via a fresh doc_block_snapshot.
const maxAttnDocSidecarOps = 500

// Per-profile conversion LRU bounds (D6: ~1,300 docs at real p99 25 KB; max entry matches notebook.MaxFileSize).
const (
	AttnDocConversionLRUMaxBytes      = 32 << 20
	AttnDocConversionLRUMaxEntryBytes = 2 << 20
	AttnDocConversionLRUTTL           = 30 * 24 * time.Hour
	attnDocLRUTimeFormat              = "2006-01-02T15:04:05.000000000Z"
)

var ErrAttnDocConversionLRUTooLarge = errors.New("document exceeds 2 MiB conversion snapshot cap")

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
	err := s.db.QueryRow(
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
	now := time.Now().UTC().Format(time.RFC3339Nano)
	_, err := s.db.Exec(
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
	now := time.Now().UTC().Format(time.RFC3339Nano)
	if op.CreatedAt == "" {
		op.CreatedAt = now
	}
	tx, err := s.db.Begin()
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
	rows, err := s.db.Query(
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
	err := s.db.QueryRow(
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
	tx, err := s.db.Begin()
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

type AttnDocConversionLRUEntry struct {
	ProfileID        string
	CanonicalPath    string
	ExportedMDSHA256 string
	DocJSON          json.RawMessage
	ExportedMD       string
	SizeBytes        int
	UpdatedAt        time.Time
}

func (s *Store) SaveAttnDocConversionLRU(entry AttnDocConversionLRUEntry) error {
	if entry.ProfileID == "" || entry.CanonicalPath == "" {
		return errors.New("profile_id and canonical_path are required")
	}
	if len(entry.DocJSON) > AttnDocConversionLRUMaxEntryBytes {
		return ErrAttnDocConversionLRUTooLarge
	}
	now := entry.UpdatedAt
	if now.IsZero() {
		now = time.Now().UTC()
	} else {
		now = now.UTC()
	}
	nowStr := now.Format(attnDocLRUTimeFormat)
	cutoffStr := now.Add(-AttnDocConversionLRUTTL).Format(attnDocLRUTimeFormat)
	sizeBytes := len(entry.DocJSON) + len(entry.ExportedMD)

	s.mu.Lock()
	defer s.mu.Unlock()

	tx, err := s.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()

	if _, err := tx.Exec(
		`DELETE FROM attndoc_conversion_lru WHERE profile_id = ? AND updated_at < ?`,
		entry.ProfileID, cutoffStr,
	); err != nil {
		return err
	}

	if _, err := tx.Exec(
		`INSERT INTO attndoc_conversion_lru
		 (profile_id, canonical_path, exported_md_sha256, doc_json, exported_md, size_bytes, updated_at)
		 VALUES (?, ?, ?, ?, ?, ?, ?)
		 ON CONFLICT(profile_id, canonical_path) DO UPDATE SET
		   exported_md_sha256 = excluded.exported_md_sha256,
		   doc_json = excluded.doc_json,
		   exported_md = excluded.exported_md,
		   size_bytes = excluded.size_bytes,
		   updated_at = excluded.updated_at`,
		entry.ProfileID, entry.CanonicalPath, entry.ExportedMDSHA256,
		string(entry.DocJSON), entry.ExportedMD, sizeBytes, nowStr,
	); err != nil {
		return err
	}

	var totalBytes int
	if err := tx.QueryRow(
		`SELECT COALESCE(SUM(size_bytes), 0) FROM attndoc_conversion_lru WHERE profile_id = ?`,
		entry.ProfileID,
	).Scan(&totalBytes); err != nil {
		return err
	}

	if totalBytes > AttnDocConversionLRUMaxBytes {
		rows, err := tx.Query(
			`SELECT canonical_path, size_bytes FROM attndoc_conversion_lru
			 WHERE profile_id = ? AND canonical_path != ?
			 ORDER BY updated_at ASC, canonical_path ASC`,
			entry.ProfileID, entry.CanonicalPath,
		)
		if err != nil {
			return err
		}
		var evictPaths []string
		for rows.Next() && totalBytes > AttnDocConversionLRUMaxBytes {
			var (
				p  string
				sz int
			)
			if err := rows.Scan(&p, &sz); err != nil {
				rows.Close()
				return err
			}
			evictPaths = append(evictPaths, p)
			totalBytes -= sz
		}
		if err := rows.Err(); err != nil {
			rows.Close()
			return err
		}
		rows.Close()

		for _, p := range evictPaths {
			if _, err := tx.Exec(
				`DELETE FROM attndoc_conversion_lru WHERE profile_id = ? AND canonical_path = ?`,
				entry.ProfileID, p,
			); err != nil {
				return err
			}
		}
	}

	return tx.Commit()
}

func (s *Store) LookupAttnDocConversionLRU(profileID, canonicalPath, exportedMDSHA256 string, now time.Time) (AttnDocConversionLRUEntry, bool, error) {
	if profileID == "" {
		return AttnDocConversionLRUEntry{}, false, nil
	}
	if now.IsZero() {
		now = time.Now().UTC()
	} else {
		now = now.UTC()
	}
	cutoffStr := now.Add(-AttnDocConversionLRUTTL).Format(attnDocLRUTimeFormat)

	s.mu.RLock()
	defer s.mu.RUnlock()

	scanRow := func(row *sql.Row) (AttnDocConversionLRUEntry, bool, error) {
		var (
			out        AttnDocConversionLRUEntry
			docRaw     string
			updatedRaw string
		)
		err := row.Scan(
			&out.ProfileID, &out.CanonicalPath, &out.ExportedMDSHA256,
			&docRaw, &out.ExportedMD, &out.SizeBytes, &updatedRaw,
		)
		if errors.Is(err, sql.ErrNoRows) {
			return AttnDocConversionLRUEntry{}, false, nil
		}
		if err != nil {
			return AttnDocConversionLRUEntry{}, false, err
		}
		out.DocJSON = json.RawMessage(docRaw)
		if parsed, parseErr := time.Parse(attnDocLRUTimeFormat, updatedRaw); parseErr == nil {
			out.UpdatedAt = parsed
		}
		return out, true, nil
	}

	if canonicalPath != "" {
		row := s.db.QueryRow(
			`SELECT profile_id, canonical_path, exported_md_sha256, doc_json, exported_md, size_bytes, updated_at
			 FROM attndoc_conversion_lru
			 WHERE profile_id = ? AND canonical_path = ? AND updated_at >= ?`,
			profileID, canonicalPath, cutoffStr,
		)
		if entry, found, err := scanRow(row); err != nil || found {
			return entry, found, err
		}
	}

	if exportedMDSHA256 != "" {
		row := s.db.QueryRow(
			`SELECT profile_id, canonical_path, exported_md_sha256, doc_json, exported_md, size_bytes, updated_at
			 FROM attndoc_conversion_lru
			 WHERE profile_id = ? AND exported_md_sha256 = ? AND updated_at >= ?
			 ORDER BY updated_at DESC
			 LIMIT 1`,
			profileID, exportedMDSHA256, cutoffStr,
		)
		return scanRow(row)
	}

	return AttnDocConversionLRUEntry{}, false, nil
}

type AttnDocLinkedCopy struct {
	ProfileID         string
	NotebookPath      string
	SourceMachinePath string
	SourceHost        string
	BaseSHA256        string
	BaseContent       string
	SlicesJSON        json.RawMessage
	UpdatedAt         string
}

func (s *Store) SaveAttnDocLinkedCopy(row AttnDocLinkedCopy) error {
	if row.ProfileID == "" || row.NotebookPath == "" || row.SourceMachinePath == "" {
		return errors.New("profile_id, notebook_path, and source_machine_path are required")
	}
	if len(row.SlicesJSON) == 0 {
		row.SlicesJSON = json.RawMessage(`[]`)
	}
	now := time.Now().UTC().Format(attnDocLRUTimeFormat)
	s.mu.Lock()
	defer s.mu.Unlock()
	_, err := s.db.Exec(
		`INSERT INTO attndoc_linked_copies
		 (profile_id, notebook_path, source_machine_path, source_host, base_sha256, base_content, slices_json, updated_at)
		 VALUES (?, ?, ?, ?, ?, ?, ?, ?)
		 ON CONFLICT(profile_id, notebook_path) DO UPDATE SET
		   source_machine_path = excluded.source_machine_path,
		   source_host = excluded.source_host,
		   base_sha256 = excluded.base_sha256,
		   base_content = excluded.base_content,
		   slices_json = excluded.slices_json,
		   updated_at = excluded.updated_at`,
		row.ProfileID, row.NotebookPath, row.SourceMachinePath, row.SourceHost,
		row.BaseSHA256, row.BaseContent, string(row.SlicesJSON), now,
	)
	return err
}

func (s *Store) AttnDocLinkedCopy(profileID, notebookPath string) (AttnDocLinkedCopy, bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	var (
		row       AttnDocLinkedCopy
		slicesRaw string
	)
	err := s.db.QueryRow(
		`SELECT profile_id, notebook_path, source_machine_path, source_host, base_sha256, base_content, slices_json, updated_at
		 FROM attndoc_linked_copies
		 WHERE profile_id = ? AND notebook_path = ?`,
		profileID, notebookPath,
	).Scan(
		&row.ProfileID, &row.NotebookPath, &row.SourceMachinePath, &row.SourceHost,
		&row.BaseSHA256, &row.BaseContent, &slicesRaw, &row.UpdatedAt,
	)
	if errors.Is(err, sql.ErrNoRows) {
		return AttnDocLinkedCopy{}, false, nil
	}
	if err != nil {
		return AttnDocLinkedCopy{}, false, err
	}
	row.SlicesJSON = json.RawMessage(slicesRaw)
	return row, true, nil
}

func (s *Store) AttnDocLinkedCopySource(profileID, notebookPath string) (sourcePath, sourceHost string, found bool, err error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	err = s.db.QueryRow(
		`SELECT source_machine_path, source_host
		 FROM attndoc_linked_copies
		 WHERE profile_id = ? AND notebook_path = ?`,
		profileID, notebookPath,
	).Scan(&sourcePath, &sourceHost)
	if errors.Is(err, sql.ErrNoRows) {
		return "", "", false, nil
	}
	if err != nil {
		return "", "", false, err
	}
	return sourcePath, sourceHost, true, nil
}

func (s *Store) DeleteAttnDocLinkedCopy(profileID, notebookPath string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	_, err := s.db.Exec(
		`DELETE FROM attndoc_linked_copies WHERE profile_id = ? AND notebook_path = ?`,
		profileID, notebookPath,
	)
	return err
}
