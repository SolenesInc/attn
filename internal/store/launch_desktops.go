package store

import (
	"database/sql"
	"log"
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

func applyMigration167(tx *sql.Tx, migrationSQL string) error {
	if err := addProfileStampColumns(tx); err != nil {
		return err
	}
	has, err := columnExists(tx, "sessions", "last_desktop_id")
	if err != nil {
		return err
	}
	if !has {
		if _, err := tx.Exec(`ALTER TABLE sessions ADD COLUMN last_desktop_id TEXT NOT NULL DEFAULT ''`); err != nil {
			return err
		}
		if _, err := tx.Exec(`UPDATE sessions SET last_desktop_id = COALESCE((SELECT desktop_id FROM desktop_panes WHERE session_id = sessions.id), '')`); err != nil {
			return err
		}
	}
	has, err = columnExists(tx, "desktops", "empty_since")
	if err != nil {
		return err
	}
	if !has {
		if _, err := tx.Exec(`ALTER TABLE desktops ADD COLUMN empty_since TEXT NOT NULL DEFAULT ''`); err != nil {
			return err
		}
	}
	has, err = columnExists(tx, "profile_migration", "launch_review_complete")
	if err != nil {
		return err
	}
	if !has {
		if _, err := tx.Exec(`ALTER TABLE profile_migration ADD COLUMN launch_review_complete INTEGER NOT NULL DEFAULT 0`); err != nil {
			return err
		}
	}
	_, err = tx.Exec(migrationSQL)
	return err
}

const removableUnnamedDesktop = `tree_json = '' ` +
	`AND name = '' ` +
	`AND id != (SELECT current_desktop_id FROM profiles WHERE id = desktops.profile_id) ` +
	`AND NOT EXISTS (SELECT 1 FROM profile_migration WHERE phase = 'placement_required') ` +
	`AND NOT EXISTS (SELECT 1 FROM launch_desktops WHERE desktop_id = desktops.id)`

const removableDesktop = `tree_json = '' ` +
	`AND id != (SELECT current_desktop_id FROM profiles WHERE id = desktops.profile_id) ` +
	`AND NOT EXISTS (SELECT 1 FROM profile_migration WHERE phase = 'placement_required') ` +
	`AND (` +
	`(name = '' AND NOT EXISTS (SELECT 1 FROM launch_desktops WHERE desktop_id = desktops.id)) ` +
	`OR ephemeral != 0` +
	`)`

func removableDesktopCondition(tx *sql.Tx) (string, error) {
	hasEphemeral, err := columnExists(tx, "desktops", "ephemeral")
	if err != nil {
		return "", err
	}
	if !hasEphemeral {
		return removableUnnamedDesktop, nil
	}
	hasKind, err := columnExists(tx, "desktops", "kind")
	if err != nil || !hasKind {
		return removableDesktop, err
	}
	return removableDesktop + ` AND kind = 'desktop'`, nil
}

func stampEmptyDesktops(tx *sql.Tx, now string) (bool, error) {
	removable, err := removableDesktopCondition(tx)
	if err != nil {
		return false, err
	}
	var stale bool
	if err := tx.QueryRow(`SELECT EXISTS(SELECT 1 FROM desktops WHERE (empty_since = '') = (` + removable + `))`).Scan(&stale); err != nil || !stale {
		return false, err
	}
	if _, err := tx.Exec(`UPDATE desktops SET empty_since = '' WHERE empty_since != '' AND NOT (` + removable + `)`); err != nil {
		return false, err
	}
	stamped, err := tx.Exec(`UPDATE desktops SET empty_since = ? WHERE empty_since = '' AND `+removable, now)
	if err != nil {
		return false, err
	}
	count, err := stamped.RowsAffected()
	return count > 0, err
}

type TerminalBinding struct {
	TerminalID protocol.TerminalID
	SessionID  protocol.SessionID
	Copied     bool
	AskID      string
	MoveCheck  string
	ChatSignIn protocol.ChatSignInPlace
}

func (s *Store) announceTerminalBindingsLocked() {
	if s.terminalBindings == nil || s.home.db == nil {
		return
	}
	rows, err := s.home.db.Query(`SELECT b.terminal_id, b.session_id, COALESCE(b.ask_id, ''), COALESCE(b.move_check, ''), COALESCE(b.chat_sign_in_agent, '') FROM terminal_bindings b
 LEFT JOIN desktop_panes p ON p.runtime_id = b.terminal_id
 ORDER BY COALESCE(p.created_at, ''), COALESCE(p.pane_id, ''), b.terminal_id`)
	if err != nil {
		log.Printf("[store] listing terminal bindings: %v", err)
		return
	}
	defer rows.Close()
	var bindings []TerminalBinding
	for rows.Next() {
		var binding TerminalBinding
		if err := rows.Scan(&binding.TerminalID, &binding.SessionID, &binding.AskID, &binding.MoveCheck, &binding.ChatSignIn.Agent); err != nil {
			log.Printf("[store] listing terminal bindings: %v", err)
			return
		}
		bindings = append(bindings, binding)
	}
	if err := rows.Err(); err != nil {
		log.Printf("[store] listing terminal bindings: %v", err)
		return
	}
	if mdb := s.mirror.activeDBLocked(); mdb != nil {
		mRows, err := mdb.Query(`SELECT terminal_id, session_id, COALESCE(ask_id, ''), COALESCE(move_check, ''), COALESCE(chat_sign_in_agent, '') FROM terminal_bindings ORDER BY terminal_id`)
		if err != nil {
			log.Printf("[store] listing mirror terminal bindings: %v", err)
			return
		}
		defer mRows.Close()
		for mRows.Next() {
			var binding TerminalBinding
			binding.Copied = true
			if err := mRows.Scan(&binding.TerminalID, &binding.SessionID, &binding.AskID, &binding.MoveCheck, &binding.ChatSignIn.Agent); err != nil {
				log.Printf("[store] listing mirror terminal bindings: %v", err)
				return
			}
			bindings = append(bindings, binding)
		}
		if err := mRows.Err(); err != nil {
			log.Printf("[store] listing mirror terminal bindings: %v", err)
			return
		}
	}
	s.terminalBindings(bindings)
}

func (s *Store) announceEmptyDesktop(emptiedAt time.Time) {
	if s.emptyDesktop != nil {
		s.emptyDesktop(emptiedAt)
	}
}

func bindTerminalTx(tx *sql.Tx, terminal protocol.TerminalID, session protocol.SessionID) error {
	_, err := tx.Exec(`INSERT INTO terminal_bindings (terminal_id, session_id) VALUES (?, ?)
 ON CONFLICT(terminal_id) DO UPDATE SET session_id = excluded.session_id, ask_id = NULL, move_check = NULL, chat_sign_in_agent = NULL`, terminal, session)
	return err
}

func (s *Store) PlaceInAsk(session protocol.SessionID, terminal protocol.TerminalID, askID string) error {
	return s.profilesTx(func(tx *sql.Tx, _ string) error {
		return expectOpenAsk(tx.Exec(`INSERT INTO terminal_bindings (terminal_id, session_id, ask_id)
 SELECT ?, ?, ? WHERE EXISTS (SELECT 1 FROM asks WHERE id = ? AND `+openAsk+`)
 ON CONFLICT(terminal_id) DO UPDATE SET session_id = excluded.session_id, ask_id = excluded.ask_id, move_check = NULL, chat_sign_in_agent = NULL`, terminal, session, askID, askID))
	})
}

func (s *Store) PlaceInMoveCheck(session protocol.SessionID, terminal protocol.TerminalID, check string) error {
	return s.profilesTx(func(tx *sql.Tx, _ string) error {
		_, err := tx.Exec(`INSERT INTO terminal_bindings (terminal_id, session_id, move_check) VALUES (?, ?, ?)
 ON CONFLICT(terminal_id) DO UPDATE SET session_id = excluded.session_id, ask_id = NULL, move_check = excluded.move_check, chat_sign_in_agent = NULL`, terminal, session, check)
		return err
	})
}

func (s *Store) TerminalsOfAllMoveChecks() ([]TerminalBinding, error) {
	return s.moveCheckTerminals(``)
}

func (s *Store) moveCheckTerminals(onHost string, args ...any) ([]TerminalBinding, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, nil
	}
	rows, err := s.home.db.Query(`SELECT b.terminal_id, b.session_id, b.move_check FROM terminal_bindings b JOIN sessions s ON s.id = b.session_id
 WHERE b.move_check IS NOT NULL`+onHost+` ORDER BY b.terminal_id`, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var bindings []TerminalBinding
	for rows.Next() {
		var binding TerminalBinding
		if err := rows.Scan(&binding.TerminalID, &binding.SessionID, &binding.MoveCheck); err != nil {
			return nil, err
		}
		bindings = append(bindings, binding)
	}
	return bindings, rows.Err()
}

func (s *Store) TerminalsOfClosedAsks() ([]TerminalBinding, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, nil
	}
	rows, err := s.home.db.Query(`SELECT b.terminal_id, b.session_id, b.ask_id FROM terminal_bindings b JOIN sessions s ON s.id = b.session_id
 WHERE b.ask_id IS NOT NULL
 AND NOT EXISTS (SELECT 1 FROM asks a WHERE a.id = b.ask_id AND a.` + openAsk + `) ORDER BY b.terminal_id`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var bindings []TerminalBinding
	for rows.Next() {
		var binding TerminalBinding
		if err := rows.Scan(&binding.TerminalID, &binding.SessionID, &binding.AskID); err != nil {
			return nil, err
		}
		bindings = append(bindings, binding)
	}
	return bindings, rows.Err()
}
