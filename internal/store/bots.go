package store

import (
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"time"

	"github.com/victorarias/attn/internal/bot"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
)

var (
	ErrBotNameTaken = errors.New("bot name taken")
	ErrBotNotFound  = errors.New("bot not found")
)

type BotChange struct {
	Name         *string
	Description  *string
	Instructions *string
	By           bot.Maker
}

type BotSaved struct {
	Bot      bot.Bot
	Written  bool
	Versions []bot.Version
}

const botColumns = `id, profile_id, name, folder, session_id, last_line, last_line_mentions, description_version, instructions_version,
	COALESCE((SELECT text FROM bot_versions WHERE bot_id = bots.id AND what = 'description' AND version = description_version), ''),
	COALESCE((SELECT text FROM bot_versions WHERE bot_id = bots.id AND what = 'instructions' AND version = instructions_version), '')`

func errBotsNeedSQLite() error {
	return profiles.Errorf(profiles.CodeUnavailable, "bots need the SQLite store")
}

func scanBot(row interface{ Scan(...any) error }) (bot.Bot, error) {
	var b bot.Bot
	var mentions string
	if err := row.Scan(&b.ID, &b.ProfileID, &b.Name, &b.Folder, &b.SessionID, &b.LastLine.Text, &mentions, &b.DescriptionVersion, &b.InstructionsVersion, &b.Description, &b.Instructions); err != nil {
		return b, err
	}
	if err := json.Unmarshal([]byte(mentions), &b.LastLine.Mentions); err != nil {
		return b, fmt.Errorf("read what the last line of the bot %s names: %w", b.ID, err)
	}
	return b, nil
}

func botIn(tx *sql.Tx, id string) (bot.Bot, error) {
	b, err := scanBot(tx.QueryRow(`SELECT `+botColumns+` FROM bots WHERE id = ?`, id))
	if errors.Is(err, sql.ErrNoRows) {
		return bot.Bot{}, ErrBotNotFound
	}
	return b, err
}

func writeBot(tx *sql.Tx, b bot.Bot) error {
	_, err := tx.Exec(`UPDATE bots SET name = ?, description_version = ?, instructions_version = ? WHERE id = ?`, b.Name, b.DescriptionVersion, b.InstructionsVersion, b.ID)
	return err
}

func (s *Store) botsWhere(where string, args ...any) ([]bot.Bot, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, errBotsNeedSQLite()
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
		return errBotsNeedSQLite()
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
	if _, err := tx.Exec(`INSERT INTO bots (id, profile_id, name, folder, session_id, created_at) VALUES (?, ?, ?, ?, ?, ?)`,
		b.ID, b.ProfileID, b.Name, b.Folder, string(session.ID), string(protocol.TimestampNow())); err != nil {
		return err
	}
	if _, err := appendBusEventsWith(tx, facts, stepclock.Process().Wall()); err != nil {
		return err
	}
	return tx.Commit()
}

func (s *Store) SetBot(id string, change BotChange, facts ...BusEvent) (BotSaved, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return BotSaved{}, errBotsNeedSQLite()
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return BotSaved{}, err
	}
	defer tx.Rollback()
	current, err := botIn(tx, id)
	if err != nil {
		return BotSaved{}, err
	}
	next := current
	if change.Name != nil {
		next.Name = *change.Name
	}
	var versions []bot.Version
	for _, text := range []struct {
		what string
		next *string
	}{{bot.Instructions, change.Instructions}, {bot.Description, change.Description}} {
		before, _ := botText(&next, text.what)
		if text.next == nil || *text.next == *before {
			continue
		}
		saved, err := saveBotText(tx, &next, bot.Version{What: text.what, Title: bot.ChangeTitle(text.what, *before, *text.next), Text: *text.next, MadeBy: change.By})
		if err != nil {
			return BotSaved{}, err
		}
		versions = append(versions, saved)
	}
	if next.Name == current.Name && len(versions) == 0 {
		return BotSaved{Bot: current}, nil
	}
	if next.Name != current.Name {
		if err := botNameHeld(tx, next.ProfileID, next.Name, next.ID); err != nil {
			return BotSaved{}, err
		}
		if _, err := tx.Exec(`UPDATE sessions SET user_label = ? WHERE id = ? AND closed_at = ''`, next.Name, next.SessionID); err != nil {
			return BotSaved{}, err
		}
	}
	if err := writeBot(tx, next); err != nil {
		return BotSaved{}, err
	}
	if _, err := appendBusEventsWith(tx, facts, stepclock.Process().Wall()); err != nil {
		return BotSaved{}, err
	}
	return BotSaved{Bot: next, Written: true, Versions: versions}, tx.Commit()
}

func (s *Store) SetBotLastLine(session protocol.SessionID, line bot.Line, facts ...BusEvent) (bool, error) {
	mentions, err := json.Marshal(append([]bot.Mention{}, line.Mentions...))
	if err != nil {
		return false, err
	}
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
	result, err := tx.Exec(`UPDATE bots SET last_line = ?, last_line_mentions = ? WHERE session_id = ? AND (last_line != ? OR last_line_mentions != ?)`,
		line.Text, string(mentions), string(session), line.Text, string(mentions))
	if err != nil {
		return false, err
	}
	if n, err := result.RowsAffected(); err != nil || n == 0 {
		return false, err
	}
	if _, err := appendBusEventsWith(tx, facts, stepclock.Process().Wall()); err != nil {
		return false, err
	}
	return true, tx.Commit()
}

func removeSessionBotTx(tx *sql.Tx, id protocol.SessionID, fact string, at time.Time) error {
	if err := deleteBotVersions(tx, "session_id", string(id)); err != nil {
		return err
	}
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
