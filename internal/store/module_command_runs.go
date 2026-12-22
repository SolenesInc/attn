package store

import (
	"database/sql"
	"encoding/json"
	"errors"
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

// ModuleCommandRun is one run of a module's command, recorded before the call reaches its program
// and ended once the program answers or can no longer answer. An empty Outcome means it still runs.
type ModuleCommandRun struct {
	ProfileID string
	RunID     string
	Module    string
	Command   string
	Program   string
	Caller    string
	Outcome   protocol.ModuleCommandOutcome
	Reason    string
	Result    json.RawMessage
	StartedAt time.Time
}

// StartModuleCommandRun records the start of a run. A run id already recorded is refused, so a run
// id never runs twice.
func (s *Store) StartModuleCommandRun(r ModuleCommandRun) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return errors.New("the store is closed")
	}
	_, err := s.home.db.Exec(`INSERT INTO module_command_runs (profile_id, run_id, module, command, program, caller, started_at)
		VALUES (?, ?, ?, ?, ?, ?, ?)`,
		r.ProfileID, r.RunID, r.Module, r.Command, r.Program, r.Caller, r.StartedAt.UTC().Format(sortableTimeFormat))
	return err
}

func (s *Store) ModuleCommandRun(profileID, runID string) (ModuleCommandRun, bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return ModuleCommandRun{}, false, nil
	}
	var r ModuleCommandRun
	var outcome, result, startedAt string
	err := s.home.db.QueryRow(`SELECT profile_id, run_id, module, command, program, caller, outcome, reason, result, started_at
		FROM module_command_runs WHERE profile_id = ? AND run_id = ?`, profileID, runID).
		Scan(&r.ProfileID, &r.RunID, &r.Module, &r.Command, &r.Program, &r.Caller, &outcome, &r.Reason, &result, &startedAt)
	if errors.Is(err, sql.ErrNoRows) {
		return ModuleCommandRun{}, false, nil
	}
	if err != nil {
		return ModuleCommandRun{}, false, err
	}
	r.Outcome = protocol.ModuleCommandOutcome(outcome)
	if result != "" {
		r.Result = json.RawMessage(result)
	}
	r.StartedAt, _ = time.Parse(sortableTimeFormat, startedAt)
	return r, true, nil
}

// EndModuleCommandRun records how a run ended. It ends a run once: a later end changes nothing.
func (s *Store) EndModuleCommandRun(profileID, runID string, outcome protocol.ModuleCommandOutcome, reason string, result json.RawMessage, at time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return nil
	}
	_, err := s.home.db.Exec("UPDATE module_command_runs SET outcome = ?, reason = ?, result = ?, ended_at = ? WHERE profile_id = ? AND run_id = ? AND outcome = ''",
		string(outcome), reason, string(result), at.UTC().Format(sortableTimeFormat), profileID, runID)
	return err
}

// EndRunningModuleCommandRuns makes every run that started before this home and never ended
// unknown: its program may or may not have acted on it.
func (s *Store) EndRunningModuleCommandRuns(startedBefore time.Time, reason string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return nil
	}
	at := startedBefore.UTC().Format(sortableTimeFormat)
	_, err := s.home.db.Exec("UPDATE module_command_runs SET outcome = ?, reason = ?, ended_at = ? WHERE outcome = '' AND started_at < ?",
		string(protocol.ModuleCommandOutcomeUnknown), reason, at, at)
	return err
}
