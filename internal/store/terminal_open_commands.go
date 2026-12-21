package store

import (
	"errors"
	"time"

	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/protocol"
)

type TerminalOpenCommand struct {
	Terminal   protocol.TerminalID
	Opener     protocol.SessionID
	Command    string
	Submitting bool
}

func (s *Store) RecordTerminalOpenCommand(command TerminalOpenCommand, at time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	_, err := s.home.db.Exec(`INSERT INTO terminal_open_commands (terminal_id, opener_session_id, command, created_at) VALUES (?, ?, ?, ?)`,
		command.Terminal, command.Opener, command.Command, at.UTC().Format(sortableTimeFormat))
	return err
}

func (s *Store) TerminalOpenCommands() ([]TerminalOpenCommand, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	rows, err := s.home.db.Query(`SELECT terminal_id, opener_session_id, command, submitting_at IS NOT NULL FROM terminal_open_commands ORDER BY created_at, terminal_id`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var commands []TerminalOpenCommand
	for rows.Next() {
		var command TerminalOpenCommand
		if err := rows.Scan(&command.Terminal, &command.Opener, &command.Command, &command.Submitting); err != nil {
			return nil, err
		}
		commands = append(commands, command)
	}
	return commands, rows.Err()
}

var ErrTerminalClosedBeforeTyping = errors.New("the terminal closed before attn typed the command")

func (s *Store) MarkTerminalOpenCommandSubmitting(terminal protocol.TerminalID, session protocol.SessionID, at time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	result, err := s.home.db.Exec(`UPDATE terminal_open_commands SET submitting_at = ? WHERE terminal_id = ?
		AND EXISTS (SELECT 1 FROM sessions WHERE id = ? AND closed_at = '')`, at.UTC().Format(sortableTimeFormat), terminal, session)
	if err != nil {
		return err
	}
	claimed, err := result.RowsAffected()
	if err == nil && claimed == 0 {
		err = ErrTerminalClosedBeforeTyping
	}
	return err
}

func (s *Store) ForgetTerminalOpenCommand(terminal protocol.TerminalID) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	_, err := s.home.db.Exec(`DELETE FROM terminal_open_commands WHERE terminal_id = ?`, terminal)
	return err
}

func (s *Store) NoticeTerminalOpenCommandNotTyped(terminal protocol.TerminalID, notice inbox.Item, at time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err := putInbox(tx, notice, at); err != nil {
		return err
	}
	if _, err := tx.Exec(`DELETE FROM terminal_open_commands WHERE terminal_id = ?`, terminal); err != nil {
		return err
	}
	return tx.Commit()
}
