package store

import (
	"database/sql"
	"fmt"
	"time"

	"github.com/victorarias/attn/internal/docstore"
)

const sortableTimeFormat = docstore.TimeFormat

type rowScanner interface {
	Scan(dest ...any) error
}

type JobRecord struct {
	ID             string
	Kind           string
	UniqueKey      string
	Priority       int
	Payload        string
	Result         string
	State          string
	Attempts       int
	MaxAttempts    int
	ScheduledAt    time.Time
	LastError      string
	LastDiagnostic string
	Requeued       bool
	CreatedAt      time.Time
	UpdatedAt      time.Time
}

const jobColumns = `id, kind, unique_key, priority, payload, result, state, attempts,
	max_attempts, scheduled_at, last_error, last_diagnostic, requeued, created_at, updated_at`

type execer interface {
	Exec(query string, args ...any) (sql.Result, error)
}

func (s *Store) UpsertJob(rec JobRecord) error {
	if s.home.db == nil {
		return fmt.Errorf("store: no database")
	}
	return upsertJob(s.home.db, rec)
}

func upsertJob(ex execer, rec JobRecord) error {
	_, err := ex.Exec(
		`INSERT INTO jobs (`+jobColumns+`)
		 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
		 ON CONFLICT(id) DO UPDATE SET
		   kind=excluded.kind,
		   unique_key=excluded.unique_key,
		   priority=excluded.priority,
		   payload=excluded.payload,
		   result=excluded.result,
		   state=excluded.state,
		   attempts=excluded.attempts,
		   max_attempts=excluded.max_attempts,
		   scheduled_at=excluded.scheduled_at,
		   last_error=excluded.last_error,
		   last_diagnostic=excluded.last_diagnostic,
		   requeued=excluded.requeued,
		   created_at=excluded.created_at,
		   updated_at=excluded.updated_at`,
		rec.ID, rec.Kind, rec.UniqueKey, rec.Priority, rec.Payload, rec.Result, rec.State,
		rec.Attempts, rec.MaxAttempts, rec.ScheduledAt.UTC().Format(sortableTimeFormat),
		rec.LastError, rec.LastDiagnostic, boolToInt(rec.Requeued),
		rec.CreatedAt.UTC().Format(sortableTimeFormat), rec.UpdatedAt.UTC().Format(sortableTimeFormat),
	)
	if err != nil {
		return fmt.Errorf("store: upsert job %s: %w", rec.ID, err)
	}
	return nil
}

func (s *Store) GetJob(id string) (*JobRecord, bool, error) {
	if s.home.db == nil {
		return nil, false, fmt.Errorf("store: no database")
	}
	row := s.home.db.QueryRow(`SELECT `+jobColumns+` FROM jobs WHERE id = ?`, id)
	rec, err := scanJobRow(row)
	if err == sql.ErrNoRows {
		return nil, false, nil
	}
	if err != nil {
		return nil, false, fmt.Errorf("store: get job %s: %w", id, err)
	}
	return rec, true, nil
}

func (s *Store) GetJobByUniqueKey(kind, uniqueKey string) (*JobRecord, bool, error) {
	if s.home.db == nil {
		return nil, false, fmt.Errorf("store: no database")
	}
	if uniqueKey == "" {
		return nil, false, nil
	}
	row := s.home.db.QueryRow(`SELECT `+jobColumns+` FROM jobs WHERE kind = ? AND unique_key = ?`, kind, uniqueKey)
	rec, err := scanJobRow(row)
	if err == sql.ErrNoRows {
		return nil, false, nil
	}
	if err != nil {
		return nil, false, fmt.Errorf("store: get job %s/%s: %w", kind, uniqueKey, err)
	}
	return rec, true, nil
}

func (s *Store) DeleteJob(id string) error {
	if s.home.db == nil {
		return fmt.Errorf("store: no database")
	}
	if _, err := s.home.db.Exec(`DELETE FROM jobs WHERE id = ?`, id); err != nil {
		return fmt.Errorf("store: delete job %s: %w", id, err)
	}
	return nil
}

func (s *Store) ListJobs() ([]JobRecord, error) {
	if s.home.db == nil {
		return nil, fmt.Errorf("store: no database")
	}
	rows, err := s.home.db.Query(`SELECT ` + jobColumns + ` FROM jobs ORDER BY updated_at DESC`)
	if err != nil {
		return nil, fmt.Errorf("store: list jobs: %w", err)
	}
	return collectJobRows(rows, "list jobs")
}

func (s *Store) EligibleJobs(now time.Time, limit int, kinds ...string) ([]JobRecord, error) {
	if s.home.db == nil {
		return nil, fmt.Errorf("store: no database")
	}
	where := ""
	args := []any{now.UTC().Format(sortableTimeFormat)}
	if len(kinds) > 0 {
		where = " AND kind IN (SELECT value FROM json_each(?))"
		args = append(args, jsonList(kinds))
	}
	args = append(args, limit)
	rows, err := s.home.db.Query(
		`SELECT `+jobColumns+` FROM jobs
		 WHERE state IN ('queued', 'failed') AND scheduled_at <= ?`+where+`
		 ORDER BY priority DESC, scheduled_at ASC, created_at ASC LIMIT ?`, args...)
	if err != nil {
		return nil, fmt.Errorf("store: eligible jobs: %w", err)
	}
	return collectJobRows(rows, "eligible jobs")
}

func (s *Store) NextScheduledJob(kinds ...string) (time.Time, bool, error) {
	if s.home.db == nil {
		return time.Time{}, false, fmt.Errorf("store: no database")
	}
	where := ""
	var args []any
	if len(kinds) > 0 {
		where = " AND kind IN (SELECT value FROM json_each(?))"
		args = append(args, jsonList(kinds))
	}
	var next sql.NullString
	if err := s.home.db.QueryRow(`SELECT MIN(scheduled_at) FROM jobs WHERE state IN ('queued', 'failed')`+where, args...).Scan(&next); err != nil {
		return time.Time{}, false, fmt.Errorf("store: next scheduled job: %w", err)
	}
	if !next.Valid {
		return time.Time{}, false, nil
	}
	return parseStoreTime(next.String), true, nil
}

func (s *Store) RecoverRunningJobs(now time.Time) (int, error) {
	if s.home.db == nil {
		return 0, fmt.Errorf("store: no database")
	}
	ts := now.UTC().Format(sortableTimeFormat)
	res, err := s.home.db.Exec(
		`UPDATE jobs SET state='queued', scheduled_at=?, updated_at=? WHERE state='running'`, ts, ts)
	if err != nil {
		return 0, fmt.Errorf("store: recover running jobs: %w", err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return 0, err
	}
	return int(n), nil
}

func (s *Store) TrimDoneJobs(cutoff time.Time) (int, error) {
	if s.home.db == nil {
		return 0, fmt.Errorf("store: no database")
	}
	res, err := s.home.db.Exec(
		`DELETE FROM jobs WHERE state='done' AND updated_at < ?`, cutoff.UTC().Format(sortableTimeFormat))
	if err != nil {
		return 0, fmt.Errorf("store: trim done jobs: %w", err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return 0, err
	}
	return int(n), nil
}

func collectJobRows(rows *sql.Rows, what string) ([]JobRecord, error) {
	defer rows.Close()
	var out []JobRecord
	for rows.Next() {
		rec, err := scanJobRow(rows)
		if err != nil {
			return nil, fmt.Errorf("store: scan job (%s): %w", what, err)
		}
		out = append(out, *rec)
	}
	return out, rows.Err()
}

func scanJobRow(sc rowScanner) (*JobRecord, error) {
	var (
		rec                                 JobRecord
		scheduledStr, createdStr, updateStr string
		requeued                            int
	)
	if err := sc.Scan(&rec.ID, &rec.Kind, &rec.UniqueKey, &rec.Priority, &rec.Payload,
		&rec.Result, &rec.State, &rec.Attempts, &rec.MaxAttempts, &scheduledStr,
		&rec.LastError, &rec.LastDiagnostic, &requeued, &createdStr, &updateStr); err != nil {
		return nil, err
	}
	rec.Requeued = requeued != 0
	rec.ScheduledAt = parseStoreTime(scheduledStr)
	rec.CreatedAt = parseStoreTime(createdStr)
	rec.UpdatedAt = parseStoreTime(updateStr)
	return &rec, nil
}

func parseStoreTime(s string) time.Time {
	t, err := docstore.ParseTime(s)
	if err != nil {
		return time.Time{}
	}
	return t
}

func parseStoredTime(value string) time.Time {
	if value == "" {
		return time.Time{}
	}
	for _, layout := range []string{sortableTimeFormat, time.RFC3339Nano, time.RFC3339} {
		if t, err := time.Parse(layout, value); err == nil {
			return t.UTC()
		}
	}
	return time.Time{}
}
