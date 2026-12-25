package chatlog

import (
	"bytes"
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"math"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"

	_ "github.com/mattn/go-sqlite3"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
)

// MaxBatchLines bounds one batch of journal lines, so a catch-up never holds the writer long enough to stall another
// chat's stream. 512 lines committed in 3 to 13 ms on oma (NVMe, btrfs) beside 21k to 35k attn.db writes a second,
// under the 21.7 ms between lines of the fastest stream measured (46 a second); 1024 took up to 45 ms (2026-12-08).
const MaxBatchLines = 512

type Log struct {
	write *sql.DB
	read  *sql.DB
	dir   string

	mu    sync.Mutex
	chats map[string]*Chat
}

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
	return &Log{write: write, read: read, dir: filepath.Dir(path), chats: map[string]*Chat{}}, nil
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

func (l *Log) Remove(ctx context.Context, chat string) error {
	tx, err := l.write.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	for _, table := range []string{"entry", "input", "outbox", "waiting", "held", "harness_session"} {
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
	return os.RemoveAll(PicturesDir(l.dir, chat))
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

type Desired struct {
	Harness             harness.ID `json:"harness,omitempty"`
	Model               string     `json:"model,omitempty"`
	Effort              string     `json:"effort,omitempty"`
	InstructionsVersion int        `json:"instructions_version,omitempty"`
	ToolsHash           string     `json:"tools_hash,omitempty"`
	// PermissionMode is the mode the person picked, empty until they pick one. It outlives a switch to a harness
	// without it.
	PermissionMode protocol.ChatPermissionMode `json:"permission_mode,omitempty"`
	// Shows is bot_chat_shows in a bot's own chat, and empty in every other chat.
	Shows string `json:"shows,omitempty"`
}

type Applied struct {
	Agent                 string     `json:"agent,omitempty"`
	Harness               harness.ID `json:"harness,omitempty"`
	Model                 string     `json:"model,omitempty"`
	Effort                string     `json:"effort,omitempty"`
	InstructionsVersion   int        `json:"instructions_version,omitempty"`
	Instructed            bool       `json:"instructed,omitempty"`
	InstructionsInSession bool       `json:"instructions_in_session,omitempty"`
	// InstructionsLoaded is the version that the agent's session was opened with, where the model can still read an
	// earlier one.
	InstructionsLoaded int `json:"instructions_loaded,omitempty"`
	// InstructionsSent says that the prompt of the running turn carried the instructions.
	InstructionsSent bool   `json:"instructions_sent,omitempty"`
	ToolsHash        string `json:"tools_hash,omitempty"`
	DesiredGen       int64  `json:"desired_gen,omitempty"`
	// AgentMode is the agent's own word for the mode attn last put it in.
	AgentMode string `json:"agent_mode,omitempty"`
	// Shows is Desired.Shows as it was when this agent started.
	Shows string `json:"shows,omitempty"`
}

type BackgroundKind string

const (
	BackgroundCommand BackgroundKind = "command"
	BackgroundAgent   BackgroundKind = "agent"
	BackgroundOther   BackgroundKind = "other"
)

// BackgroundTask is work the chat's agent runs beside its turns. Started is in ms since the epoch.
type BackgroundTask struct {
	ID          string         `json:"id"`
	Kind        BackgroundKind `json:"kind"`
	Description string         `json:"description,omitempty"`
	Started     int64          `json:"started,omitempty"`
}

type SettleModel struct {
	ExpectedGen int64
	Harness     harness.ID
	Model       string
	Effort      string
	Notice      *Add
}

type Head struct {
	Position     int64
	AgentSession string
	AgentConfig  string
	Journal      Mark
	JournalEnded string
	OutSeq       int64
	Harness      harness.ID
	LeavingFor   *harness.Choice
	Owed         *int64
	Desired      Desired
	DesiredGen   int64
	Applied      Applied
	StoppedAt    int64
	Background   []BackgroundTask
}

type Mark struct {
	Host   string
	Offset int64
}

type Batch struct {
	Entries            []Change
	Inputs             []InputChange
	Journal            *Mark
	JournalEnded       string
	Out                []string
	Passed             int64
	Waits              []Wait
	Answered           []int64
	AgentSession       string
	ForgetAgentSession bool
	AgentConfig        string
	Leaving            *harness.Choice
	Stays              bool
	CaughtUp           bool
	State              []byte
	Hold               []Hold
	Answers            []Answer
	CancelHolds        bool
	Released           []string
	Desired            *Desired
	DesiredExpectedGen *int64
	Applied            *Applied
	SettleModel        *SettleModel
	StoppedAt          *int64
	Background         *[]BackgroundTask
	// Running commits the batch only while this entry begins the open run, or is the open compaction outside a run.
	Running *int64
}

type Change interface{ change() }

type Add struct {
	ID   string
	Data Data
}

type Append struct {
	ID   string
	Text string
}

type Set struct {
	ID   string
	Data Data
}

type Place struct {
	ID   string
	Card Card
}

// Note puts a notice on the open run, in place of the one of the same event that the run has. It is refused with
// ErrNotRunning when no run is open. NoticeHidden needs a run that attn's input started, and is refused with ErrPersonWrote
// once the person wrote in the run.
type Note struct{ Notice Notice }

func (Add) change()    {}
func (Append) change() {}
func (Set) change()    {}
func (Place) change()  {}
func (Note) change()   {}

type InputChange interface{ inputChange() }

type Take struct{ Input Input }

// Move takes an input to its end state. Prompt is the input whose prompt carried it to the agent, when that is another.
// BotTold is what the agent has been told of its bot after it.
type Move struct {
	ID      string
	To      InputState
	Prompt  string
	BotTold harness.BotTold
}

// MarkUnsent takes back the prompt that input ID began, with every input it carried.
type MarkUnsent struct{ ID string }

type SettleRing struct{ ID string }

func (Take) inputChange()       {}
func (Move) inputChange()       {}
func (MarkUnsent) inputChange() {}
func (SettleRing) inputChange() {}

type InputState string

const (
	InputStored    InputState = "stored"
	InputSent      InputState = "sent"
	InputWithdrawn InputState = "withdrawn"
	InputUnsent    InputState = "unsent"
)

type Input struct {
	ID       string
	Author   Author
	Text     string
	Pictures []protocol.ChatPicture
	Turn     harness.TurnUse
	State    InputState
	Ring     *protocol.InboxRingRecord
	Compact  CompactTrigger
	// From is set on what attn hands the agent, and says where it came from.
	From *protocol.ChatFrom
	// BotInstructions is the version of its bot's instructions up to which the text tells what others changed in them, nil
	// when it tells nothing of them. Once the input is sent it is what its Move said.
	BotInstructions *int
	Ask             string
	// Shown is what the person wrote, when Text says more.
	Shown string
}

type Wait struct {
	RPC    int64
	Method string
	Input  string
}

type Hold struct {
	Call    string
	Request json.RawMessage
	Answer  Answer
}

type Answer struct {
	Call   string
	Choice ApprovalChoice
	Words  string
	Rule   *protocol.ApprovalRule
}

// Line is one line attn owes the agent.
type Line struct {
	Seq  int64
	Text string
}

type Read struct {
	Position         int64
	Entries          []Entry
	Desired          Desired
	Applied          Applied
	AppliedAgentRuns bool
	Background       []BackgroundTask
}

var ErrConflict = errors.New("chatlog: batch contradicts the log")

var ErrNotRunning = errors.New("chatlog: what the batch is for no longer runs")

var ErrPersonWrote = errors.New("chatlog: the person wrote in the open run")

var ErrRemoved = errors.New("chatlog: the chat's log is removed")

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
	desired, err := desiredText(head.Desired)
	if err != nil {
		return Head{}, err
	}
	applied, err := appliedText(head.Applied)
	if err != nil {
		return Head{}, err
	}
	background, err := backgroundText(head.Background)
	if err != nil {
		return Head{}, err
	}
	if _, err := tx.ExecContext(ctx, `INSERT INTO chat (id, position, agent_session, agent_config, journal_host, journal_offset, journal_ended, out_seq, leaving_for, owed, desired, desired_gen, applied, stopped_at, background)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT (id) DO UPDATE SET position = excluded.position, agent_session = excluded.agent_session,
			agent_config = excluded.agent_config, journal_host = excluded.journal_host, journal_offset = excluded.journal_offset,
			journal_ended = excluded.journal_ended, out_seq = excluded.out_seq, leaving_for = excluded.leaving_for, owed = excluded.owed,
			desired = excluded.desired, desired_gen = excluded.desired_gen, applied = excluded.applied, stopped_at = excluded.stopped_at,
			background = excluded.background`,
		c.id, head.Position, head.AgentSession, head.AgentConfig, head.Journal.Host, head.Journal.Offset, head.JournalEnded, head.OutSeq, leaving, head.Owed, desired, head.DesiredGen, applied, head.StoppedAt, background); err != nil {
		return Head{}, err
	}
	if w.state != nil {
		if _, err := tx.ExecContext(ctx, `UPDATE chat SET journal_state = ? WHERE id = ?`, w.state, c.id); err != nil {
			return Head{}, err
		}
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
	state   []byte
}

func (w *writer) apply(head *Head, b Batch) (bool, error) {
	changed := false
	w.touched = map[string]Data{}
	if b.Running != nil {
		if err := w.running(*b.Running); err != nil {
			return false, err
		}
	}
	if b.Desired != nil {
		if b.DesiredExpectedGen != nil && head.DesiredGen != *b.DesiredExpectedGen {
			return false, ErrConflict
		}
		if *b.Desired != head.Desired {
			head.Desired = *b.Desired
			head.DesiredGen++
			changed = true
		}
	}
	var settledGen int64
	var settledHarness harness.ID
	if sm := b.SettleModel; sm != nil && head.LeavingFor == nil && head.DesiredGen == sm.ExpectedGen && (head.Desired.Harness == "" || head.Desired.Harness == sm.Harness) {
		next := head.Desired
		next.Harness = sm.Harness
		next.Model = sm.Model
		next.Effort = sm.Effort
		if next != head.Desired {
			head.Desired = next
			head.DesiredGen++
			settledGen, settledHarness = head.DesiredGen, sm.Harness
			changed = true
		}
		if sm.Notice != nil {
			if err := w.entry(*sm.Notice); err != nil {
				return false, err
			}
			changed = true
		}
	}
	for _, ch := range b.Entries {
		if place, ok := ch.(Place); ok {
			run, err := w.openRun()
			if err != nil {
				return false, err
			}
			place.Card.Run = run
			ch = Add{ID: place.ID, Data: place.Card}
		}
		if add, ok := ch.(Add); ok {
			if end, ok := add.Data.(End); ok {
				var err error
				if end.Outcome, err = w.outcome(end.Outcome); err != nil {
					return false, err
				}
				ch = Add{ID: add.ID, Data: end}
			}
		}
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
		if b.Journal.Host != head.Journal.Host {
			w.state = []byte{}
			head.JournalEnded = ""
		}
		head.Journal = *b.Journal
		changed = true
	}
	if b.JournalEnded != "" && b.JournalEnded != head.JournalEnded {
		head.JournalEnded = b.JournalEnded
		changed = true
	}
	if b.State != nil {
		stored := w.state
		if stored == nil {
			if err := w.tx.QueryRowContext(w.ctx, `SELECT journal_state FROM chat WHERE id = ?`, w.chat).Scan(&stored); err != nil && !errors.Is(err, sql.ErrNoRows) {
				return false, err
			}
		}
		if !bytes.Equal(stored, b.State) {
			w.state = b.State
			changed = true
		}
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
	for _, h := range b.Hold {
		if err := w.one(fmt.Sprintf("call %s is already held", h.Call),
			`INSERT INTO held (chat, call, request) VALUES (?, ?, ?) ON CONFLICT DO NOTHING`, w.chat, h.Call, []byte(h.Request)); err != nil {
			return false, err
		}
		changed = true
	}
	for _, a := range b.Answers {
		rule, err := jsonText(a.Rule)
		if err != nil {
			return false, err
		}
		if err := w.one(fmt.Sprintf("call %s waits on no answer", a.Call),
			`UPDATE held SET choice = ?, words = ?, rule = ? WHERE chat = ? AND call = ? AND choice = ''`, string(a.Choice), a.Words, rule, w.chat, a.Call); err != nil {
			return false, err
		}
		changed = true
	}
	if b.CancelHolds {
		res, err := w.tx.ExecContext(w.ctx, `UPDATE held SET choice = ? WHERE chat = ? AND choice = ''`, string(ChoiceCancelled), w.chat)
		if err != nil {
			return false, err
		}
		if n, _ := res.RowsAffected(); n > 0 {
			changed = true
		}
	}
	for _, call := range b.Released {
		if err := w.one(fmt.Sprintf("call %s is not held", call),
			`DELETE FROM held WHERE chat = ? AND call = ?`, w.chat, call); err != nil {
			return false, err
		}
		changed = true
	}
	if b.ForgetAgentSession && head.AgentSession != "" {
		head.AgentSession = ""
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
	if b.Applied != nil && *b.Applied != head.Applied {
		head.Applied = *b.Applied
		changed = true
	}
	if b.Background != nil && !slices.Equal(*b.Background, head.Background) {
		head.Background = slices.Clone(*b.Background)
		changed = true
	}
	if b.StoppedAt != nil && *b.StoppedAt != head.StoppedAt {
		head.StoppedAt = *b.StoppedAt
		changed = true
	}
	if settledGen != 0 && head.Applied.Harness == settledHarness && (b.Applied != nil || head.Applied.DesiredGen == b.SettleModel.ExpectedGen) {
		head.Applied.DesiredGen = settledGen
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
	case Note:
		return w.note(ch.Notice)
	}
	return fmt.Errorf("chatlog: unknown change %T", ch)
}

func (w *writer) note(notice Notice) error {
	run, err := w.openRun()
	if err != nil {
		return err
	}
	if run == "" {
		return ErrNotRunning
	}
	if notice.Event == NoticeHidden {
		speech, err := speechBefore(w.ctx, w.tx, w.chat, math.MaxInt64, w.touched)
		switch {
		case err != nil:
			return err
		case speech.wrote:
			return ErrPersonWrote
		case !speech.ByAttn():
			return ErrNotRunning
		}
	}
	id := string(notice.Event) + "/" + run
	if _, err := w.load(id); errors.Is(err, ErrConflict) {
		return w.entry(Add{ID: id, Data: notice})
	} else if err != nil {
		return err
	}
	return w.entry(Set{ID: id, Data: notice})
}

func (w *writer) openRun() (string, error) {
	var id string
	err := w.tx.QueryRowContext(w.ctx, `SELECT id `+runStart, runStartArgs(w.chat, math.MaxInt64)...).Scan(&id)
	if errors.Is(err, sql.ErrNoRows) {
		return "", nil
	}
	return id, err
}

// outcome settles how the open run ends: Answered becomes NoReply when attn's input started it and it said nothing to
// the person.
func (w *writer) outcome(outcome Outcome) (Outcome, error) {
	if outcome != Answered {
		return outcome, nil
	}
	speech, err := speechBefore(w.ctx, w.tx, w.chat, math.MaxInt64, w.touched)
	if err != nil {
		return "", err
	}
	if speech.silent() {
		return NoReply, nil
	}
	return outcome, nil
}

// speechBefore is what the run open at before had said by then, with the entries of touched in place of those stored.
// It holds nothing said when a person's message or the agent started the run.
func speechBefore(ctx context.Context, q querier, chat string, before int64, touched map[string]Data) (Speech, error) {
	var speech Speech
	var opener Kind
	err := q.QueryRowContext(ctx, `SELECT kind `+runStart, runStartArgs(chat, before)...).Scan(&opener)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return speech, err
	}
	if err == nil && opener != KindAttn {
		return Speech{begun: true, wrote: opener == KindUser}, nil
	}
	rows, err := q.QueryContext(ctx, `SELECT id, kind, data FROM entry WHERE chat = ? AND seq < ? AND kind IN (?, ?, ?, ?)
		AND seq > COALESCE((SELECT seq FROM entry WHERE chat = ? AND seq < ? AND kind = ? ORDER BY seq DESC LIMIT 1), 0) ORDER BY seq`,
		chat, before, KindNotice, KindAttn, KindUser, KindAssistant, chat, before, KindEnd)
	if err != nil {
		return speech, err
	}
	defer rows.Close()
	for rows.Next() {
		var id, kind string
		var raw []byte
		if err := rows.Scan(&id, &kind, &raw); err != nil {
			return speech, err
		}
		data, changed := touched[id]
		if !changed {
			if data, err = decodeData(Kind(kind), raw); err != nil {
				return speech, err
			}
		}
		speech.Hear(data)
	}
	return speech, rows.Err()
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

func (w *writer) running(entry int64) error {
	var kind string
	var raw []byte
	var open int64
	err := w.tx.QueryRowContext(w.ctx, `SELECT seq `+runStart, runStartArgs(w.chat, math.MaxInt64)...).Scan(&open)
	if err == nil && open == entry {
		return nil
	}
	if err == nil {
		return ErrNotRunning
	}
	if !errors.Is(err, sql.ErrNoRows) {
		return err
	}
	err = w.tx.QueryRowContext(w.ctx, `SELECT kind, data FROM entry WHERE chat = ? AND seq = ?`, w.chat, entry).Scan(&kind, &raw)
	if errors.Is(err, sql.ErrNoRows) {
		return ErrNotRunning
	}
	if err != nil {
		return err
	}
	data, err := decodeData(Kind(kind), raw)
	if err != nil {
		return err
	}
	if notice, ok := data.(Notice); !ok || !notice.Compacting() {
		return ErrNotRunning
	}
	return nil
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
		pictures, err := picturesText(in.Pictures)
		if err != nil {
			return false, err
		}
		from, err := jsonText(in.From)
		if err != nil {
			return false, err
		}
		ringSettled := 0
		if ring == "" {
			ringSettled = 1
		}
		res, err := w.tx.ExecContext(w.ctx, `INSERT INTO input (chat, id, seq, author_id, author_name, text, pictures, turn, state, ring, compact, ring_settled, origin, ask, shown, bot_instructions_version)
			SELECT ?, ?, COALESCE(MAX(seq), 0) + 1, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ? FROM input WHERE chat = ?
			ON CONFLICT DO NOTHING`,
			w.chat, in.ID, in.Author.ID, in.Author.Name, in.Text, pictures, turn, string(InputStored), ring, string(in.Compact), ringSettled, from, in.Ask, in.Shown, in.BotInstructions, w.chat)
		if err != nil {
			return false, err
		}
		n, err := res.RowsAffected()
		return n > 0, err
	case Move:
		if ch.To != InputSent && ch.To != InputWithdrawn && ch.To != InputUnsent {
			return false, fmt.Errorf("chatlog: an input moves to sent, withdrawn or unsent, not %q", ch.To)
		}
		if ch.To == InputSent {
			return true, w.one(fmt.Sprintf("input %q is not stored", ch.ID),
				`UPDATE input SET state = ?, prompt = ?, bot_instructions_version = ?, bot_routines_entry = ?, ring_settled = 1 WHERE chat = ? AND id = ? AND state = ?`, string(ch.To), ch.Prompt, ch.BotTold.Instructions, ch.BotTold.RoutineChanges, w.chat, ch.ID, string(InputStored))
		}
		return true, w.one(fmt.Sprintf("input %q is not stored", ch.ID),
			`UPDATE input SET state = ?, ring_settled = CASE WHEN ring = '' THEN 1 ELSE 0 END WHERE chat = ? AND id = ? AND state = ?`, string(ch.To), w.chat, ch.ID, string(InputStored))
	case MarkUnsent:
		res, err := w.tx.ExecContext(w.ctx, `UPDATE input SET state = ?, ring_settled = CASE WHEN ring = '' THEN 1 ELSE 0 END WHERE chat = ? AND (id = ? OR prompt = ?) AND state = ?`,
			string(InputUnsent), w.chat, ch.ID, ch.ID, string(InputSent))
		if err != nil {
			return false, err
		}
		n, err := res.RowsAffected()
		return n > 0, err
	case SettleRing:
		res, err := w.tx.ExecContext(w.ctx, `UPDATE input SET ring_settled = 1 WHERE chat = ? AND id = ? AND ring_settled = 0`, w.chat, ch.ID)
		if err != nil {
			return false, err
		}
		n, err := res.RowsAffected()
		return n > 0, err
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

func ringText(ring *protocol.InboxRingRecord) (string, error) { return jsonText(ring) }

func ringOf(text string) (*protocol.InboxRingRecord, error) {
	return jsonOf[protocol.InboxRingRecord](text, "an input's ring")
}

func picturesText(pictures []protocol.ChatPicture) (string, error) {
	if len(pictures) == 0 {
		return "", nil
	}
	return jsonText(&pictures)
}

func picturesOf(text string) ([]protocol.ChatPicture, error) {
	pictures, err := jsonOf[[]protocol.ChatPicture](text, "an input's pictures")
	if err != nil || pictures == nil {
		return nil, err
	}
	return *pictures, nil
}

func jsonText[T any](v *T) (string, error) {
	if v == nil {
		return "", nil
	}
	b, err := json.Marshal(v)
	return string(b), err
}

func jsonOf[T any](text, what string) (*T, error) {
	if text == "" {
		return nil, nil
	}
	var v T
	if err := json.Unmarshal([]byte(text), &v); err != nil {
		return nil, fmt.Errorf("chatlog: %s: %w", what, err)
	}
	return &v, nil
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
	var holder, leaving, desired, applied, background string
	var owed sql.NullInt64
	err := q.QueryRowContext(ctx, `SELECT position, agent_session, agent_config, journal_host, journal_offset, journal_ended, out_seq, harness, leaving_for, owed, desired, desired_gen, applied, stopped_at, background FROM chat WHERE id = ?`, chat).
		Scan(&h.Position, &h.AgentSession, &h.AgentConfig, &h.Journal.Host, &h.Journal.Offset, &h.JournalEnded, &h.OutSeq, &holder, &leaving, &owed, &desired, &h.DesiredGen, &applied, &h.StoppedAt, &background)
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
	if d, err := jsonOf[Desired](desired, "a chat's desired config"); err != nil {
		return Head{}, err
	} else if d != nil {
		h.Desired = *d
	}
	if a, err := jsonOf[Applied](applied, "a chat's applied config"); err != nil {
		return Head{}, err
	} else if a != nil {
		h.Applied = *a
	}
	if b, err := jsonOf[[]BackgroundTask](background, "a chat's background tasks"); err != nil {
		return Head{}, err
	} else if b != nil {
		h.Background = *b
	}
	return h, nil
}

func desiredText(d Desired) (string, error) {
	if d == (Desired{}) {
		return "", nil
	}
	return jsonText(&d)
}

func appliedText(a Applied) (string, error) {
	if a == (Applied{}) {
		return "", nil
	}
	return jsonText(&a)
}

func backgroundText(tasks []BackgroundTask) (string, error) {
	if len(tasks) == 0 {
		return "", nil
	}
	return jsonText(&tasks)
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

func (c *Chat) State(ctx context.Context) ([]byte, error) {
	var state []byte
	err := c.log.read.QueryRowContext(ctx, `SELECT journal_state FROM chat WHERE id = ?`, c.id).Scan(&state)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, nil
	}
	return state, err
}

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
		var session, config, applied string
		var owed sql.NullInt64
		if parked > 0 {
			owed.Valid = true
			err := tx.QueryRowContext(ctx, `SELECT session, config, seen, applied FROM harness_session WHERE chat = ? AND harness = ?`, c.id, string(h)).Scan(&session, &config, &owed.Int64, &applied)
			if err != nil && !errors.Is(err, sql.ErrNoRows) {
				return false, err
			}
		} else {
			session, config = head.AgentSession, head.AgentConfig
			var err error
			if applied, err = appliedText(head.Applied); err != nil {
				return false, err
			}
		}
		if _, err := tx.ExecContext(ctx, `DELETE FROM harness_session WHERE chat = ? AND harness = ?`, c.id, string(h)); err != nil {
			return false, err
		}
		_, err := tx.ExecContext(ctx, `UPDATE chat SET harness = ?, agent_session = ?, agent_config = ?, leaving_for = '', owed = ?, applied = ? WHERE id = ?`,
			string(h), session, config, owed, applied, c.id)
		return true, err
	})
	return left, held, err
}

func (h Head) appliedAgentRuns() bool {
	_, agent, _ := strings.Cut(h.Journal.Host, "/")
	return agent != "" && agent == h.Applied.Agent && h.JournalEnded != h.Journal.Host
}

func (h Head) TakenFrom(id harness.ID) bool {
	if h.LeavingFor != nil {
		return h.Harness != id && h.LeavingFor.Harness != id
	}
	return h.Harness != "" && h.Harness != id
}

func (c *Chat) Park(ctx context.Context, h harness.ID) (left Mark, to *harness.Choice, err error) {
	err = c.switching(ctx, func(tx *sql.Tx, head Head) (bool, error) {
		if head.LeavingFor == nil || head.LeavingFor.Harness == h {
			return false, nil
		}
		if head.Harness == "" {
			var parkedByAnother bool
			err := tx.QueryRowContext(ctx, `SELECT count(*) > 0 AND sum(harness = ?) = 0 FROM harness_session WHERE chat = ?`, string(h), c.id).Scan(&parkedByAnother)
			if err == nil && !parkedByAnother {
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
	parkedApplied, err := appliedText(Applied{
		Harness:               head.Harness,
		InstructionsVersion:   head.Applied.InstructionsVersion,
		Instructed:            head.Applied.Instructed,
		InstructionsInSession: head.Applied.InstructionsInSession,
	})
	if err != nil {
		return err
	}
	if _, err := tx.ExecContext(ctx, `INSERT INTO harness_session (chat, harness, session, config, seen, applied) VALUES (?, ?, ?, ?, ?, ?)
		ON CONFLICT (chat, harness) DO UPDATE SET session = excluded.session, config = excluded.config, seen = excluded.seen, applied = excluded.applied`,
		c.id, string(head.Harness), head.AgentSession, head.AgentConfig, *seen, parkedApplied); err != nil {
		return err
	}
	for _, table := range []string{"outbox", "waiting"} {
		if _, err := tx.ExecContext(ctx, "DELETE FROM "+table+" WHERE chat = ?", c.id); err != nil {
			return err
		}
	}
	_, err = tx.ExecContext(ctx, `UPDATE chat SET harness = '', agent_session = '', agent_config = '', journal_host = '', journal_offset = 0, journal_ended = '', journal_state = X'', owed = NULL, applied = '', background = '' WHERE id = ?`, c.id)
	return err
}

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

func (c *Chat) Count(ctx context.Context, after, before int64, kinds ...Kind) (int, error) {
	var n int
	err := c.log.read.QueryRowContext(ctx, `SELECT count(*) FROM entry WHERE chat = ? AND seq > ? AND seq < ? AND kind IN (SELECT value FROM json_each(?))`,
		c.id, after, before, kindList(kinds)).Scan(&n)
	return n, err
}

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

func (c *Chat) Changed(ctx context.Context, after int64) (Read, error) {
	return c.readEntries(ctx, `SELECT seq, id, kind, data, changed FROM entry WHERE chat = ? AND changed > ? ORDER BY seq`, c.id, after)
}

func (c *Chat) Page(ctx context.Context, before int64, limit int) (Read, error) {
	if before <= 0 {
		before = 1<<63 - 1
	}
	return c.readEntries(ctx, `SELECT * FROM (SELECT seq, id, kind, data, changed FROM entry WHERE chat = ? AND seq < ? ORDER BY seq DESC LIMIT ?) ORDER BY seq`,
		c.id, before, limit)
}

func (c *Chat) From(ctx context.Context, from int64, limit int) (Read, error) {
	return c.readEntries(ctx, `SELECT seq, id, kind, data, changed FROM entry WHERE chat = ? AND seq >= ? ORDER BY seq LIMIT ?`, c.id, from, limit)
}

func (c *Chat) Entry(ctx context.Context, id string) (Entry, bool, error) {
	read, err := c.readEntries(ctx, `SELECT seq, id, kind, data, changed FROM entry WHERE chat = ? AND id = ?`, c.id, id)
	if err != nil || len(read.Entries) == 0 {
		return Entry{}, false, err
	}
	return read.Entries[0], true, nil
}

func (c *Chat) EntriesWithPrefix(ctx context.Context, prefix string) (Read, error) {
	if prefix == "" {
		return Read{}, nil
	}
	if upper, ok := prefixUpperBound(prefix); ok {
		return c.readEntries(ctx, `SELECT seq, id, kind, data, changed FROM entry WHERE chat = ? AND id >= ? AND id < ? ORDER BY seq`,
			c.id, prefix, upper)
	}
	return c.readEntries(ctx, `SELECT seq, id, kind, data, changed FROM entry WHERE chat = ? AND id >= ? ORDER BY seq`,
		c.id, prefix)
}

func prefixUpperBound(prefix string) (string, bool) {
	b := []byte(prefix)
	for i := len(b) - 1; i >= 0; i-- {
		if b[i] < 0xff {
			b[i]++
			return string(b[:i+1]), true
		}
	}
	return "", false
}

// Speech is what the open run has said.
func (c *Chat) Speech(ctx context.Context) (Speech, error) {
	return c.SpeechBefore(ctx, math.MaxInt64)
}

func (c *Chat) SpeechBefore(ctx context.Context, before int64) (Speech, error) {
	return speechBefore(ctx, c.log.read, c.id, before, nil)
}

func (c *Chat) Marks(ctx context.Context, before int64) (Read, error) {
	return c.readEntries(ctx, `SELECT seq, id, kind, data, changed FROM entry WHERE chat = ? AND seq < ? AND kind IN (?, ?) ORDER BY seq`,
		c.id, before, KindEnd, KindNotice)
}

// Ends are the ends of the runs that ended after the entry at seq.
func (c *Chat) Ends(ctx context.Context, after int64) (Read, error) {
	return c.readEntries(ctx, `SELECT seq, id, kind, data, changed FROM entry WHERE chat = ? AND seq > ? AND kind = ? ORDER BY seq`, c.id, after, KindEnd)
}

// Newest is past every entry of a chat.
const Newest int64 = math.MaxInt64

// EntryBefore is the newest entry before seq whose id starts with prefix.
func (c *Chat) EntryBefore(ctx context.Context, before int64, prefix string) (Entry, bool, error) {
	read, err := c.readEntries(ctx, `SELECT seq, id, kind, data, changed FROM entry WHERE chat = ? AND seq < ? AND substr(id, 1, ?) = ? ORDER BY seq DESC LIMIT 1`, c.id, before, len(prefix), prefix)
	if err != nil || len(read.Entries) == 0 {
		return Entry{}, false, err
	}
	return read.Entries[0], true, nil
}

// InputsWithPrefix are the inputs whose id starts with prefix, in every state.
func (c *Chat) InputsWithPrefix(ctx context.Context, prefix string) ([]Input, error) {
	upper, bounded := prefixUpperBound(prefix)
	if !bounded {
		return nil, fmt.Errorf("no input id starts with %q", prefix)
	}
	return readInputsWhere(ctx, c.log.read, `chat = ? AND id >= ? AND id < ?`, c.id, prefix, upper)
}

// BotTold is what the chat's agent had been told of its bot with the last prompt it read, nil where no prompt recorded it.
// No prompt after the entry at until counts, such as Head.Owed: a harness that comes back to the chat read none after it.
// One that is new to the chat is told of it from the start, so the chat's first prompt counts.
func (c *Chat) BotTold(ctx context.Context, until *int64) (harness.BotTold, error) {
	last := func(column string) string {
		sent := `(SELECT i.` + column + ` FROM input i JOIN entry e ON e.chat = i.chat AND e.id = ?3 || i.id
			WHERE i.chat = ?1 AND i.state = ?2 AND i.` + column + ` IS NOT NULL`
		return `COALESCE(` + sent + ` AND (?4 IS NULL OR e.seq <= ?4) ORDER BY e.seq DESC LIMIT 1), ` + sent + ` ORDER BY e.seq LIMIT 1))`
	}
	var told harness.BotTold
	err := c.log.read.QueryRowContext(ctx, `SELECT `+last("bot_instructions_version")+`, `+last("bot_routines_entry"),
		c.id, string(InputSent), HandedEntry, until).Scan(&told.Instructions, &told.RoutineChanges)
	return told, err
}

func (c *Chat) EndsAfter(ctx context.Context, after int64) (bool, error) {
	var found int
	err := c.log.read.QueryRowContext(ctx, `SELECT count(*) FROM (SELECT 1 FROM entry WHERE chat = ? AND seq > ? AND kind = ? LIMIT 1)`, c.id, after, KindEnd).Scan(&found)
	return found > 0, err
}

// LastEnd is the end of the newest run that ended, 0 when none has.
func (c *Chat) LastEnd(ctx context.Context) (int64, error) {
	var seq int64
	err := c.log.read.QueryRowContext(ctx, `SELECT COALESCE((SELECT seq FROM entry WHERE chat = ? AND kind = ? ORDER BY seq DESC LIMIT 1), 0)`, c.id, KindEnd).Scan(&seq)
	return seq, err
}

// ShownEndAfter tells whether a run that shows has ended after the entry at seq.
func (c *Chat) ShownEndAfter(ctx context.Context, seq int64) (bool, error) {
	var found int
	err := c.log.read.QueryRowContext(ctx, `SELECT count(*) FROM (SELECT 1 FROM entry WHERE chat = ? AND seq > ? AND kind = ? AND json_extract(data, '$.outcome') != ? LIMIT 1)`, c.id, seq, KindEnd, string(NoReply)).Scan(&found)
	return found > 0, err
}

const runStart = `FROM entry WHERE chat = ? AND seq < ? AND kind IN (SELECT value FROM json_each(?))
	AND seq > COALESCE((SELECT seq FROM entry WHERE chat = ? AND seq < ? AND kind = ? ORDER BY seq DESC LIMIT 1), 0) ORDER BY seq LIMIT 1`

func runStartArgs(chat string, before int64) []any {
	return []any{chat, before, kindList(runKinds), chat, before, KindEnd}
}

func (c *Chat) RunBefore(ctx context.Context, before int64) (Read, error) {
	return c.readEntries(ctx, `SELECT seq, id, kind, data, changed `+runStart, runStartArgs(c.id, before)...)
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
	read := Read{Position: head.Position, Desired: head.Desired, Applied: head.Applied, AppliedAgentRuns: head.appliedAgentRuns(), Background: head.Background}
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

type StepState struct {
	Head    Head
	Stored  []Input
	Waiting []Wait
	Held    []Hold
}

func (c *Chat) ReadStep(ctx context.Context) (StepState, error) {
	tx, err := c.log.read.BeginTx(ctx, &sql.TxOptions{ReadOnly: true})
	if err != nil {
		return StepState{}, err
	}
	defer tx.Rollback()
	head, err := readHead(ctx, tx, c.id)
	if err != nil {
		return StepState{}, err
	}
	stored, err := readInputsWhere(ctx, tx, `chat = ? AND state = ?`, c.id, string(InputStored))
	if err != nil {
		return StepState{}, err
	}
	waiting, err := readWaitingFrom(ctx, tx, c.id)
	if err != nil {
		return StepState{}, err
	}
	held, err := readHeldFrom(ctx, tx, c.id)
	if err != nil {
		return StepState{}, err
	}
	return StepState{Head: head, Stored: stored, Waiting: waiting, Held: held}, nil
}

func (c *Chat) Stored(ctx context.Context) ([]Input, error) {
	return readInputsWhere(ctx, c.log.read, `chat = ? AND state = ?`, c.id, string(InputStored))
}

// CarriedBy names the inputs that went to the agent in the prompt that input ID began.
func (c *Chat) CarriedBy(ctx context.Context, id string) ([]string, error) {
	rows, err := c.log.read.QueryContext(ctx, `SELECT id FROM input WHERE chat = ? AND (id = ? OR prompt = ?) ORDER BY seq`, c.id, id, id)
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

func (c *Chat) UnsettledRings(ctx context.Context) ([]Input, error) {
	return readInputsWhere(ctx, c.log.read, `chat = ? AND ring != '' AND ring_settled = 0 AND state IN (?, ?)`, c.id, string(InputWithdrawn), string(InputUnsent))
}

type queryRunner interface {
	QueryContext(ctx context.Context, query string, args ...any) (*sql.Rows, error)
}

func readInputsWhere(ctx context.Context, q queryRunner, where string, args ...any) ([]Input, error) {
	rows, err := q.QueryContext(ctx, `SELECT id, author_id, author_name, text, pictures, turn, state, ring, compact, origin, ask, shown, bot_instructions_version FROM input WHERE `+where+` ORDER BY seq`, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var inputs []Input
	for rows.Next() {
		var in Input
		var pictures, turn, state, ring, compact, from string
		if err := rows.Scan(&in.ID, &in.Author.ID, &in.Author.Name, &in.Text, &pictures, &turn, &state, &ring, &compact, &from, &in.Ask, &in.Shown, &in.BotInstructions); err != nil {
			return nil, err
		}
		if in.Turn, err = turnUse(turn); err != nil {
			return nil, err
		}
		if in.Ring, err = ringOf(ring); err != nil {
			return nil, err
		}
		if in.Pictures, err = picturesOf(pictures); err != nil {
			return nil, err
		}
		if in.From, err = jsonOf[protocol.ChatFrom](from, "where an input came from"); err != nil {
			return nil, err
		}
		in.State = InputState(state)
		in.Compact = CompactTrigger(compact)
		inputs = append(inputs, in)
	}
	return inputs, rows.Err()
}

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

func (c *Chat) Waiting(ctx context.Context) ([]Wait, error) {
	return readWaitingFrom(ctx, c.log.read, c.id)
}

func readWaitingFrom(ctx context.Context, q queryRunner, chatID string) ([]Wait, error) {
	rows, err := q.QueryContext(ctx, `SELECT rpc_id, method, input FROM waiting WHERE chat = ? ORDER BY rpc_id`, chatID)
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

func (c *Chat) Held(ctx context.Context) ([]Hold, error) {
	return readHeldFrom(ctx, c.log.read, c.id)
}

func readHeldFrom(ctx context.Context, q queryRunner, chatID string) ([]Hold, error) {
	rows, err := q.QueryContext(ctx, `SELECT call, request, choice, words, rule FROM held WHERE chat = ? ORDER BY rowid`, chatID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var held []Hold
	for rows.Next() {
		var h Hold
		var request []byte
		var choice, rule string
		if err := rows.Scan(&h.Call, &request, &choice, &h.Answer.Words, &rule); err != nil {
			return nil, err
		}
		if h.Answer.Rule, err = jsonOf[protocol.ApprovalRule](rule, "a held call's rule"); err != nil {
			return nil, err
		}
		h.Request, h.Answer.Call, h.Answer.Choice = request, h.Call, ApprovalChoice(choice)
		held = append(held, h)
	}
	return held, rows.Err()
}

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
