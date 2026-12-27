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

type Chat struct {
	log *Log
	id  string

	mu       sync.Mutex
	known    bool
	position int64
	commit   chan struct{}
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

func picturesText(pictures []protocol.ChatPicture) (string, error) {
	if len(pictures) == 0 {
		return "", nil
	}
	return jsonText(&pictures)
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

func (h Head) appliedAgentRuns() bool {
	_, agent, _ := strings.Cut(h.Journal.Host, "/")
	return agent != "" && agent == h.Applied.Agent && h.JournalEnded != h.Journal.Host
}

func kindList(kinds []Kind) string {
	b, _ := json.Marshal(kinds)
	return string(b)
}

func (c *Chat) Page(ctx context.Context, before int64, limit int) (Read, error) {
	if before <= 0 {
		before = 1<<63 - 1
	}
	return c.readEntries(ctx, `SELECT * FROM (SELECT seq, id, kind, data, changed FROM entry WHERE chat = ? AND seq < ? ORDER BY seq DESC LIMIT ?) ORDER BY seq`,
		c.id, before, limit)
}

const runStart = `FROM entry WHERE chat = ? AND seq < ? AND kind IN (SELECT value FROM json_each(?))
	AND seq > COALESCE((SELECT seq FROM entry WHERE chat = ? AND seq < ? AND kind = ? ORDER BY seq DESC LIMIT 1), 0) ORDER BY seq LIMIT 1`

func runStartArgs(chat string, before int64) []any {
	return []any{chat, before, kindList(runKinds), chat, before, KindEnd}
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
