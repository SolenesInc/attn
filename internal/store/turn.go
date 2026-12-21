package store

import (
	"database/sql"
	"log"
	"time"

	"github.com/victorarias/attn/internal/attention"
	"github.com/victorarias/attn/internal/protocol"
)

type TurnStamps struct {
	OpenedAt     time.Time
	SettledAt    time.Time
	SnoozedUntil time.Time
	AgentAt      time.Time
	RequestedAt  time.Time
	CaptureAt    time.Time
}

type TurnOpening struct {
	Opens        bool
	BreaksSnooze bool
}

type TurnOpeningOutcome struct {
	HeldBySnooze bool
	EndedSnooze  time.Time
}

func (s *Store) SnoozedSessions() map[protocol.SessionID]time.Time {
	s.mu.RLock()
	defer s.mu.RUnlock()

	snoozed := make(map[protocol.SessionID]time.Time)

	if s.db == nil {
		for id, stamps := range s.turnStamps {
			if !stamps.SnoozedUntil.IsZero() {
				snoozed[id] = stamps.SnoozedUntil
			}
		}
		return snoozed
	}

	readSnoozed := func(db *sql.DB) {
		rows, err := db.Query(`SELECT id, turn_snoozed_until FROM sessions_with_runtime WHERE turn_snoozed_until != '' AND closed_at = ''`)
		if err != nil {
			log.Printf("[store] SnoozedSessions: failed: %v", err)
			return
		}
		defer rows.Close()
		for rows.Next() {
			var (
				id    string
				until string
			)
			if err := rows.Scan(&id, &until); err != nil {
				log.Printf("[store] SnoozedSessions: scan failed: %v", err)
				continue
			}
			if parsed := parseTurnStamp(until); !parsed.IsZero() {
				snoozed[protocol.SessionID(id)] = parsed
			}
		}
	}
	readSnoozed(s.db)
	if s.hasMirror.Load() && s.mirrorDB != nil {
		readSnoozed(s.mirrorDB)
	}
	return snoozed
}

func (s *Store) TurnStamps(id protocol.SessionID) TurnStamps {
	s.mu.RLock()
	defer s.mu.RUnlock()
	return s.turnStampsLocked(id)
}

func (s *Store) turnStampsLocked(id protocol.SessionID) TurnStamps {
	if s.db == nil {
		return s.turnStamps[id]
	}

	var (
		opened    string
		settled   string
		snoozed   string
		agent     string
		requested string
		capture   string
	)
	targetDB, _ := s.runtimeReadDBLocked(id)
	err := targetDB.QueryRow(
		`SELECT turn_opened_at, turn_settled_at, turn_snoozed_until, turn_agent_at, turn_requested_at, turn_capture_at FROM session_runtime WHERE session_id = ?`, id).
		Scan(&opened, &settled, &snoozed, &agent, &requested, &capture)
	if err != nil {
		if err != sql.ErrNoRows {
			log.Printf("[store] TurnStamps: failed for session %s: %v", id, err)
		}
		return TurnStamps{}
	}
	return TurnStamps{
		OpenedAt:     parseTurnStamp(opened),
		SettledAt:    parseTurnStamp(settled),
		SnoozedUntil: parseTurnStamp(snoozed),
		AgentAt:      parseTurnStamp(agent),
		RequestedAt:  parseTurnStamp(requested),
		CaptureAt:    parseTurnStamp(capture),
	}
}

func (s *Store) SetTurn(id protocol.SessionID, openedAt, settledAt time.Time) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		stamps := s.turnStamps[id]
		stamps.OpenedAt, stamps.SettledAt = openedAt, settledAt
		s.setTurnStampsLocked(id, stamps)
		return true
	}
	targetDB, mirrored := s.sessionReadDBLocked(id)
	result, err := targetDB.Exec(`INSERT INTO session_runtime (session_id, turn_opened_at, turn_settled_at, agent)
		SELECT ?, ?, ?, agent FROM sessions WHERE id = ? AND closed_at = ''
		ON CONFLICT (session_id) DO UPDATE SET turn_opened_at = excluded.turn_opened_at, turn_settled_at = excluded.turn_settled_at`,
		id, turnStamp(openedAt), turnStamp(settledAt), id)
	if err != nil {
		log.Printf("[store] SetTurn: session=%s: %v", id, err)
		return false
	}
	changed, err := result.RowsAffected()
	if err == nil && changed > 0 && mirrored {
		s.mirroredRuntimes[id] = true
		s.hasMirror.Store(true)
	}
	return err == nil && changed > 0
}

func settleOwedTurnsTx(tx *sql.Tx, at, sessions string, args ...any) error {
	_, err := tx.Exec(`UPDATE session_runtime SET turn_settled_at = MAX(?, turn_opened_at)
		WHERE turn_opened_at > turn_settled_at AND session_id IN (`+sessions+`)`, append([]any{at}, args...)...)
	return err
}

func (s *Store) setTurnStampsLocked(id protocol.SessionID, stamps TurnStamps) {
	if s.turnStamps == nil {
		s.turnStamps = make(map[protocol.SessionID]TurnStamps)
	}
	s.turnStamps[id] = stamps
}

func parseTurnStamp(value string) time.Time { return parseStoreTime(value) }

func ApplyTurnStamps(session *protocol.Session, stamps TurnStamps) {
	session.TurnOpenedAt = nil
	if stamps.OpenedAt.After(stamps.SettledAt) {
		session.TurnOpenedAt = protocol.Ptr(stamps.OpenedAt.UTC().Format(time.RFC3339Nano))
	}
	session.TurnSnoozedUntil = nil
	if !stamps.SnoozedUntil.IsZero() {
		session.TurnSnoozedUntil = protocol.Ptr(stamps.SnoozedUntil.UTC().Format(time.RFC3339Nano))
	}
	session.TurnByAgent = nil
	if attention.TurnByAgent(stamps.OpenedAt, stamps.SettledAt, stamps.AgentAt) {
		session.TurnByAgent = protocol.Ptr(true)
	}
}

func (s *Store) SetSessionPriority(id protocol.SessionID, priority bool) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		session := s.sessions[id]
		if session == nil {
			return false
		}
		session.Priority = nil
		if priority {
			session.Priority = protocol.Ptr(true)
		}
		return true
	}
	result, err := s.db.Exec(`UPDATE sessions SET priority = ? WHERE id = ? AND closed_at = ''`, boolToInt(priority), id)
	if err != nil {
		log.Printf("[store] SetSessionPriority: failed for session %s: %v", id, err)
		return false
	}
	updated, err := result.RowsAffected()
	return err == nil && updated == 1
}
