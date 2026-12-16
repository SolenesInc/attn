// Package chatlog keeps each attn chat's log: its entries, its inputs, the lines attn owes its agent, the calls attn
// waits on, its position and its journal offset. The owner daemon keeps every chat's log in one SQLite file,
// chatlog.db, beside attn.db.
//
// One commit is one Batch, whole or not at all, and moves the chat's position by one. A batch that changes nothing is
// not a commit. A reader waits for a commit past a position with Chat.Wait.
//
// Batching rule for a journal reader: commit every line one read of the journal finds in one batch, at most
// MaxBatchLines, and never wait for more lines to arrive.
package chatlog

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"net/url"
	"os"
	"path/filepath"
	"sync"

	_ "github.com/mattn/go-sqlite3"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
)

// MaxBatchLines bounds one batch of journal lines, so a catch-up never holds the writer long enough to stall another
// chat's stream. 512 lines committed in 3 to 13 ms on oma (NVMe, btrfs) beside 21k to 35k attn.db writes a second,
// under the 21.7 ms between lines of the fastest stream measured (46 a second); 1024 took up to 45 ms (2026-12-08).
const MaxBatchLines = 512

// Log is the open chatlog.db.
type Log struct {
	write *sql.DB
	read  *sql.DB

	mu    sync.Mutex
	chats map[string]*Chat
}

// Open opens the file at path, creating it and applying its migrations as needed. It refuses a file that holds a
// migration this build does not know.
func Open(path string) (*Log, error) {
	path, err := filepath.Abs(path)
	if err != nil {
		return nil, err
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		return nil, err
	}
	f, err := os.OpenFile(path, os.O_CREATE|os.O_RDWR, 0o600)
	if err != nil {
		return nil, err
	}
	if err := f.Close(); err != nil {
		return nil, err
	}
	write, err := sql.Open("sqlite3", dsn(path, "immediate"))
	if err != nil {
		return nil, err
	}
	write.SetMaxOpenConns(1)
	if err := migrate(write, path); err != nil {
		write.Close()
		return nil, err
	}
	read, err := sql.Open("sqlite3", dsn(path, "deferred"))
	if err != nil {
		write.Close()
		return nil, err
	}
	return &Log{write: write, read: read, chats: map[string]*Chat{}}, nil
}

func dsn(path, txlock string) string {
	u := &url.URL{Scheme: "file", Path: path}
	q := u.Query()
	q.Set("_txlock", txlock)
	q.Set("_journal_mode", "WAL")
	q.Set("_synchronous", "NORMAL")
	u.RawQuery = q.Encode()
	return u.String()
}

func (l *Log) Close() error {
	return errors.Join(l.read.Close(), l.write.Close())
}

// Chat is the handle of one chat's log. Every caller in a process shares it, so a commit wakes every waiter.
func (l *Log) Chat(id string) *Chat {
	l.mu.Lock()
	defer l.mu.Unlock()
	c, ok := l.chats[id]
	if !ok {
		c = &Chat{log: l, id: id, commit: make(chan struct{})}
		l.chats[id] = c
	}
	return c
}

// Holding is the chats whose agent runs agentSession as its own session, or keeps it parked while another harness
// holds the chat.
func (l *Log) Holding(ctx context.Context, agentSession string) ([]string, error) {
	rows, err := l.read.QueryContext(ctx, `SELECT id FROM chat WHERE agent_session = ? UNION SELECT chat FROM harness_session WHERE session = ? ORDER BY 1`, agentSession, agentSession)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var chats []string
	for rows.Next() {
		var id string
		if err := rows.Scan(&id); err != nil {
			return nil, err
		}
		chats = append(chats, id)
	}
	return chats, rows.Err()
}

// Remove deletes a chat's log. The chat's id is not used again.
func (l *Log) Remove(ctx context.Context, chat string) error {
	tx, err := l.write.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	for _, table := range []string{"entry", "input", "outbox", "waiting", "harness_session"} {
		if _, err := tx.ExecContext(ctx, "DELETE FROM "+table+" WHERE chat = ?", chat); err != nil {
			return err
		}
	}
	if _, err := tx.ExecContext(ctx, `DELETE FROM chat WHERE id = ?`, chat); err != nil {
		return err
	}
	if err := tx.Commit(); err != nil {
		return err
	}
	l.mu.Lock()
	removed := l.chats[chat]
	delete(l.chats, chat)
	l.mu.Unlock()
	if removed != nil {
		removed.mu.Lock()
		removed.removed = true
		close(removed.commit)
		removed.commit = make(chan struct{})
		removed.mu.Unlock()
	}
	return nil
}

type Chat struct {
	log *Log
	id  string

	mu       sync.Mutex
	known    bool
	position int64
	commit   chan struct{}
	removed  bool
}

// Head is what a chat's log stands at. AgentSession, AgentConfig, Journal and the outbox and waits are the process
// state of the harness that holds the chat.
type Head struct {
	Position     int64
	AgentSession string
	AgentConfig  string
	Journal      Mark
	OutSeq       int64
	// Harness holds the chat; none while a switch has parked the last one and the next has not taken it.
	Harness harness.ID
	// LeavingFor is the pick a switch waits on, until the harness it names holds the chat.
	LeavingFor *harness.Choice
	// Owed: the holder is owed a catch-up of the entries after this seq, which it has not been told.
	Owed *int64
}

// Mark is how far the owner has read a harness journal.
type Mark struct {
	Host   string
	Offset int64
}

// Batch is what one commit changes.
type Batch struct {
	Entries []Change
	Inputs  []InputChange
	// Journal: the journal position after the lines this batch applies.
	Journal *Mark
	// Out: lines attn now owes the agent. They take the outbox numbers after Head.OutSeq, in order.
	Out []string
	// Passed: the journal shows every outbox line through this number passed to the agent; they leave the outbox.
	Passed int64
	// Waits: calls attn made to the agent and now waits on. Answered: calls the agent answered.
	Waits    []Wait
	Answered []int64
	// AgentSession: the agent's own id for the chat, once the agent gives it.
	AgentSession string
	// AgentConfig: the agent's own settings for the chat, as the JSON of its latest answer that named them.
	AgentConfig string
	// Leaving: the chat waits to switch to this pick. Stays: it switches to none.
	Leaving *harness.Choice
	Stays   bool
	// CaughtUp: the holder was told what it was owed.
	CaughtUp bool
}

type Change interface{ change() }

// Add makes a new entry.
type Add struct {
	ID   string
	Data Data
}

// Append adds text to an assistant's or reasoning's text, or to a call's output.
type Append struct {
	ID   string
	Text string
}

// Set replaces an entry's data with data of the same kind.
type Set struct {
	ID   string
	Data Data
}

func (Add) change()    {}
func (Append) change() {}
func (Set) change()    {}

type InputChange interface{ inputChange() }

// Take stores an input. Taking an input whose ID the chat already has changes nothing. A batch that puts an input's
// prompt in the outbox moves the input to InputSent, so a send that is tried again is refused.
type Take struct{ Input Input }

// Move moves a stored input to InputSent or InputWithdrawn.
type Move struct {
	ID string
	To InputState
}

func (Take) inputChange() {}
func (Move) inputChange() {}

type InputState string

const (
	InputStored    InputState = "stored"
	InputSent      InputState = "sent"
	InputWithdrawn InputState = "withdrawn"
)

// Input is one delivery to the chat, in the order the chat took it.
type Input struct {
	ID     string
	Author Author
	Text   string
	Turn   harness.TurnUse
	State  InputState
	// Ring is the inbox ring the input carries, which goes back to the inbox if the input is withdrawn.
	Ring *protocol.InboxRingRecord
}

// Wait is a call attn made to the agent, named by its JSON-RPC id, and the input it carried, if any.
type Wait struct {
	RPC    int64
	Method string
	Input  string
}

// Line is one line attn owes the agent.
type Line struct {
	Seq  int64
	Text string
}

// Read is what a chat held at one position.
type Read struct {
	Position int64
	Entries  []Entry
}

// ErrConflict marks a batch that contradicts the log; Commit refused it whole.
var ErrConflict = errors.New("chatlog: batch contradicts the log")

// ErrRemoved is what Wait answers once the chat's log is removed.
var ErrRemoved = errors.New("chatlog: the chat's log is removed")

// Commit applies b whole or not at all. It refuses a batch that contradicts the log, such as an entry that exists or
// is missing, or an input that is not stored; the log is then unchanged. A batch that changes nothing returns the
// head as it was.
func (c *Chat) Commit(ctx context.Context, b Batch) (Head, error) {
	tx, err := c.log.write.BeginTx(ctx, nil)
	if err != nil {
		return Head{}, err
	}
	defer tx.Rollback()
	head, err := readHead(ctx, tx, c.id)
	if err != nil {
		return Head{}, err
	}
	w := writer{ctx: ctx, tx: tx, chat: c.id, at: head.Position + 1}
	changed, err := w.apply(&head, b)
	if err != nil {
		return Head{}, err
	}
	if !changed {
		return head, nil
	}
	head.Position = w.at
	leaving, err := pickText(head.LeavingFor)
	if err != nil {
		return Head{}, err
	}
	if _, err := tx.ExecContext(ctx, `INSERT INTO chat (id, position, agent_session, agent_config, journal_host, journal_offset, out_seq, leaving_for, owed)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT (id) DO UPDATE SET position = excluded.position, agent_session = excluded.agent_session,
			agent_config = excluded.agent_config, journal_host = excluded.journal_host, journal_offset = excluded.journal_offset,
			out_seq = excluded.out_seq, leaving_for = excluded.leaving_for, owed = excluded.owed`,
		c.id, head.Position, head.AgentSession, head.AgentConfig, head.Journal.Host, head.Journal.Offset, head.OutSeq, leaving, head.Owed); err != nil {
		return Head{}, err
	}
	if err := tx.Commit(); err != nil {
		return Head{}, err
	}
	c.committed(head.Position)
	return head, nil
}

type writer struct {
	ctx     context.Context
	tx      *sql.Tx
	chat    string
	at      int64
	lastSeq *int64
	touched map[string]Data
}

func (w *writer) apply(head *Head, b Batch) (bool, error) {
	changed := false
	w.touched = map[string]Data{}
	for _, ch := range b.Entries {
		if err := w.entry(ch); err != nil {
			return false, err
		}
		changed = true
	}
	for id, data := range w.touched {
		if err := w.store(id, data); err != nil {
			return false, err
		}
	}
	for _, ch := range b.Inputs {
		did, err := w.input(ch)
		if err != nil {
			return false, err
		}
		changed = changed || did
	}
	if b.Journal != nil && *b.Journal != head.Journal {
		head.Journal = *b.Journal
		changed = true
	}
	for _, line := range b.Out {
		head.OutSeq++
		if _, err := w.tx.ExecContext(w.ctx, `INSERT INTO outbox (chat, seq, line) VALUES (?, ?, ?)`, w.chat, head.OutSeq, line); err != nil {
			return false, err
		}
		changed = true
	}
	if b.Passed > 0 {
		res, err := w.tx.ExecContext(w.ctx, `DELETE FROM outbox WHERE chat = ? AND seq <= ?`, w.chat, b.Passed)
		if err != nil {
			return false, err
		}
		if n, _ := res.RowsAffected(); n > 0 {
			changed = true
		}
	}
	for _, wait := range b.Waits {
		if err := w.one(fmt.Sprintf("call %d is already waited on", wait.RPC),
			`INSERT INTO waiting (chat, rpc_id, method, input) VALUES (?, ?, ?, ?) ON CONFLICT DO NOTHING`,
			w.chat, wait.RPC, wait.Method, wait.Input); err != nil {
			return false, err
		}
		changed = true
	}
	for _, rpc := range b.Answered {
		if err := w.one(fmt.Sprintf("call %d is not waited on", rpc),
			`DELETE FROM waiting WHERE chat = ? AND rpc_id = ?`, w.chat, rpc); err != nil {
			return false, err
		}
		changed = true
	}
	if b.AgentSession != "" && b.AgentSession != head.AgentSession {
		head.AgentSession = b.AgentSession
		changed = true
	}
	if b.AgentConfig != "" && b.AgentConfig != head.AgentConfig {
		head.AgentConfig = b.AgentConfig
		changed = true
	}
	if b.Leaving != nil && (head.LeavingFor == nil || *head.LeavingFor != *b.Leaving) {
		head.LeavingFor = new(*b.Leaving)
		changed = true
	}
	if b.Stays && head.LeavingFor != nil {
		head.LeavingFor = nil
		changed = true
	}
	if b.CaughtUp && head.Owed != nil {
		head.Owed = nil
		changed = true
	}
	return changed, nil
}

func (w *writer) entry(ch Change) error {
	switch ch := ch.(type) {
	case Add:
		seq, err := w.nextSeq()
		if err != nil {
			return err
		}
		data, err := json.Marshal(ch.Data)
		if err != nil {
			return err
		}
		return w.one(fmt.Sprintf("entry %q exists", ch.ID),
			`INSERT INTO entry (chat, seq, id, kind, data, changed) VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT DO NOTHING`,
			w.chat, seq, ch.ID, string(ch.Data.Kind()), string(data), w.at)
	case Append:
		old, err := w.load(ch.ID)
		if err != nil {
			return err
		}
		next, ok := appendText(old, ch.Text)
		if !ok {
			return fmt.Errorf("%w: entry %q is a %s, which has no text to append to", ErrConflict, ch.ID, old.Kind())
		}
		w.touched[ch.ID] = next
		return nil
	case Set:
		old, err := w.load(ch.ID)
		if err != nil {
			return err
		}
		if old.Kind() != ch.Data.Kind() {
			return fmt.Errorf("%w: entry %q is a %s, not a %s", ErrConflict, ch.ID, old.Kind(), ch.Data.Kind())
		}
		w.touched[ch.ID] = ch.Data
		return nil
	}
	return fmt.Errorf("chatlog: unknown change %T", ch)
}

func (w *writer) nextSeq() (int64, error) {
	if w.lastSeq == nil {
		var last int64
		if err := w.tx.QueryRowContext(w.ctx, `SELECT COALESCE(MAX(seq), 0) FROM entry WHERE chat = ?`, w.chat).Scan(&last); err != nil {
			return 0, err
		}
		w.lastSeq = &last
	}
	*w.lastSeq++
	return *w.lastSeq, nil
}

func (w *writer) load(id string) (Data, error) {
	if data, ok := w.touched[id]; ok {
		return data, nil
	}
	var kind string
	var raw []byte
	err := w.tx.QueryRowContext(w.ctx, `SELECT kind, data FROM entry WHERE chat = ? AND id = ?`, w.chat, id).Scan(&kind, &raw)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, fmt.Errorf("%w: no entry %q", ErrConflict, id)
	}
	if err != nil {
		return nil, err
	}
	return decodeData(Kind(kind), raw)
}

func (w *writer) store(id string, data Data) error {
	raw, err := json.Marshal(data)
	if err != nil {
		return err
	}
	_, err = w.tx.ExecContext(w.ctx, `UPDATE entry SET data = ?, changed = ? WHERE chat = ? AND id = ?`, string(raw), w.at, w.chat, id)
	return err
}

func (w *writer) input(ch InputChange) (bool, error) {
	switch ch := ch.(type) {
	case Take:
		in := ch.Input
		turn, err := turnName(in.Turn)
		if err != nil {
			return false, err
		}
		ring, err := ringText(in.Ring)
		if err != nil {
			return false, err
		}
		res, err := w.tx.ExecContext(w.ctx, `INSERT INTO input (chat, id, seq, author_id, author_name, text, turn, state, ring)
			SELECT ?, ?, COALESCE(MAX(seq), 0) + 1, ?, ?, ?, ?, ?, ? FROM input WHERE chat = ?
			ON CONFLICT DO NOTHING`,
			w.chat, in.ID, in.Author.ID, in.Author.Name, in.Text, turn, string(InputStored), ring, w.chat)
		if err != nil {
			return false, err
		}
		n, err := res.RowsAffected()
		return n > 0, err
	case Move:
		if ch.To != InputSent && ch.To != InputWithdrawn {
			return false, fmt.Errorf("chatlog: an input moves to sent or withdrawn, not %q", ch.To)
		}
		return true, w.one(fmt.Sprintf("input %q is not stored", ch.ID),
			`UPDATE input SET state = ? WHERE chat = ? AND id = ? AND state = ?`, string(ch.To), w.chat, ch.ID, string(InputStored))
	}
	return false, fmt.Errorf("chatlog: unknown input change %T", ch)
}

func (w *writer) one(conflict, query string, args ...any) error {
	res, err := w.tx.ExecContext(w.ctx, query, args...)
	if err != nil {
		return err
	}
	n, err := res.RowsAffected()
	if err != nil {
		return err
	}
	if n != 1 {
		return fmt.Errorf("%w: %s", ErrConflict, conflict)
	}
	return nil
}

var turnNames = map[harness.TurnUse]string{harness.Queue: "queue", harness.Steer: "steer", harness.Interrupt: "interrupt"}

func ringText(ring *protocol.InboxRingRecord) (string, error) {
	if ring == nil {
		return "", nil
	}
	b, err := json.Marshal(ring)
	return string(b), err
}

func ringOf(text string) (*protocol.InboxRingRecord, error) {
	if text == "" {
		return nil, nil
	}
	var ring protocol.InboxRingRecord
	if err := json.Unmarshal([]byte(text), &ring); err != nil {
		return nil, fmt.Errorf("chatlog: an input's ring: %w", err)
	}
	return &ring, nil
}

func turnName(t harness.TurnUse) (string, error) {
	name, ok := turnNames[t]
	if !ok {
		return "", fmt.Errorf("chatlog: unknown turn use %d", t)
	}
	return name, nil
}

func turnUse(name string) (harness.TurnUse, error) {
	for t, n := range turnNames {
		if n == name {
			return t, nil
		}
	}
	return 0, fmt.Errorf("chatlog: unknown turn use %q", name)
}

type querier interface {
	QueryRowContext(ctx context.Context, query string, args ...any) *sql.Row
	QueryContext(ctx context.Context, query string, args ...any) (*sql.Rows, error)
}

func readHead(ctx context.Context, q querier, chat string) (Head, error) {
	var h Head
	var holder, leaving string
	var owed sql.NullInt64
	err := q.QueryRowContext(ctx, `SELECT position, agent_session, agent_config, journal_host, journal_offset, out_seq, harness, leaving_for, owed FROM chat WHERE id = ?`, chat).
		Scan(&h.Position, &h.AgentSession, &h.AgentConfig, &h.Journal.Host, &h.Journal.Offset, &h.OutSeq, &holder, &leaving, &owed)
	if errors.Is(err, sql.ErrNoRows) {
		return Head{}, nil
	}
	if err != nil {
		return Head{}, err
	}
	h.Harness = harness.ID(holder)
	if owed.Valid {
		h.Owed = new(owed.Int64)
	}
	if leaving != "" {
		var pick harness.Choice
		if err := json.Unmarshal([]byte(leaving), &pick); err != nil {
			return Head{}, fmt.Errorf("chatlog: the pick chat %s leaves for: %w", chat, err)
		}
		h.LeavingFor = &pick
	}
	return h, nil
}

func pickText(pick *harness.Choice) (string, error) {
	if pick == nil {
		return "", nil
	}
	b, err := json.Marshal(pick)
	return string(b), err
}

func (c *Chat) Head(ctx context.Context) (Head, error) {
	return readHead(ctx, c.log.read, c.id)
}

// Hold makes h the harness that holds the chat. When another harness still holds it, that one is parked in the same
// commit. h takes back the session and settings it had when it last held the chat, and is owed a catch-up of what
// came after; a harness new to a chat another one held is owed all of it, and the first one to hold a chat nothing.
// Hold clears the pick a switch waited on, and answers the journal a harness it parked left, for the caller to stop.
// A chat another harness took from h stays with that harness: Hold answers held false.
func (c *Chat) Hold(ctx context.Context, h harness.ID) (left Mark, held bool, err error) {
	held = true
	err = c.switching(ctx, func(tx *sql.Tx, head Head) (bool, error) {
		if head.Harness == h {
			return false, nil
		}
		if head.TakenFrom(h) {
			held = false
			return false, nil
		}
		if head.Harness != "" {
			left = head.Journal
			if err := c.park(ctx, tx, head); err != nil {
				return false, err
			}
		}
		var parked int
		if err := tx.QueryRowContext(ctx, `SELECT count(*) FROM harness_session WHERE chat = ?`, c.id).Scan(&parked); err != nil {
			return false, err
		}
		var session, config string
		var owed sql.NullInt64
		if parked > 0 {
			owed.Valid = true
			err := tx.QueryRowContext(ctx, `SELECT session, config, seen FROM harness_session WHERE chat = ? AND harness = ?`, c.id, string(h)).Scan(&session, &config, &owed.Int64)
			if err != nil && !errors.Is(err, sql.ErrNoRows) {
				return false, err
			}
		} else {
			session, config = head.AgentSession, head.AgentConfig
		}
		if _, err := tx.ExecContext(ctx, `DELETE FROM harness_session WHERE chat = ? AND harness = ?`, c.id, string(h)); err != nil {
			return false, err
		}
		_, err := tx.ExecContext(ctx, `UPDATE chat SET harness = ?, agent_session = ?, agent_config = ?, leaving_for = '', owed = ? WHERE id = ?`,
			string(h), session, config, owed, c.id)
		return true, err
	})
	return left, held, err
}

// TakenFrom says whether another harness holds the chat, or a switch to another harness waits on it, so the chat is
// not id's to serve.
func (h Head) TakenFrom(id harness.ID) bool {
	if h.LeavingFor != nil {
		return h.Harness != id && h.LeavingFor.Harness != id
	}
	return h.Harness != "" && h.Harness != id
}

// Park parks h's session for the chat once h holds it and a switch waits on another harness: h's session, settings
// and how far it was told are kept until it holds the chat again, and its journal, outbox and waits leave the head.
// It answers the pick h's session is parked for, which it still is when a Park before this one parked it, or nil;
// left is the journal h left, for the caller to remove.
func (c *Chat) Park(ctx context.Context, h harness.ID) (left Mark, to *harness.Choice, err error) {
	err = c.switching(ctx, func(tx *sql.Tx, head Head) (bool, error) {
		if head.LeavingFor == nil || head.LeavingFor.Harness == h {
			return false, nil
		}
		if head.Harness == "" {
			var kept int
			err := tx.QueryRowContext(ctx, `SELECT count(*) FROM harness_session WHERE chat = ? AND harness = ?`, c.id, string(h)).Scan(&kept)
			if kept > 0 {
				to = head.LeavingFor
			}
			return false, err
		}
		if head.Harness != h {
			return false, nil
		}
		left, to = head.Journal, head.LeavingFor
		return true, c.park(ctx, tx, head)
	})
	return left, to, err
}

func (c *Chat) park(ctx context.Context, tx *sql.Tx, head Head) error {
	seen := head.Owed
	if seen == nil {
		seen = new(int64)
		if err := tx.QueryRowContext(ctx, `SELECT coalesce(max(seq), 0) FROM entry WHERE chat = ?`, c.id).Scan(seen); err != nil {
			return err
		}
	}
	if _, err := tx.ExecContext(ctx, `INSERT INTO harness_session (chat, harness, session, config, seen) VALUES (?, ?, ?, ?, ?)
		ON CONFLICT (chat, harness) DO UPDATE SET session = excluded.session, config = excluded.config, seen = excluded.seen`,
		c.id, string(head.Harness), head.AgentSession, head.AgentConfig, *seen); err != nil {
		return err
	}
	for _, table := range []string{"outbox", "waiting"} {
		if _, err := tx.ExecContext(ctx, "DELETE FROM "+table+" WHERE chat = ?", c.id); err != nil {
			return err
		}
	}
	_, err := tx.ExecContext(ctx, `UPDATE chat SET harness = '', agent_session = '', agent_config = '', journal_host = '', journal_offset = 0, owed = NULL WHERE id = ?`, c.id)
	return err
}

// switching runs one commit of a switch: change reads the head and says whether it changed the chat.
func (c *Chat) switching(ctx context.Context, change func(*sql.Tx, Head) (bool, error)) error {
	tx, err := c.log.write.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	head, err := readHead(ctx, tx, c.id)
	if err != nil {
		return err
	}
	if _, err := tx.ExecContext(ctx, `INSERT INTO chat (id, position) VALUES (?, 0) ON CONFLICT DO NOTHING`, c.id); err != nil {
		return err
	}
	changed, err := change(tx, head)
	if err != nil || !changed {
		return err
	}
	position := head.Position + 1
	if _, err := tx.ExecContext(ctx, `UPDATE chat SET position = ? WHERE id = ?`, position, c.id); err != nil {
		return err
	}
	if err := tx.Commit(); err != nil {
		return err
	}
	c.committed(position)
	return nil
}

// Count counts the chat's entries of kinds after seq after and before seq before.
func (c *Chat) Count(ctx context.Context, after, before int64, kinds ...Kind) (int, error) {
	var n int
	err := c.log.read.QueryRowContext(ctx, `SELECT count(*) FROM entry WHERE chat = ? AND seq > ? AND seq < ? AND kind IN (SELECT value FROM json_each(?))`,
		c.id, after, before, kindList(kinds)).Scan(&n)
	return n, err
}

// First reads the first entry of kind after seq after, and says whether the chat has one.
func (c *Chat) First(ctx context.Context, after int64, kind Kind) (Entry, bool, error) {
	read, err := c.readEntries(ctx, `SELECT seq, id, kind, data, changed FROM entry WHERE chat = ? AND seq > ? AND kind = ? ORDER BY seq LIMIT 1`, c.id, after, kind)
	if err != nil || len(read.Entries) == 0 {
		return Entry{}, false, err
	}
	return read.Entries[0], true, nil
}

func kindList(kinds []Kind) string {
	b, _ := json.Marshal(kinds)
	return string(b)
}

// Changed reads the entries that commits after position after added or changed, in entry order.
func (c *Chat) Changed(ctx context.Context, after int64) (Read, error) {
	return c.readEntries(ctx, `SELECT seq, id, kind, data, changed FROM entry WHERE chat = ? AND changed > ? ORDER BY seq`, c.id, after)
}

// Page reads the newest limit entries before seq before, oldest first; before 0 reads from the newest entry.
func (c *Chat) Page(ctx context.Context, before int64, limit int) (Read, error) {
	if before <= 0 {
		before = 1<<63 - 1
	}
	return c.readEntries(ctx, `SELECT * FROM (SELECT seq, id, kind, data, changed FROM entry WHERE chat = ? AND seq < ? ORDER BY seq DESC LIMIT ?) ORDER BY seq`,
		c.id, before, limit)
}

// From reads at most limit entries from seq from on, oldest first.
func (c *Chat) From(ctx context.Context, from int64, limit int) (Read, error) {
	return c.readEntries(ctx, `SELECT seq, id, kind, data, changed FROM entry WHERE chat = ? AND seq >= ? ORDER BY seq LIMIT ?`, c.id, from, limit)
}

// Entry reads the entry id, and says whether the chat has it.
func (c *Chat) Entry(ctx context.Context, id string) (Entry, bool, error) {
	read, err := c.readEntries(ctx, `SELECT seq, id, kind, data, changed FROM entry WHERE chat = ? AND id = ?`, c.id, id)
	if err != nil || len(read.Entries) == 0 {
		return Entry{}, false, err
	}
	return read.Entries[0], true, nil
}

// Marks reads the chat's ends and notices before seq before, oldest first: what its totals are made of, without
// the messages and calls between them.
func (c *Chat) Marks(ctx context.Context, before int64) (Read, error) {
	return c.readEntries(ctx, `SELECT seq, id, kind, data, changed FROM entry WHERE chat = ? AND seq < ? AND kind IN (?, ?) ORDER BY seq`,
		c.id, before, KindEnd, KindNotice)
}

// EndsAfter says whether a run of the chat ended after seq after.
func (c *Chat) EndsAfter(ctx context.Context, after int64) (bool, error) {
	var found int
	err := c.log.read.QueryRowContext(ctx, `SELECT count(*) FROM (SELECT 1 FROM entry WHERE chat = ? AND seq > ? AND kind = ? LIMIT 1)`, c.id, after, KindEnd).Scan(&found)
	return found > 0, err
}

// Backgrounded says whether a call whose id starts with prefix left a background task running when it returned.
func (c *Chat) Backgrounded(ctx context.Context, prefix string) (bool, error) {
	var found int
	err := c.log.read.QueryRowContext(ctx, `SELECT count(*) FROM (SELECT 1 FROM entry WHERE chat = ? AND id >= ? AND id < ? AND kind = ? AND json_extract(data, '$.task') <> '' LIMIT 1)`,
		c.id, prefix, prefix+"\xff", KindCall).Scan(&found)
	return found > 0, err
}

// RunFrom reads the first message or call after seq after and before seq before: where a run open there began.
func (c *Chat) RunFrom(ctx context.Context, after, before int64) (Read, error) {
	return c.readEntries(ctx, `SELECT seq, id, kind, data, changed FROM entry WHERE chat = ? AND seq > ? AND seq < ? AND kind NOT IN (?, ?) ORDER BY seq LIMIT 1`,
		c.id, after, before, KindEnd, KindNotice)
}

func (c *Chat) readEntries(ctx context.Context, query string, args ...any) (Read, error) {
	tx, err := c.log.read.BeginTx(ctx, &sql.TxOptions{ReadOnly: true})
	if err != nil {
		return Read{}, err
	}
	defer tx.Rollback()
	head, err := readHead(ctx, tx, c.id)
	if err != nil {
		return Read{}, err
	}
	rows, err := tx.QueryContext(ctx, query, args...)
	if err != nil {
		return Read{}, err
	}
	defer rows.Close()
	read := Read{Position: head.Position}
	for rows.Next() {
		var e Entry
		var kind string
		var raw []byte
		if err := rows.Scan(&e.Seq, &e.ID, &kind, &raw, &e.Changed); err != nil {
			return Read{}, err
		}
		if e.Data, err = decodeData(Kind(kind), raw); err != nil {
			return Read{}, fmt.Errorf("entry %q: %w", e.ID, err)
		}
		read.Entries = append(read.Entries, e)
	}
	return read, rows.Err()
}

// Stored reads the inputs the chat holds to send, in the order it took them.
func (c *Chat) Stored(ctx context.Context) ([]Input, error) {
	rows, err := c.log.read.QueryContext(ctx, `SELECT id, author_id, author_name, text, turn, state, ring FROM input WHERE chat = ? AND state = ? ORDER BY seq`, c.id, string(InputStored))
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var inputs []Input
	for rows.Next() {
		var in Input
		var turn, state, ring string
		if err := rows.Scan(&in.ID, &in.Author.ID, &in.Author.Name, &in.Text, &turn, &state, &ring); err != nil {
			return nil, err
		}
		if in.Turn, err = turnUse(turn); err != nil {
			return nil, err
		}
		if in.Ring, err = ringOf(ring); err != nil {
			return nil, err
		}
		in.State = InputState(state)
		inputs = append(inputs, in)
	}
	return inputs, rows.Err()
}

// Outbox reads the lines attn still owes the agent, in order.
func (c *Chat) Outbox(ctx context.Context) ([]Line, error) {
	rows, err := c.log.read.QueryContext(ctx, `SELECT seq, line FROM outbox WHERE chat = ? ORDER BY seq`, c.id)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var lines []Line
	for rows.Next() {
		var l Line
		if err := rows.Scan(&l.Seq, &l.Text); err != nil {
			return nil, err
		}
		lines = append(lines, l)
	}
	return lines, rows.Err()
}

// Waiting reads the calls attn waits on, by id.
func (c *Chat) Waiting(ctx context.Context) ([]Wait, error) {
	rows, err := c.log.read.QueryContext(ctx, `SELECT rpc_id, method, input FROM waiting WHERE chat = ? ORDER BY rpc_id`, c.id)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var waits []Wait
	for rows.Next() {
		var w Wait
		if err := rows.Scan(&w.RPC, &w.Method, &w.Input); err != nil {
			return nil, err
		}
		waits = append(waits, w)
	}
	return waits, rows.Err()
}

// Wait returns the chat's position once it is past after, ErrRemoved once the chat's log is removed, or ctx's error.
func (c *Chat) Wait(ctx context.Context, after int64) (int64, error) {
	for {
		c.mu.Lock()
		if c.removed {
			c.mu.Unlock()
			return 0, ErrRemoved
		}
		if !c.known {
			c.mu.Unlock()
			head, err := c.Head(ctx)
			if err != nil {
				return 0, err
			}
			c.committed(head.Position)
			c.mu.Lock()
		}
		position, commit := c.position, c.commit
		c.mu.Unlock()
		if position > after {
			return position, nil
		}
		select {
		case <-commit:
		case <-ctx.Done():
			return 0, ctx.Err()
		}
	}
}

func (c *Chat) committed(position int64) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.known = true
	if position > c.position {
		c.position = position
		close(c.commit)
		c.commit = make(chan struct{})
	}
}
