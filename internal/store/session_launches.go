package store

import (
	"encoding/json"
	"errors"
	"log"
	"time"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
)

type SessionLaunch struct {
	Request json.RawMessage
	Steps   []protocol.LaunchStep
}

func (s *Store) AddWithLaunchUnlessTeardown(session *protocol.Session, userLabel string, launch SessionLaunch, facts ...BusEvent) error {
	steps, err := json.Marshal(launch.Steps)
	if err != nil {
		return err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return errors.New("store has no database")
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer func() { _ = tx.Rollback() }()
	if err := s.addCheckedIn(tx, session, userLabel, true); err != nil {
		return err
	}
	now := stepclock.Process().Wall()
	stamp := now.UTC().Format(time.RFC3339Nano)
	if _, err := tx.Exec(`
		INSERT INTO session_launches (session_id, request, steps, created_at, updated_at)
		VALUES (?, ?, ?, ?, ?)
		ON CONFLICT(session_id) DO UPDATE SET request = excluded.request, steps = excluded.steps, updated_at = excluded.updated_at`,
		session.ID, string(launch.Request), string(steps), stamp, stamp); err != nil {
		return err
	}
	if _, err := appendBusEventsWith(tx, facts, now); err != nil {
		return err
	}
	return tx.Commit()
}

func (s *Store) UnfinishedLaunches() []protocol.SessionID {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil
	}
	rows, err := s.home.db.Query(`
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
