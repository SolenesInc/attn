package store

import (
	"time"
)

type StartedViewCommand struct {
	Line         string
	ScriptSHA256 string
}

func (s *Store) StartViewCommands(profileID, view, machineID string, commands []StartedViewCommand, at time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, err := tx.Exec(`DELETE FROM view_started WHERE profile_id = ? AND view = ? AND machine_id = ?`, profileID, view, machineID); err != nil {
		return err
	}
	for _, command := range commands {
		if _, err := tx.Exec(`INSERT OR REPLACE INTO view_started (profile_id, view, machine_id, line, script_sha256, started_at) VALUES (?, ?, ?, ?, ?, ?)`,
			profileID, view, machineID, command.Line, command.ScriptSHA256, at.UTC().Format(time.RFC3339Nano)); err != nil {
			return err
		}
	}
	return tx.Commit()
}

func (s *Store) StartedViewCommands(profileID, view, machineID string) ([]StartedViewCommand, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	rows, err := s.home.db.Query(`SELECT line, script_sha256 FROM view_started WHERE profile_id = ? AND view = ? AND machine_id = ? ORDER BY line`, profileID, view, machineID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var started []StartedViewCommand
	for rows.Next() {
		var command StartedViewCommand
		if err := rows.Scan(&command.Line, &command.ScriptSHA256); err != nil {
			return nil, err
		}
		started = append(started, command)
	}
	return started, rows.Err()
}
