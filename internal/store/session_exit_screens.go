package store

import (
	"database/sql"
	"errors"
	"log"
	"time"

	"github.com/victorarias/attn/internal/protocol"
)

type SessionExitScreen struct {
	SessionID  protocol.SessionID
	Text       string
	Cols       int
	Rows       int
	ExitCode   int
	ExitSignal string
	ExitedAt   string
}

const upsertSessionExitScreenSQL = `
	INSERT INTO session_exit_screens
		(session_id, text, cols, rows, exit_code, exit_signal, exited_at)
	VALUES (?, ?, ?, ?, ?, ?, ?)
	ON CONFLICT(session_id) DO UPDATE SET
		text = excluded.text, cols = excluded.cols, rows = excluded.rows,
		exit_code = excluded.exit_code, exit_signal = excluded.exit_signal,
		exited_at = excluded.exited_at`

func (s *Store) SaveSessionExitScreen(rec SessionExitScreen, now time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return errors.New("store has no database")
	}
	_, err := s.home.db.Exec(upsertSessionExitScreenSQL,
		rec.SessionID, rec.Text, rec.Cols, rec.Rows, rec.ExitCode, rec.ExitSignal, now.Format(time.RFC3339Nano))
	return err
}

func (s *Store) GetSessionExitScreen(sessionID protocol.SessionID) *SessionExitScreen {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil
	}
	rec := SessionExitScreen{SessionID: sessionID}
	err := s.home.db.QueryRow(`
		SELECT text, cols, rows, exit_code, exit_signal, exited_at
		FROM session_exit_screens WHERE session_id = ?`, sessionID).
		Scan(&rec.Text, &rec.Cols, &rec.Rows, &rec.ExitCode, &rec.ExitSignal, &rec.ExitedAt)
	if err != nil {
		if !errors.Is(err, sql.ErrNoRows) {
			log.Printf("[store] GetSessionExitScreen %s: %v", sessionID, err)
		}
		return nil
	}
	return &rec
}

func (s *Store) DeleteSessionExitScreenBefore(sessionID protocol.SessionID, before time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return nil
	}
	var stamp string
	err := s.home.db.QueryRow(`SELECT exited_at FROM session_exit_screens WHERE session_id = ?`, sessionID).Scan(&stamp)
	if errors.Is(err, sql.ErrNoRows) {
		return nil
	}
	if err != nil {
		return err
	}
	exitedAt, err := time.Parse(time.RFC3339Nano, stamp)
	if err != nil {
		return err
	}
	if !exitedAt.Before(before) {
		return nil
	}
	_, err = s.home.db.Exec(`DELETE FROM session_exit_screens WHERE session_id = ?`, sessionID)
	return err
}

func (s *Store) GetSessionExit(sessionID protocol.SessionID) *protocol.TerminalExit {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil
	}
	var rec SessionExitScreen
	err := s.home.db.QueryRow(`SELECT exit_code, exit_signal, exited_at FROM session_exit_screens WHERE session_id = ?`, sessionID).
		Scan(&rec.ExitCode, &rec.ExitSignal, &rec.ExitedAt)
	if errors.Is(err, sql.ErrNoRows) {
		return nil
	}
	if err != nil {
		log.Printf("[store] GetSessionExit %s: %v", sessionID, err)
		return nil
	}
	return rec.TerminalExit()
}

func (rec *SessionExitScreen) TerminalExit() *protocol.TerminalExit {
	exit := &protocol.TerminalExit{Code: rec.ExitCode, At: rec.ExitedAt}
	if rec.ExitSignal != "" {
		exit.Signal = protocol.Ptr(rec.ExitSignal)
	}
	return exit
}
