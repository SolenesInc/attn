package store

import (
	"database/sql"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/who"
)

type SessionPullRequestRecord struct {
	SessionID       protocol.SessionID
	PRID            string
	Repository      string
	Number          int
	URL             string
	CreatedAt       string
	Title           string
	Draft           bool
	State           string
	CIStatus        string
	ReviewStatus    string
	MergeableState  string
	HeadSHA         string
	HeadBranch      string
	StatusFetchedAt string
	LastActivityAt  string
	StatusCheckedAt string
}

type SessionPullRequestStatus struct {
	Title          string
	Draft          bool
	State          string
	CIStatus       string
	ReviewStatus   string
	MergeableState string
	HeadSHA        string
	HeadBranch     string
}

const sessionPullRequestColumns = `session_id, pr_id, repository, number, url, created_at, title, draft,
	state, ci_status, review_status, mergeable_state, head_sha, head_branch, status_fetched_at, last_activity_at,
	status_checked_at`

func (s *Store) RecordSessionPullRequest(rec SessionPullRequestRecord, now time.Time, facts ...BusEvent) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return false, errors.New("store has no database")
	}
	if len(facts) == 0 {
		return recordSessionPullRequest(s.home.db, rec, now)
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return false, err
	}
	defer func() { _ = tx.Rollback() }()
	recorded, err := recordSessionPullRequest(tx, rec, now)
	if err != nil {
		return false, err
	}
	if recorded {
		if _, err := appendBusEventsWith(tx, facts, now); err != nil {
			return false, err
		}
	}
	if err := tx.Commit(); err != nil {
		return false, err
	}
	return recorded, nil
}

func recordSessionPullRequest(ex execer, rec SessionPullRequestRecord, now time.Time) (bool, error) {
	stamp := now.Format(time.RFC3339Nano)
	result, err := ex.Exec(`
		INSERT OR IGNORE INTO session_pull_requests
			(session_id, pr_id, repository, number, url, created_at, state, last_activity_at)
		VALUES (?, ?, ?, ?, ?, ?, 'open', ?)`,
		rec.SessionID, rec.PRID, rec.Repository, rec.Number, rec.URL, stamp, stamp)
	if err != nil {
		return false, err
	}
	affected, err := result.RowsAffected()
	if err != nil {
		return false, err
	}
	return affected > 0, nil
}

func (s *Store) ListSessionPullRequests(sessionID protocol.SessionID) []SessionPullRequestRecord {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil
	}

	rows, err := s.home.db.Query(`
		SELECT `+sessionPullRequestColumns+`
		FROM session_pull_requests WHERE session_id = ?
		ORDER BY created_at DESC, rowid DESC`, sessionID)
	if err != nil {
		return nil
	}
	defer rows.Close()
	records, _ := scanSessionPullRequests(rows)
	return records
}

func (s *Store) SessionPullRequestsOf(ids []protocol.SessionID) map[protocol.SessionID][]SessionPullRequestRecord {
	bySession := make(map[protocol.SessionID][]SessionPullRequestRecord)
	if len(ids) == 0 {
		return bySession
	}
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return bySession
	}

	args := make([]any, len(ids))
	for i, id := range ids {
		args[i] = id
	}
	rows, err := s.home.db.Query(sessionPullRequestsOfQuery(len(ids)), args...)
	if err != nil {
		return bySession
	}
	defer rows.Close()
	records, err := scanSessionPullRequests(rows)
	if err != nil {
		return bySession
	}
	for _, rec := range records {
		bySession[rec.SessionID] = append(bySession[rec.SessionID], rec)
	}
	return bySession
}

func sessionPullRequestsOfQuery(ids int) string {
	return `
		SELECT ` + sessionPullRequestColumns + `
		FROM session_pull_requests
		WHERE session_id IN (` + strings.TrimSuffix(strings.Repeat("?, ", ids), ", ") + `)
		ORDER BY created_at DESC, rowid DESC`
}

func (s *Store) OpenSessionPullRequests() []SessionPullRequestRecord {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil
	}

	rows, err := s.home.db.Query(`
		SELECT ` + sessionPullRequestColumns + `
		FROM session_pull_requests
		WHERE state NOT IN ('merged', 'closed')
		ORDER BY created_at DESC, rowid DESC`)
	if err != nil {
		return nil
	}
	defer rows.Close()
	records, _ := scanSessionPullRequests(rows)
	return records
}

func (s *Store) OpenSessionPullRequestsReferencedBy(
	schema docstore.CollectionSchema, field string,
) ([]SessionPullRequestRecord, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, errors.New("store has no database")
	}
	table, err := s.documentTable(schema)
	if err != nil {
		return nil, err
	}
	found := false
	for _, spec := range schema.Fields {
		if spec.Name != field {
			continue
		}
		if spec.Type != docstore.FieldString {
			return nil, fmt.Errorf("store: %s/%s field %q is %s, want string", schema.Namespace, schema.Collection, field, spec.Type)
		}
		found = true
		break
	}
	if !found {
		return nil, fmt.Errorf("store: %s/%s has no field %q", schema.Namespace, schema.Collection, field)
	}

	rows, err := s.home.db.Query(openSessionPullRequestsReferencedByQuery(table, docstore.FieldColumn(field)),
		protocol.SessionStateRecoverable)
	if err != nil {
		return nil, fmt.Errorf("store: selecting refreshable session pull requests: %w", err)
	}
	defer rows.Close()
	records, err := scanSessionPullRequests(rows)
	if err != nil {
		return nil, fmt.Errorf("store: selecting refreshable session pull requests: %w", err)
	}
	return records, nil
}

func openSessionPullRequestsReferencedByQuery(table, column string) string {
	return `
		SELECT ` + sessionPullRequestColumns + `
		FROM session_pull_requests
		WHERE state NOT IN ('merged', 'closed')
		AND (
			EXISTS (
				SELECT 1 FROM sessions_with_runtime AS sessions
				WHERE sessions.id = session_pull_requests.session_id
				AND sessions.closed_at = ''
				AND sessions.state != ?
			)
			OR EXISTS (
				SELECT 1 FROM ` + table + `
				WHERE ` + quoteIdent(column) + ` = session_pull_requests.pr_id
			)
		)
		ORDER BY created_at DESC, rowid DESC`
}

func (s *Store) SessionPullRequestByID(prID string) (SessionPullRequestRecord, bool) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return SessionPullRequestRecord{}, false
	}

	rows, err := s.home.db.Query(`
		SELECT `+sessionPullRequestColumns+`
		FROM session_pull_requests WHERE pr_id = ?
		ORDER BY status_fetched_at DESC, last_activity_at DESC, rowid DESC
		LIMIT 1`, prID)
	if err != nil {
		return SessionPullRequestRecord{}, false
	}
	defer rows.Close()
	records, err := scanSessionPullRequests(rows)
	if err != nil || len(records) == 0 {
		return SessionPullRequestRecord{}, false
	}
	return records[0], true
}

func (s *Store) UpdateSessionPullRequestStatus(prID string, status SessionPullRequestStatus, at time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return errors.New("store has no database")
	}

	stamp := at.Format(time.RFC3339Nano)
	_, err := s.home.db.Exec(`
		UPDATE session_pull_requests
		SET title = ?, draft = ?, state = ?, ci_status = ?, review_status = ?,
			mergeable_state = ?, head_sha = ?, head_branch = ?,
			status_fetched_at = ?, status_checked_at = ?
		WHERE pr_id = ?`,
		status.Title, status.Draft, status.State, status.CIStatus, status.ReviewStatus,
		status.MergeableState, status.HeadSHA, status.HeadBranch, stamp, stamp, prID)
	return err
}

func (s *Store) UpdateUnwatchedSessionPullRequestStatus(prID string, status SessionPullRequestStatus, at time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return errors.New("store has no database")
	}

	stamp := at.Format(time.RFC3339Nano)
	_, err := s.home.db.Exec(`
		UPDATE session_pull_requests AS pr
		SET title = ?, draft = ?, state = ?, ci_status = ?, review_status = ?,
			mergeable_state = ?, head_sha = ?, head_branch = ?,
			status_fetched_at = ?, status_checked_at = ?
		WHERE pr_id = ? AND NOT EXISTS (
			SELECT 1 FROM pull_request_watches AS watch
			WHERE watch.session_id = pr.session_id AND watch.pr_id = pr.pr_id
		)`,
		status.Title, status.Draft, status.State, status.CIStatus, status.ReviewStatus,
		status.MergeableState, status.HeadSHA, status.HeadBranch, stamp, stamp, prID)
	return err
}

func (s *Store) MarkSessionPullRequestChecked(prID string, at time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return errors.New("store has no database")
	}

	_, err := s.home.db.Exec(
		`UPDATE session_pull_requests SET status_checked_at = ? WHERE pr_id = ?`,
		at.Format(time.RFC3339Nano), prID)
	return err
}

func (s *Store) TouchSessionPullRequestActivity(prID string, at time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return errors.New("store has no database")
	}

	_, err := s.home.db.Exec(
		`UPDATE session_pull_requests SET last_activity_at = ? WHERE pr_id = ?`,
		at.Format(time.RFC3339Nano), prID)
	return err
}

func (s *Store) ForgetSessionPullRequest(sessionID protocol.SessionID, to who.Address, prID string) (bool, []protocol.SessionID, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return false, nil, errors.New("store has no database")
	}

	tx, err := s.home.db.Begin()
	if err != nil {
		return false, nil, err
	}
	defer tx.Rollback()
	if err := clearUnreadPullRequestItems(tx, to, prID); err != nil {
		return false, nil, err
	}
	owner := sessionID
	if err := tx.QueryRow(`SELECT session_id FROM pull_request_watches WHERE address=? AND pr_id=?`, to.String(), prID).Scan(&owner); err != nil && err != sql.ErrNoRows {
		return false, nil, err
	}
	watchResult, err := tx.Exec(`DELETE FROM pull_request_watches WHERE address=? AND pr_id=?`, to.String(), prID)
	if err != nil {
		return false, nil, err
	}
	watchCount, err := watchResult.RowsAffected()
	if err != nil {
		return false, nil, err
	}
	rows, err := tx.Query(`DELETE FROM session_pull_requests WHERE session_id IN (?,?) AND pr_id=? AND NOT EXISTS(SELECT 1 FROM pull_request_watches WHERE session_id=session_pull_requests.session_id AND pr_id=session_pull_requests.pr_id) RETURNING session_id`, owner, sessionID, prID)
	if err != nil {
		return false, nil, err
	}
	var forgotten []protocol.SessionID
	for rows.Next() {
		var id protocol.SessionID
		if err := rows.Scan(&id); err != nil {
			rows.Close()
			return false, nil, err
		}
		forgotten = append(forgotten, id)
	}
	if err := rows.Close(); err != nil {
		return false, nil, err
	}
	if len(forgotten) == 0 && watchCount == 0 {
		return false, nil, nil
	}
	return true, forgotten, tx.Commit()
}

func scanSessionPullRequests(rows *sql.Rows) ([]SessionPullRequestRecord, error) {
	var records []SessionPullRequestRecord
	for rows.Next() {
		var rec SessionPullRequestRecord
		if err := rows.Scan(rec.scanTargets()...); err != nil {
			return nil, err
		}
		records = append(records, rec)
	}
	return records, rows.Err()
}

func (rec *SessionPullRequestRecord) scanTargets() []any {
	return []any{
		&rec.SessionID, &rec.PRID, &rec.Repository, &rec.Number, &rec.URL, &rec.CreatedAt,
		&rec.Title, &rec.Draft, &rec.State, &rec.CIStatus, &rec.ReviewStatus,
		&rec.MergeableState, &rec.HeadSHA, &rec.HeadBranch, &rec.StatusFetchedAt, &rec.LastActivityAt,
		&rec.StatusCheckedAt,
	}
}
