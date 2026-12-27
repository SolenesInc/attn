package store

import (
	"database/sql"
	"errors"
	"fmt"
	"time"

	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/who"
)

var (
	ErrAskNotOpen    = errors.New("the ask is not open")
	ErrAskerGone     = errors.New("the asking session is not live")
	ErrAskSeedClosed = errors.New("the seed the ask is about is no longer open")
)

type Ask struct {
	ID         string
	SessionID  protocol.SessionID
	To         who.Address
	Subject    string
	Markdown   string
	BaseDir    string
	Host       string
	Cwd        string
	CreatedAt  string
	Re         *protocol.AskThread
	Amendments []AskAmendment
	References []protocol.AskReference
	Reply      *protocol.AskReply
}

type AskAmendment struct {
	Markdown   string
	AmendedAt  time.Time
	References []protocol.AskReference
}

const (
	askedColumns = "id, session_id, address, subject, markdown, base_dir, host, cwd, created_at, re_ask_id, re_subject, re_answer, re_answered_at"
)

const (
	openAsk        = "answered_at = ''"
	askedInBotChat = "session_id IN (SELECT session_id FROM bots)"
)

func (s *Store) AddAsk(a Ask, defaultDueAt time.Time, facts ...BusEvent) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return fmt.Errorf("asks need the SQLite store")
	}
	dueAt := ""
	if !defaultDueAt.IsZero() {
		dueAt = defaultDueAt.UTC().Format(sortableTimeFormat)
	}
	var re protocol.AskThread
	if a.Re != nil {
		re = *a.Re
	}
	query := "INSERT INTO asks (" + askedColumns + ", default_due_at) SELECT ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ? WHERE EXISTS (SELECT 1 FROM sessions WHERE id = ? AND closed_at = '')"
	args := []any{a.ID, a.SessionID, a.To.String(), a.Subject, a.Markdown, a.BaseDir, a.Host, a.Cwd, a.CreatedAt,
		re.AskID, protocol.Deref(re.Subject), protocol.Deref(re.Answer), protocol.Deref(re.AnsweredAt), dueAt, a.SessionID}
	if seedID, ok := a.To.TenderOf(); ok {
		_, seeds, found, err := readCollection(s.home.db, garden.Namespace, garden.CollectionSeeds)
		if err != nil {
			return err
		}
		if !found {
			return ErrAskSeedClosed
		}
		query += " AND EXISTS (SELECT 1 FROM " + seeds + " WHERE id = ? AND json_extract(body, '$.status') IN (?, ?, ?))"
		args = append(args, seedID, garden.StatusPlanted, garden.StatusGrowing, garden.StatusParked)
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer func() { _ = tx.Rollback() }()
	result, err := tx.Exec(query, args...)
	if err != nil {
		return err
	}
	n, err := result.RowsAffected()
	if err != nil {
		return err
	}
	if n > 0 {
		if err := addAskReferences(tx, a.ID, 0, a.References); err != nil {
			return err
		}
		if _, err := appendBusEventsWith(tx, facts, stepclock.Process().Wall()); err != nil {
			return err
		}
		return tx.Commit()
	}
	var live int
	if err := tx.QueryRow("SELECT count(*) FROM sessions WHERE id = ? AND closed_at = ''", a.SessionID).Scan(&live); err != nil {
		return err
	}
	if live == 0 {
		return ErrAskerGone
	}
	return ErrAskSeedClosed
}

func addAskReferences(tx *sql.Tx, askID string, amendment int, references []protocol.AskReference) error {
	for i, r := range references {
		if _, err := tx.Exec("INSERT INTO ask_references (ask_id, amendment, seq, kind, text, host, path, line) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
			askID, amendment, i, string(r.Kind), r.Text, protocol.Deref(r.Host), r.Path, r.Line); err != nil {
			return fmt.Errorf("ask %s reference %q: %w", askID, r.Text, err)
		}
	}
	return nil
}

func (s *Store) CloseAsk(id string, facts ...BusEvent) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return ErrAskNotOpen
	}
	tx, err := s.home.db.Begin()
	if err != nil {
		return err
	}
	defer func() { _ = tx.Rollback() }()
	if err := expectOpenAsk(tx.Exec("DELETE FROM asks WHERE id = ? AND "+openAsk, id)); err != nil {
		return err
	}
	if _, err := appendBusEventsWith(tx, facts, stepclock.Process().Wall()); err != nil {
		return err
	}
	return tx.Commit()
}

func expectOpenAsk(result sql.Result, err error) error {
	if err != nil {
		return err
	}
	if n, err := result.RowsAffected(); err != nil || n == 0 {
		return ErrAskNotOpen
	}
	return nil
}

func closeSessionAsks(db rowsQuerier, id protocol.SessionID) ([]string, error) {
	return changedAsks(db, "DELETE FROM asks WHERE address = ? OR (session_id = ? AND "+askedInBotChat+" AND NOT "+openAsk+") RETURNING id", who.ToSession(id).String(), id)
}

func changedAsks(db rowsQuerier, query string, args ...any) ([]string, error) {
	rows, err := db.Query(query, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var ids []string
	for rows.Next() {
		var id string
		if err := rows.Scan(&id); err != nil {
			return nil, err
		}
		ids = append(ids, id)
	}
	return ids, rows.Err()
}
