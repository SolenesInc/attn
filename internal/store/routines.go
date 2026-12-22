package store

import (
	"errors"
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

type RoutineChat struct {
	Session   protocol.SessionID
	Routine   int
	Name      string
	Bot       string
	ProfileID string
	Removed   bool
}

func (s *Store) routineChatsWhere(where string, args ...any) ([]RoutineChat, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, nil
	}
	rows, err := s.home.db.Query(`
		SELECT r.session_id,d.id,d.name,json_extract(d.spec_json,'$.bot'),d.profile_id,d.deleted_at<>''
		FROM automation_runs r JOIN automation_definitions d ON d.id=r.definition_id
		WHERE json_extract(d.spec_json,'$.bot')<>'' AND `+where, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []RoutineChat
	for rows.Next() {
		var chat RoutineChat
		if err := rows.Scan(&chat.Session, &chat.Routine, &chat.Name, &chat.Bot, &chat.ProfileID, &chat.Removed); err != nil {
			return nil, err
		}
		out = append(out, chat)
	}
	return out, rows.Err()
}

func (s *Store) RoutineChats() ([]RoutineChat, error) {
	return s.routineChatsWhere(`r.id IN (
		SELECT (SELECT id FROM automation_runs WHERE session_id=sessions.id ORDER BY created_at DESC,id DESC LIMIT 1)
		FROM sessions WHERE closed_at='')`)
}

func (s *Store) RoutineChatOfSession(session protocol.SessionID) (RoutineChat, bool, error) {
	if session == "" {
		return RoutineChat{}, false, nil
	}
	chats, err := s.routineChatsWhere(`r.session_id=? ORDER BY r.created_at DESC,r.id DESC LIMIT 1`, string(session))
	if err != nil || len(chats) == 0 {
		return RoutineChat{}, false, err
	}
	return chats[0], true, nil
}

func (s *Store) RoutineChatOf(routine int) (RoutineChat, bool, error) {
	chats, err := s.routineChatsWhere(`r.definition_id=? AND r.session_id<>'' ORDER BY r.created_at DESC,r.id DESC LIMIT 1`, routine)
	if err != nil || len(chats) == 0 {
		return RoutineChat{}, false, err
	}
	return chats[0], true, nil
}

func (s *Store) ListRoutines(botID string) ([]AutomationDefinition, error) {
	return s.automationDefinitionsWhere(`deleted_at='' AND json_extract(spec_json,'$.bot')=? ORDER BY name COLLATE NOCASE,id`, botID)
}

func (s *Store) automationDefinitionsWhere(where string, args ...any) ([]AutomationDefinition, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, nil
	}
	rows, err := s.home.db.Query(`SELECT id,name,enabled,revision,spec_json,profile_id,created_at,updated_at,deleted_at FROM automation_definitions WHERE `+where, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []AutomationDefinition
	for rows.Next() {
		definition, err := scanAutomationDefinition(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, *definition)
	}
	return out, rows.Err()
}

func (s *Store) ListRoutineRuns(routine, limit int) ([]AutomationRun, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, nil
	}
	rows, err := s.home.db.Query(`SELECT `+automationRunColumns+` FROM automation_runs
		WHERE definition_id=? AND state<>? ORDER BY created_at DESC,rowid DESC LIMIT ?`, routine, AutomationRunStateCancelled, limit)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []AutomationRun
	for rows.Next() {
		run, err := scanAutomationRun(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, *run)
	}
	return out, rows.Err()
}

func (s *Store) SetAutomationRunSession(id string, session protocol.SessionID, now time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return errors.New("automation persistence unavailable")
	}
	_, err := s.home.db.Exec(`UPDATE automation_runs SET session_id=?,updated_at=? WHERE id=?`, string(session), formatStoredTime(now), id)
	return err
}

func (s *Store) SetAutomationRunOutcome(id, outcome, line string, endedAt, now time.Time, facts ...BusEvent) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return errors.New("automation persistence unavailable")
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, err := tx.Exec(`UPDATE automation_runs SET outcome=?,line=?,ended_at=?,updated_at=? WHERE id=?`, outcome, line, endedAt.UTC().Format(sortableTimeFormat), formatStoredTime(now), id); err != nil {
		return err
	}
	if _, err := appendBusEventsWith(tx, facts, now); err != nil {
		return err
	}
	return tx.Commit()
}
