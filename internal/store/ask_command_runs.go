package store

import (
	"database/sql"
	"errors"
	"time"

	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/protocol"
)

// AskCommandRun is one run of an ask's command block in a shell attn opened for it. Host is the machine id of the
// block's machine, empty for the home's own.
type AskCommandRun struct {
	AskID      string
	Command    int
	Run        int
	SessionID  protocol.SessionID
	Host       string
	State      protocol.AskCommandRunState
	ExitCode   *int
	DurationMs *int
	Why        string
	StartedAt  time.Time
}

const askCommandRunColumns = "ask_id, command, run, session_id, host, state, exit_code, duration_ms, why, started_at"

// StartAskCommandRun keeps a running run of an open ask, numbered after the block's earlier runs.
func (s *Store) StartAskCommandRun(r AskCommandRun) (AskCommandRun, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return AskCommandRun{}, ErrAskNotOpen
	}
	r.State = protocol.AskCommandRunStateRunning
	err := s.db.QueryRow(`INSERT INTO ask_command_runs (ask_id, command, run, session_id, host, state, started_at)
		SELECT ?, ?, COALESCE((SELECT MAX(run) FROM ask_command_runs WHERE ask_id = ? AND command = ?), 0) + 1, ?, ?, ?, ?
		WHERE EXISTS (SELECT 1 FROM asks WHERE id = ? AND `+openAsk+`)
		RETURNING run`,
		r.AskID, r.Command, r.AskID, r.Command, string(r.SessionID), r.Host, string(r.State), r.StartedAt.UTC().Format(sortableTimeFormat), r.AskID).Scan(&r.Run)
	if errors.Is(err, sql.ErrNoRows) {
		return AskCommandRun{}, ErrAskNotOpen
	}
	return r, err
}

// EndAskCommandRun records how a running run ended, with the notice that tells the asking agent, when there is one,
// and facts, in one transaction. A run already ended stays as it was, and reports false.
func (s *Store) EndAskCommandRun(r AskCommandRun, notice *inbox.Item, at time.Time, facts ...BusEvent) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return false, nil
	}
	tx, err := s.db.Begin()
	if err != nil {
		return false, err
	}
	defer func() { _ = tx.Rollback() }()
	result, err := tx.Exec("UPDATE ask_command_runs SET state = ?, exit_code = ?, duration_ms = ?, why = ? WHERE ask_id = ? AND command = ? AND run = ? AND state = ?",
		string(r.State), r.ExitCode, r.DurationMs, r.Why, r.AskID, r.Command, r.Run, string(protocol.AskCommandRunStateRunning))
	if err != nil {
		return false, err
	}
	if changed, err := result.RowsAffected(); err != nil || changed == 0 {
		return false, err
	}
	if notice != nil {
		if err := putNewInbox(tx, *notice, at); err != nil {
			return false, err
		}
	}
	if _, err := appendBusEventsWith(tx, facts, at); err != nil {
		return false, err
	}
	return true, tx.Commit()
}

// EndRunningAskCommandRuns marks each run still running that started before a daemon started not ended: no
// daemon watches it.
func (s *Store) EndRunningAskCommandRuns(startedBefore time.Time, why string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return nil
	}
	_, err := s.db.Exec("UPDATE ask_command_runs SET state = ?, why = ? WHERE state = ? AND started_at < ?",
		string(protocol.AskCommandRunStateNotEnded), why, string(protocol.AskCommandRunStateRunning), startedBefore.UTC().Format(sortableTimeFormat))
	return err
}

// AskCommandRuns lists an ask's runs by block, then run.
func (s *Store) AskCommandRuns(askID string) ([]AskCommandRun, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		return nil, nil
	}
	rows, err := s.db.Query("SELECT "+askCommandRunColumns+" FROM ask_command_runs WHERE ask_id = ? ORDER BY command, run", askID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var runs []AskCommandRun
	for rows.Next() {
		var r AskCommandRun
		var session, state, startedAt string
		var exitCode, duration sql.NullInt64
		if err := rows.Scan(&r.AskID, &r.Command, &r.Run, &session, &r.Host, &state, &exitCode, &duration, &r.Why, &startedAt); err != nil {
			return nil, err
		}
		r.SessionID, r.State = protocol.SessionID(session), protocol.AskCommandRunState(state)
		if exitCode.Valid {
			r.ExitCode = protocol.Ptr(int(exitCode.Int64))
		}
		if duration.Valid {
			r.DurationMs = protocol.Ptr(int(duration.Int64))
		}
		r.StartedAt, _ = time.Parse(sortableTimeFormat, startedAt)
		runs = append(runs, r)
	}
	return runs, rows.Err()
}
