package store

import (
	"database/sql"
	"errors"

	"github.com/victorarias/attn/internal/bot"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
)

const botVersionsKept = 10

var (
	ErrBotNothingToRevert   = errors.New("no kept version before the newest")
	ErrBotVersionSuperseded = errors.New("a newer version exists")
)

func botText(b *bot.Bot, what string) (text *string, version *int) {
	if what == bot.Description {
		return &b.Description, &b.DescriptionVersion
	}
	return &b.Instructions, &b.InstructionsVersion
}

func saveBotText(tx *sql.Tx, b *bot.Bot, saved bot.Version) (bot.Version, error) {
	text, version := botText(b, saved.What)
	saved.Version = *version + 1
	saved.SavedAt = string(protocol.TimestampNow())
	if _, err := tx.Exec(`INSERT INTO bot_versions (bot_id, what, version, title, text, restored_from, saved_at, made_by) VALUES (?, ?, ?, ?, ?, ?, ?, ?)`,
		b.ID, saved.What, saved.Version, saved.Title, saved.Text, saved.RestoredFrom, saved.SavedAt, string(saved.MadeBy)); err != nil {
		return bot.Version{}, err
	}
	if _, err := tx.Exec(`DELETE FROM bot_versions WHERE bot_id = ? AND what = ? AND version <= ?`, b.ID, saved.What, saved.Version-botVersionsKept); err != nil {
		return bot.Version{}, err
	}
	*text, *version = saved.Text, saved.Version
	return saved, nil
}

func deleteBotVersions(tx *sql.Tx, botColumn, value string) error {
	_, err := tx.Exec(`DELETE FROM bot_versions WHERE bot_id IN (SELECT id FROM bots WHERE `+botColumn+` = ?)`, value)
	return err
}

func (s *Store) BotVersions(id string) ([]bot.Version, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil, nil
	}
	rows, err := s.home.db.Query(`SELECT what, version, title, text, restored_from, saved_at, made_by FROM bot_versions WHERE bot_id = ? ORDER BY what DESC, version DESC`, id)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var versions []bot.Version
	for rows.Next() {
		var v bot.Version
		if err := rows.Scan(&v.What, &v.Version, &v.Title, &v.Text, &v.RestoredFrom, &v.SavedAt, &v.MadeBy); err != nil {
			return nil, err
		}
		versions = append(versions, v)
	}
	return versions, rows.Err()
}

func (s *Store) RevertBot(id, what string, only int, by bot.Maker, facts ...BusEvent) (bot.Bot, bot.Version, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return bot.Bot{}, bot.Version{}, errBotsNeedSQLite()
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return bot.Bot{}, bot.Version{}, err
	}
	defer tx.Rollback()
	b, err := botIn(tx, id)
	if err != nil {
		return bot.Bot{}, bot.Version{}, err
	}
	_, newest := botText(&b, what)
	if *newest == 0 {
		return bot.Bot{}, bot.Version{}, ErrBotNothingToRevert
	}
	if only != 0 && only != *newest {
		return bot.Bot{}, bot.Version{}, ErrBotVersionSuperseded
	}
	before, text := *newest-1, ""
	if before > 0 {
		err := tx.QueryRow(`SELECT text FROM bot_versions WHERE bot_id = ? AND what = ? AND version = ?`, id, what, before).Scan(&text)
		if errors.Is(err, sql.ErrNoRows) {
			return bot.Bot{}, bot.Version{}, ErrBotNothingToRevert
		}
		if err != nil {
			return bot.Bot{}, bot.Version{}, err
		}
	}
	saved, err := saveBotText(tx, &b, bot.Version{What: what, Title: bot.RevertTitle(what), Text: text, RestoredFrom: &before, MadeBy: by})
	if err != nil {
		return bot.Bot{}, bot.Version{}, err
	}
	if err := writeBot(tx, b); err != nil {
		return bot.Bot{}, bot.Version{}, err
	}
	if _, err := appendBusEventsWith(tx, facts, stepclock.Process().Wall()); err != nil {
		return bot.Bot{}, bot.Version{}, err
	}
	return b, saved, tx.Commit()
}
