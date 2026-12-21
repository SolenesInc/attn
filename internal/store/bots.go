package store

import (
	"database/sql"
	"errors"
	"fmt"
	"time"

	"github.com/victorarias/attn/internal/bot"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
)

var (
	ErrBotNameTaken = errors.New("bot name taken")
	ErrBotNotFound  = errors.New("bot not found")
)

type BotChange struct {
	Name         *string
	Description  *string
	Instructions *string
}

const botColumns = `id, profile_id, name, description, instructions, instructions_version, folder, session_id, last_line`

func scanBot(row interface{ Scan(...any) error }) (bot.Bot, error) {
	var b bot.Bot
	err := row.Scan(&b.ID, &b.ProfileID, &b.Name, &b.Description, &b.Instructions, &b.InstructionsVersion, &b.Folder, &b.SessionID, &b.LastLine)
	return b, err
}

func (s *Store) botsWhere(where string, args ...any) ([]bot.Bot, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, profiles.Errorf(profiles.CodeUnavailable, "bots need the SQLite store")
	}
	rows, err := s.home.db.Query(`SELECT `+botColumns+` FROM bots WHERE `+where+` ORDER BY name COLLATE NOCASE, id`, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var bots []bot.Bot
	for rows.Next() {
		b, err := scanBot(rows)
		if err != nil {
			return nil, err
		}
		bots = append(bots, b)
	}
	return bots, rows.Err()
}

func (s *Store) Bots(profileID string) ([]bot.Bot, error) {
	return s.botsWhere(`profile_id = ?`, profileID)
}

func (s *Store) AllBots() ([]bot.Bot, error) {
	if s.home.db == nil {
		return nil, nil
	}
	return s.botsWhere(`1`)
}

func (s *Store) BotOfSession(id protocol.SessionID) (bot.Bot, bool, error) {
	if s.home.db == nil {
		return bot.Bot{}, false, nil
	}
	bots, err := s.botsWhere(`session_id = ?`, string(id))
	if err != nil || len(bots) == 0 {
		return bot.Bot{}, false, err
	}
	return bots[0], true, nil
}

func botNameHeld(tx *sql.Tx, profileID, name, except string) error {
	var holder string
	err := tx.QueryRow(`SELECT name FROM bots WHERE profile_id = ? AND name = ? COLLATE NOCASE AND id != ?`, profileID, name, except).Scan(&holder)
	if errors.Is(err, sql.ErrNoRows) {
		return nil
	}
	if err != nil {
		return err
	}
	return fmt.Errorf("%w: the bot %s has that name", ErrBotNameTaken, holder)
}

func (s *Store) AddBotChat(session *protocol.Session, b bot.Bot, facts ...BusEvent) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return profiles.Errorf(profiles.CodeUnavailable, "bots need the SQLite store")
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err := botNameHeld(tx, b.ProfileID, b.Name, b.ID); err != nil {
		return err
	}
	if err := s.addCheckedIn(tx, session, b.Name, true); err != nil {
		return err
	}
	if _, err := tx.Exec(`INSERT INTO bots (`+botColumns+`, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
		b.ID, b.ProfileID, b.Name, b.Description, b.Instructions, b.InstructionsVersion, b.Folder, string(session.ID), b.LastLine, string(protocol.TimestampNow())); err != nil {
		return err
	}
	if _, err := appendBusEventsWith(tx, facts, time.Now()); err != nil {
		return err
	}
	return tx.Commit()
}

func (s *Store) SetBot(id string, change BotChange, facts ...BusEvent) (bot.Bot, bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return bot.Bot{}, false, profiles.Errorf(profiles.CodeUnavailable, "bots need the SQLite store")
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return bot.Bot{}, false, err
	}
	defer tx.Rollback()
	current, err := scanBot(tx.QueryRow(`SELECT `+botColumns+` FROM bots WHERE id = ?`, id))
	if errors.Is(err, sql.ErrNoRows) {
		return bot.Bot{}, false, ErrBotNotFound
	}
	if err != nil {
		return bot.Bot{}, false, err
	}
	next := current
	if change.Name != nil {
		next.Name = *change.Name
	}
	if change.Description != nil {
		next.Description = *change.Description
	}
	if change.Instructions != nil && *change.Instructions != current.Instructions {
		next.Instructions = *change.Instructions
		next.InstructionsVersion++
	}
	if next == current {
		return current, false, nil
	}
	if next.Name != current.Name {
		if err := botNameHeld(tx, next.ProfileID, next.Name, next.ID); err != nil {
			return bot.Bot{}, false, err
		}
		if _, err := tx.Exec(`UPDATE sessions SET user_label = ? WHERE id = ? AND closed_at = ''`, next.Name, next.SessionID); err != nil {
			return bot.Bot{}, false, err
		}
	}
	if _, err := tx.Exec(`UPDATE bots SET name = ?, description = ?, instructions = ?, instructions_version = ? WHERE id = ?`,
		next.Name, next.Description, next.Instructions, next.InstructionsVersion, next.ID); err != nil {
		return bot.Bot{}, false, err
	}
	if _, err := appendBusEventsWith(tx, facts, time.Now()); err != nil {
		return bot.Bot{}, false, err
	}
	return next, true, tx.Commit()
}

func (s *Store) SetBotLastLine(session protocol.SessionID, line string, facts ...BusEvent) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return false, nil
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return false, err
	}
	defer tx.Rollback()
	result, err := tx.Exec(`UPDATE bots SET last_line = ? WHERE session_id = ? AND last_line != ?`, line, string(session), line)
	if err != nil {
		return false, err
	}
	if n, err := result.RowsAffected(); err != nil || n == 0 {
		return false, err
	}
	if _, err := appendBusEventsWith(tx, facts, time.Now()); err != nil {
		return false, err
	}
	return true, tx.Commit()
}

func removeSessionBotTx(tx *sql.Tx, id protocol.SessionID, fact string, at time.Time) error {
	rows, err := tx.Query(`DELETE FROM bots WHERE session_id = ? RETURNING id`, string(id))
	if err != nil {
		return err
	}
	var removed []string
	for rows.Next() {
		var bot string
		if err := rows.Scan(&bot); err != nil {
			rows.Close()
			return err
		}
		removed = append(removed, bot)
	}
	err = rows.Err()
	rows.Close()
	if err != nil {
		return err
	}
	return appendFactsForIDs(tx, fact, removed, at)
}
