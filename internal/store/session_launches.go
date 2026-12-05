package store

import (
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

// SessionLaunch is a session's start from placement until its terminal starts: the
// request that resume and retry run again, and the steps in run order.
type SessionLaunch struct {
	Request json.RawMessage
	Steps   []protocol.LaunchStep
}

func (s *Store) PutSessionLaunch(id protocol.SessionID, launch SessionLaunch, facts ...BusEvent) error {
	steps, err := json.Marshal(launch.Steps)
	if err != nil {
		return err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return errors.New("store has no database")
	}
	now := time.Now()
	stamp := now.UTC().Format(time.RFC3339Nano)
	if len(facts) == 0 {
		_, err = s.db.Exec(`
			INSERT INTO session_launches (session_id, request, steps, created_at, updated_at)
			VALUES (?, ?, ?, ?, ?)
			ON CONFLICT(session_id) DO UPDATE SET request = excluded.request, steps = excluded.steps, updated_at = excluded.updated_at`,
			id, string(launch.Request), string(steps), stamp, stamp)
		return err
	}
	tx, err := s.db.Begin()
	if err != nil {
		return err
	}
	defer func() { _ = tx.Rollback() }()
	if _, err := tx.Exec(`
		INSERT INTO session_launches (session_id, request, steps, created_at, updated_at)
		VALUES (?, ?, ?, ?, ?)
		ON CONFLICT(session_id) DO UPDATE SET request = excluded.request, steps = excluded.steps, updated_at = excluded.updated_at`,
		id, string(launch.Request), string(steps), stamp, stamp); err != nil {
		return err
	}
	if _, err := appendBusEventsWith(tx, facts, now); err != nil {
		return err
	}
	return tx.Commit()
}

func (s *Store) SessionLaunch(id protocol.SessionID) (SessionLaunch, bool) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		return SessionLaunch{}, false
	}
	launch, err := readSessionLaunch(s.db.QueryRow(`SELECT request, steps FROM session_launches WHERE session_id = ?`, id))
	if err != nil {
		if !errors.Is(err, sql.ErrNoRows) {
			log.Printf("[store] read the launch of session %s: %v", id, err)
		}
		return SessionLaunch{}, false
	}
	return launch, true
}

// SessionLaunches returns every launch, by session, for a broadcast of many sessions.
func (s *Store) SessionLaunches() map[protocol.SessionID]SessionLaunch {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		return nil
	}
	rows, err := s.db.Query(`SELECT session_id, request, steps FROM session_launches`)
	if err != nil {
		log.Printf("[store] read session launches: %v", err)
		return nil
	}
	defer rows.Close()
	out := map[protocol.SessionID]SessionLaunch{}
	for rows.Next() {
		var id protocol.SessionID
		var request, steps string
		if err := rows.Scan(&id, &request, &steps); err != nil {
			log.Printf("[store] read session launches: %v", err)
			return out
		}
		launch := SessionLaunch{Request: json.RawMessage(request)}
		if err := json.Unmarshal([]byte(steps), &launch.Steps); err != nil {
			log.Printf("[store] decode the launch steps of session %s: %v", id, err)
			continue
		}
		out[id] = launch
	}
	return out
}

func (s *Store) SetLaunchStep(id protocol.SessionID, index int, step protocol.LaunchStep, facts ...BusEvent) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return errors.New("store has no database")
	}
	tx, err := s.db.Begin()
	if err != nil {
		return err
	}
	defer func() { _ = tx.Rollback() }()
	launch, err := readSessionLaunch(tx.QueryRow(`SELECT request, steps FROM session_launches WHERE session_id = ?`, id))
	if err != nil {
		return fmt.Errorf("read the launch of session %s: %w", id, err)
	}
	if index < 0 || index >= len(launch.Steps) {
		return fmt.Errorf("launch of session %s has no step %d", id, index)
	}
	launch.Steps[index] = step
	steps, err := json.Marshal(launch.Steps)
	if err != nil {
		return err
	}
	now := time.Now()
	if _, err := tx.Exec(`UPDATE session_launches SET steps = ?, updated_at = ? WHERE session_id = ?`, string(steps), now.UTC().Format(time.RFC3339Nano), id); err != nil {
		return err
	}
	if _, err := appendBusEventsWith(tx, facts, now); err != nil {
		return err
	}
	return tx.Commit()
}

// SetLaunchRequest replaces what a launch runs again, as its steps record what they found.
func (s *Store) SetLaunchRequest(id protocol.SessionID, request json.RawMessage) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return errors.New("store has no database")
	}
	result, err := s.db.Exec(`UPDATE session_launches SET request = ?, updated_at = ? WHERE session_id = ?`, string(request), time.Now().UTC().Format(time.RFC3339Nano), id)
	if err != nil {
		return err
	}
	if changed, err := result.RowsAffected(); err == nil && changed == 0 {
		return fmt.Errorf("session %s has no launch", id)
	}
	return nil
}

func (s *Store) RemoveSessionLaunch(id protocol.SessionID, facts ...BusEvent) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return false, nil
	}
	if len(facts) == 0 {
		res, err := s.db.Exec(`DELETE FROM session_launches WHERE session_id = ?`, id)
		if err != nil {
			return false, err
		}
		n, _ := res.RowsAffected()
		return n > 0, nil
	}
	tx, err := s.db.Begin()
	if err != nil {
		return false, err
	}
	defer func() { _ = tx.Rollback() }()
	res, err := tx.Exec(`DELETE FROM session_launches WHERE session_id = ?`, id)
	if err != nil {
		return false, err
	}
	n, _ := res.RowsAffected()
	if n > 0 {
		if _, err := appendBusEventsWith(tx, facts, time.Now()); err != nil {
			return false, err
		}
	}
	if err := tx.Commit(); err != nil {
		return false, err
	}
	return n > 0, nil
}

// UnfinishedLaunches returns the open sessions that have a launch, oldest first.
func (s *Store) UnfinishedLaunches() []protocol.SessionID {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		return nil
	}
	rows, err := s.db.Query(`
		SELECT l.session_id FROM session_launches l JOIN sessions s ON s.id = l.session_id
		WHERE s.closed_at = '' ORDER BY l.created_at, l.session_id`)
	if err != nil {
		log.Printf("[store] read unfinished launches: %v", err)
		return nil
	}
	defer rows.Close()
	var ids []protocol.SessionID
	for rows.Next() {
		var id protocol.SessionID
		if err := rows.Scan(&id); err != nil {
			log.Printf("[store] read unfinished launches: %v", err)
			return ids
		}
		ids = append(ids, id)
	}
	return ids
}

func readSessionLaunch(row *sql.Row) (SessionLaunch, error) {
	var request, steps string
	if err := row.Scan(&request, &steps); err != nil {
		return SessionLaunch{}, err
	}
	launch := SessionLaunch{Request: json.RawMessage(request)}
	if err := json.Unmarshal([]byte(steps), &launch.Steps); err != nil {
		return SessionLaunch{}, fmt.Errorf("decode launch steps: %w", err)
	}
	return launch, nil
}
