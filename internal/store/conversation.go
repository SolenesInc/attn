package store

import (
	"database/sql"
	"errors"
	"fmt"
	"log"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

type SessionConversation struct {
	NativeID       string
	TranscriptPath string
}

var ErrConversationClaimed = errors.New("conversation is bound to another open session")

func (s *Store) TransitionSessionConversation(sessionID protocol.SessionID, nativeID string, transcriptPath string) (bool, error) {
	return s.transitionSessionConversation(sessionID, nativeID, transcriptPath, true, false)
}

func (s *Store) ClaimSessionConversation(sessionID protocol.SessionID, nativeID string, transcriptPath string) (bool, error) {
	return s.transitionSessionConversation(sessionID, nativeID, transcriptPath, true, true)
}

func (s *Store) TransitionSessionResumeID(sessionID protocol.SessionID, nativeID string) (bool, error) {
	return s.transitionSessionConversation(sessionID, nativeID, "", false, false)
}

func (s *Store) transitionSessionConversation(sessionID protocol.SessionID, nativeID string, transcriptPath string, pathRequired bool, exclusiveInProfile bool) (bool, error) {
	sessionID = protocol.TrimID(sessionID)
	nativeID = strings.TrimSpace(nativeID)
	transcriptPath = strings.TrimSpace(transcriptPath)
	if sessionID == "" || nativeID == "" || (pathRequired && transcriptPath == "") {
		return false, nil
	}

	s.mu.Lock()
	defer s.mu.Unlock()

	if s.db == nil {
		return false, nil
	}

	tx, err := s.db.Begin()
	if err != nil {
		return false, fmt.Errorf("begin conversation transition: %w", err)
	}
	defer tx.Rollback()

	var current SessionConversation
	err = tx.QueryRow(`SELECT resume_session_id, transcript_path FROM sessions WHERE id = ?`, sessionID).Scan(
		&current.NativeID,
		&current.TranscriptPath,
	)
	if err == sql.ErrNoRows {
		if err := tx.Commit(); err != nil {
			return false, fmt.Errorf("commit closed-session conversation binding for %s: %w", sessionID, err)
		}
		return false, nil
	}
	if err != nil {
		return false, fmt.Errorf("read conversation binding for session %s: %w", sessionID, err)
	}
	current.NativeID = strings.TrimSpace(current.NativeID)
	current.TranscriptPath = strings.TrimSpace(current.TranscriptPath)
	if exclusiveInProfile {
		var claimed bool
		if err := tx.QueryRow(
			`SELECT EXISTS(SELECT 1 FROM sessions WHERE resume_session_id = ? AND id != ? AND closed_at = '' AND profile_id = (SELECT profile_id FROM sessions WHERE id = ?))`,
			nativeID, sessionID, sessionID,
		).Scan(&claimed); err != nil {
			return false, fmt.Errorf("check conversation claim for session %s: %w", sessionID, err)
		}
		if claimed {
			return false, ErrConversationClaimed
		}
	}
	if pathRequired {
		if current.NativeID == nativeID && current.TranscriptPath == transcriptPath {
			return false, nil
		}
	} else {
		if current.NativeID == nativeID {
			return false, nil
		}
		transcriptPath = ""
	}

	query := `UPDATE sessions SET resume_session_id = ?, transcript_path = ? WHERE id = ? AND closed_at = ''`
	if current.NativeID != "" && current.NativeID != nativeID {
		query = `
			UPDATE sessions
			SET resume_session_id = ?, transcript_path = ?, activity = '', activity_at = '', activity_cursor = ''
			WHERE id = ? AND closed_at = ''
		`
	}
	if _, err := tx.Exec(query, nativeID, transcriptPath, sessionID); err != nil {
		return false, fmt.Errorf("update conversation binding for session %s: %w", sessionID, err)
	}
	if err := tx.Commit(); err != nil {
		return false, fmt.Errorf("commit conversation transition for session %s: %w", sessionID, err)
	}
	return true, nil
}

func (s *Store) GetSessionConversation(sessionID protocol.SessionID) SessionConversation {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if s.db == nil {
		return SessionConversation{}
	}

	var binding SessionConversation
	q, _ := s.sessionReadDBLocked(protocol.TrimID(sessionID))
	if err := q.QueryRow(
		`SELECT resume_session_id, transcript_path FROM sessions WHERE id = ?`, protocol.TrimID(sessionID),
	).Scan(&binding.NativeID, &binding.TranscriptPath); err != nil {
		return SessionConversation{}
	}
	binding.NativeID = strings.TrimSpace(binding.NativeID)
	binding.TranscriptPath = strings.TrimSpace(binding.TranscriptPath)
	return binding
}

func (s *Store) ConversationBoundToOtherSession(sessionID protocol.SessionID, nativeID string) bool {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if s.db == nil {
		return false
	}
	var bound bool
	trimmed := strings.TrimSpace(nativeID)
	id := protocol.TrimID(sessionID)
	if err := s.db.QueryRow(
		`SELECT EXISTS(SELECT 1 FROM sessions WHERE resume_session_id = ? AND id != ? AND closed_at = '')`,
		trimmed, id,
	).Scan(&bound); err == nil && bound {
		return true
	}
	if s.hasMirror.Load() && s.mirrorDB != nil {
		if err := s.mirrorDB.QueryRow(
			`SELECT EXISTS(SELECT 1 FROM sessions WHERE resume_session_id = ? AND id != ? AND closed_at = '')`,
			trimmed, id,
		).Scan(&bound); err == nil && bound {
			return true
		}
	}
	return false
}

func (s *Store) ConversationOwner(sessionID protocol.SessionID, nativeID string) protocol.SessionID {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		return ""
	}
	var owner protocol.SessionID
	id := protocol.TrimID(sessionID)
	q, _ := s.sessionReadDBLocked(id)
	if err := q.QueryRow(`SELECT id FROM sessions WHERE resume_session_id = ? AND id != ?
		AND profile_id = (SELECT profile_id FROM sessions WHERE id = ?)
 AND host = (SELECT host FROM sessions WHERE id = ?)
		ORDER BY closed_at = '' DESC, closed_at DESC LIMIT 1`,
		strings.TrimSpace(nativeID), id, id, id).Scan(&owner); err != nil {
		return ""
	}
	return owner
}

func (s *Store) SetSessionLaunchedAt(sessionID protocol.SessionID, launchedAt time.Time) {
	s.mu.Lock()
	defer s.mu.Unlock()

	if s.db == nil {
		return
	}
	if _, err := s.db.Exec(
		`UPDATE sessions SET launched_at = ? WHERE id = ? AND closed_at = ''`,
		launchedAt.UTC().Format(time.RFC3339Nano),
		sessionID,
	); err != nil {
		log.Printf("[store] SetSessionLaunchedAt: failed for session %s: %v", sessionID, err)
	}
}

func (s *Store) SessionLaunchedAt(sessionID protocol.SessionID) time.Time {
	s.mu.RLock()
	defer s.mu.RUnlock()

	if s.db == nil {
		return time.Time{}
	}
	var launchedAt string
	q, _ := s.sessionReadDBLocked(sessionID)
	if err := q.QueryRow(`SELECT launched_at FROM sessions WHERE id = ?`, sessionID).Scan(&launchedAt); err != nil {
		return time.Time{}
	}
	parsed, err := time.Parse(time.RFC3339Nano, launchedAt)
	if err != nil {
		return time.Time{}
	}
	return parsed
}

func (s *Store) ConversationsOpenInManySessions() [][]protocol.SessionID {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		return nil
	}
	rows, err := s.db.Query(`WITH held AS (
			SELECT id, profile_id, agent, resume_session_id,
				CASE WHEN MAX(lifetime = 'server') OVER (PARTITION BY profile_id, agent, resume_session_id)
					THEN host ELSE '' END AS server_host
			FROM sessions WHERE closed_at = '' AND resume_session_id != '')
		SELECT id, profile_id, server_host, agent, resume_session_id FROM held
		WHERE (profile_id, server_host, agent, resume_session_id) IN (
			SELECT profile_id, server_host, agent, resume_session_id FROM held
			GROUP BY profile_id, server_host, agent, resume_session_id HAVING COUNT(*) > 1)
		ORDER BY profile_id, server_host, agent, resume_session_id, id`)
	if err != nil {
		log.Printf("[store] ConversationsOpenInManySessions: %v", err)
		return nil
	}
	defer rows.Close()
	var groups [][]protocol.SessionID
	var last string
	for rows.Next() {
		var id, profile, host, agent, native string
		if err := rows.Scan(&id, &profile, &host, &agent, &native); err != nil {
			log.Printf("[store] ConversationsOpenInManySessions: %v", err)
			return nil
		}
		if key := profile + "\x00" + host + "\x00" + agent + "\x00" + native; key != last || len(groups) == 0 {
			groups = append(groups, nil)
			last = key
		}
		groups[len(groups)-1] = append(groups[len(groups)-1], protocol.SessionID(id))
	}
	return groups
}
