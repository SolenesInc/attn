package rustvalues

import (
	"context"
	"database/sql"
	"encoding/json"
	"fmt"
	"math"
	"math/rand/v2"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"

	_ "github.com/mattn/go-sqlite3"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/timeline"
)

type dataAsked struct {
	ID   string          `json:"id"`
	Kind chatlog.Kind    `json:"kind"`
	Data json.RawMessage `json:"data"`
}

func dataOf[T chatlog.Data](raw json.RawMessage) chatlog.Data { return read[T](string(raw)) }

func (a dataAsked) data() chatlog.Data {
	return map[chatlog.Kind]func(json.RawMessage) chatlog.Data{
		chatlog.KindUser: dataOf[chatlog.User], chatlog.KindAssistant: dataOf[chatlog.Assistant], chatlog.KindReasoning: dataOf[chatlog.Reasoning], chatlog.KindCall: dataOf[chatlog.Call],
		chatlog.KindNotice: dataOf[chatlog.Notice], chatlog.KindEnd: dataOf[chatlog.End], chatlog.KindCard: dataOf[chatlog.Card], chatlog.KindAttn: dataOf[chatlog.Attn],
	}[a.Kind](a.Data)
}

func anEntry(id string, data chatlog.Data) *dataAsked {
	return &dataAsked{id, data.Kind(), json.RawMessage(jsonOf(data))}
}

type changeAsked struct {
	Add    *dataAsked `json:"add,omitempty"`
	Set    *dataAsked `json:"set,omitempty"`
	Place  *dataAsked `json:"place,omitempty"`
	Note   *dataAsked `json:"note,omitempty"`
	Append *[2]string `json:"append,omitempty"`
}

type inputAsked struct {
	ID           string                    `json:"id"`
	Author       chatlog.Author            `json:"author"`
	Text         string                    `json:"text"`
	Pictures     []protocol.ChatPicture    `json:"pictures,omitempty"`
	Turn         harness.TurnUse           `json:"turn"`
	Ring         *protocol.InboxRingRecord `json:"ring,omitempty"`
	Compact      chatlog.CompactTrigger    `json:"compact"`
	From         *protocol.ChatFrom        `json:"from,omitempty"`
	Instructions *int                      `json:"instructions,omitempty"`
	Ask          string                    `json:"ask"`
	Shown        string                    `json:"shown"`
}

type moveAsked struct {
	ID           string             `json:"id"`
	To           chatlog.InputState `json:"to"`
	Prompt       string             `json:"prompt"`
	Instructions *int               `json:"instructions,omitempty"`
	Routines     *int64             `json:"routines,omitempty"`
}

type inputChangeAsked struct {
	Take   *inputAsked `json:"take,omitempty"`
	Move   *moveAsked  `json:"move,omitempty"`
	Unsent string      `json:"unsent,omitempty"`
	Settle string      `json:"settle,omitempty"`
}

type holdAsked struct {
	Call    string                 `json:"call"`
	Request json.RawMessage        `json:"request,omitempty"`
	Choice  chatlog.ApprovalChoice `json:"choice,omitempty"`
	Words   string                 `json:"words,omitempty"`
	Rule    *protocol.ApprovalRule `json:"rule,omitempty"`
}

type settleAsked struct {
	Gen    int64          `json:"gen"`
	Model  harness.Choice `json:"model"`
	Notice *dataAsked     `json:"notice,omitempty"`
}

type waitAsked struct {
	RPC    int64  `json:"rpc"`
	Method string `json:"method"`
	Input  string `json:"input"`
}

type markAsked struct {
	Host   string `json:"host"`
	Offset int64  `json:"offset"`
}

type batchAsked struct {
	Entries       []changeAsked             `json:"entries,omitempty"`
	Inputs        []inputChangeAsked        `json:"inputs,omitempty"`
	Journal       *markAsked                `json:"journal,omitempty"`
	JournalEnded  string                    `json:"journal_ended,omitempty"`
	Out           []string                  `json:"out,omitempty"`
	Passed        int64                     `json:"passed,omitempty"`
	Waits         []waitAsked               `json:"waits,omitempty"`
	Answered      []int64                   `json:"answered,omitempty"`
	Session       string                    `json:"session,omitempty"`
	ForgetSession bool                      `json:"forget_session,omitempty"`
	Config        string                    `json:"config,omitempty"`
	Leaving       *harness.Choice           `json:"leaving,omitempty"`
	Stays         bool                      `json:"stays,omitempty"`
	CaughtUp      bool                      `json:"caught_up,omitempty"`
	State         *string                   `json:"state,omitempty"`
	Hold          []holdAsked               `json:"hold,omitempty"`
	Answers       []holdAsked               `json:"answers,omitempty"`
	CancelHolds   bool                      `json:"cancel_holds,omitempty"`
	Released      []string                  `json:"released,omitempty"`
	Desired       *chatlog.Desired          `json:"desired,omitempty"`
	ExpectedGen   *int64                    `json:"expected_gen,omitempty"`
	Applied       *chatlog.Applied          `json:"applied,omitempty"`
	Settle        *settleAsked              `json:"settle,omitempty"`
	StoppedAt     *int64                    `json:"stopped_at,omitempty"`
	Background    *[]chatlog.BackgroundTask `json:"background,omitempty"`
	Running       *int64                    `json:"running,omitempty"`
}

func (a batchAsked) batch() chatlog.Batch {
	b := chatlog.Batch{
		JournalEnded: a.JournalEnded, Out: a.Out, Passed: a.Passed, Answered: a.Answered, AgentSession: a.Session, ForgetAgentSession: a.ForgetSession, AgentConfig: a.Config,
		Leaving: a.Leaving, Stays: a.Stays, CaughtUp: a.CaughtUp, CancelHolds: a.CancelHolds, Released: a.Released, Desired: a.Desired, DesiredExpectedGen: a.ExpectedGen,
		Applied: a.Applied, StoppedAt: a.StoppedAt, Background: a.Background, Running: a.Running,
	}
	for _, change := range a.Entries {
		switch {
		case change.Add != nil:
			b.Entries = append(b.Entries, chatlog.Add{ID: change.Add.ID, Data: change.Add.data()})
		case change.Set != nil:
			b.Entries = append(b.Entries, chatlog.Set{ID: change.Set.ID, Data: change.Set.data()})
		case change.Place != nil:
			b.Entries = append(b.Entries, chatlog.Place{ID: change.Place.ID, Card: change.Place.data().(chatlog.Card)})
		case change.Note != nil:
			b.Entries = append(b.Entries, chatlog.Note{Notice: change.Note.data().(chatlog.Notice)})
		default:
			b.Entries = append(b.Entries, chatlog.Append{ID: change.Append[0], Text: change.Append[1]})
		}
	}
	for _, change := range a.Inputs {
		switch {
		case change.Take != nil:
			in := change.Take
			b.Inputs = append(b.Inputs, chatlog.Take{Input: chatlog.Input{ID: in.ID, Author: in.Author, Text: in.Text, Pictures: in.Pictures, Turn: in.Turn, Ring: in.Ring, Compact: in.Compact, From: in.From, BotInstructions: in.Instructions, Ask: in.Ask, Shown: in.Shown}})
		case change.Move != nil:
			to := change.Move
			b.Inputs = append(b.Inputs, chatlog.Move{ID: to.ID, To: to.To, Prompt: to.Prompt, BotTold: harness.BotTold{Instructions: to.Instructions, RoutineChanges: to.Routines}})
		case change.Unsent != "":
			b.Inputs = append(b.Inputs, chatlog.MarkUnsent{ID: change.Unsent})
		default:
			b.Inputs = append(b.Inputs, chatlog.SettleRing{ID: change.Settle})
		}
	}
	if a.Journal != nil {
		b.Journal = &chatlog.Mark{Host: a.Journal.Host, Offset: a.Journal.Offset}
	}
	for _, w := range a.Waits {
		b.Waits = append(b.Waits, chatlog.Wait{RPC: w.RPC, Method: w.Method, Input: w.Input})
	}
	if a.State != nil {
		b.State = []byte(*a.State)
	}
	for _, h := range a.Hold {
		b.Hold = append(b.Hold, chatlog.Hold{Call: h.Call, Request: h.Request})
	}
	for _, h := range a.Answers {
		b.Answers = append(b.Answers, chatlog.Answer{Call: h.Call, Choice: h.Choice, Words: h.Words, Rule: h.Rule})
	}
	if s := a.Settle; s != nil {
		b.SettleModel = &chatlog.SettleModel{ExpectedGen: s.Gen, Harness: s.Model.Harness, Model: s.Model.Model, Effort: s.Model.Effort}
		if s.Notice != nil {
			b.SettleModel.Notice = &chatlog.Add{ID: s.Notice.ID, Data: s.Notice.data()}
		}
	}
	return b
}

type rowsAsked struct {
	From    int64  `json:"from,omitempty"`
	To      int64  `json:"to,omitempty"`
	Limit   int    `json:"limit,omitempty"`
	Work    string `json:"work,omitempty"`
	Waiting bool   `json:"waiting,omitempty"`
}

// chatStep is one thing done to a chat. A pull reads the next load of the screen that has watched the chat from the
// scenario's start, and reopen begins a new screen. Shows is the bot_chat_shows that a screen reads as it opens.
type chatStep struct {
	Commit *batchAsked `json:"commit,omitempty"`
	Hold   string      `json:"hold,omitempty"`
	Park   string      `json:"park,omitempty"`
	Pull   bool        `json:"pull,omitempty"`
	Shows  string      `json:"shows,omitempty"`
	Reopen bool        `json:"reopen,omitempty"`
	Rows   *rowsAsked  `json:"rows,omitempty"`
	Read   *int64      `json:"read,omitempty"`
}

func askChats(t *testing.T, ask func(string, func(string) string, ...string)) {
	scenarios := []string{aSilentRunPastTheWindow(), anAgentHidesItsWordsAndReports(), anAnsweredRunPastTheWindow(), aProgramLeavesTheWindow(), aChatChangesHarness(), aChatThatNeverStartedChangesHarness(), longWords(), rowsChangeBehindANewOne(), compactingAndCommands(), theWorkOfAHeldRunOpens()}
	for seed := range uint64(6) {
		scenarios = append(scenarios, madeUpChat(seed, false))
	}
	for seed := range uint64(6) {
		scenarios = append(scenarios, madeUpChat(seed+100, true))
	}
	ask("chats", func(question string) string { return playChat(t, read[[]chatStep](question)) }, scenarios...)
	ask("chatlog.schema", func(string) string {
		path := filepath.Join(t.TempDir(), "chatlog.db")
		log, err := chatlog.Open(path)
		if err != nil {
			t.Fatal(err)
		}
		defer log.Close()
		return dumped(t, path, "SELECT name || ' ' || sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY name", "SELECT version FROM schema_migrations ORDER BY 1", "PRAGMA journal_mode")
	}, "")
	ask("timeline.compaction_line", func(question string) string {
		event, compaction := two(question)
		return timeline.CompactionLine(chatlog.NoticeEvent(event), read[chatlog.Compaction](compaction))
	}, `compacting|{"trigger":"idle"}`, `compaction_failed|{}`, `compaction_failed|{"message":"m"}`, `compacted|{"trigger":"full","before":999,"after":1000}`, `compacted|{"trigger":"request","before":1250,"after":99950}`,
		`compacted|{"trigger":"return","before":100500,"after":1049999}`, `compacted|{"trigger":"x","before":12345678}`, `compacted|{"after":5}`, `compacted|{"before":99999999,"after":1500000000}`, `compacted|{"before":2000,"after":101500}`, `compacted|{"before":999999,"after":1000000}`)
}

func dumped(t *testing.T, path string, queries ...string) string {
	db, err := sql.Open("sqlite3", path)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	var out []string
	for _, query := range queries {
		rows, err := db.Query(query)
		if err != nil {
			t.Fatal(query, err)
		}
		for rows.Next() {
			var line string
			if err := rows.Scan(&line); err != nil {
				t.Fatal(err)
			}
			out = append(out, line)
		}
		if err := rows.Err(); err != nil {
			t.Fatal(err)
		}
		rows.Close()
	}
	return strings.Join(out, "\n")
}

var chatTables = []string{"chat", "entry", "input", "outbox", "waiting", "held", "harness_session"}

func chatDump(t *testing.T, path string) string {
	var queries []string
	for _, table := range chatTables {
		columns := strings.Split(dumped(t, path, "SELECT name FROM pragma_table_info('"+table+"') ORDER BY cid"), "\n")
		for i, column := range columns {
			columns[i] = "quote(" + column + ")"
		}
		queries = append(queries, "SELECT '"+table+" ' || "+strings.Join(columns, " || ',' || ")+" FROM "+table+" ORDER BY 1")
	}
	return dumped(t, path, queries...)
}

func playChat(t *testing.T, steps []chatStep) string {
	ctx := context.Background()
	path := filepath.Join(t.TempDir(), "chatlog.db")
	log, err := chatlog.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer log.Close()
	chat := log.Chat("c")
	shows := ""
	screen := func() courier.Source {
		return timeline.Source(chat, "c", timeline.Harnesses{
			CompactThreshold: func(id, model string, size int64) int64 { return size - int64(len(id)+len(model)) },
			Permission: func(id string, picked protocol.ChatPermissionMode) *protocol.ChatPermission {
				if id != "claude" {
					return nil
				}
				return &protocol.ChatPermission{Mode: picked, Modes: []protocol.ChatPermissionMode{"accept_edits", "auto"}}
			},
			Shows: func() string { return shows },
		})
	}
	watching := screen()
	var said []string
	say := func(value string, err error) { said = append(said, or(value, err)) }
	for i, step := range steps {
		switch {
		case step.Commit != nil:
			head, err := chat.Commit(ctx, step.Commit.batch())
			say(strconv.FormatInt(head.Position, 10), err)
		case step.Hold != "":
			left, held, err := chat.Hold(ctx, step.Hold)
			say(fmt.Sprintf("%s %d %v", left.Host, left.Offset, held), err)
		case step.Park != "":
			left, to, err := chat.Park(ctx, step.Park)
			say(fmt.Sprintf("%s %d %s", left.Host, left.Offset, jsonOf(to)), err)
		case step.Pull, step.Reopen:
			if step.Reopen {
				watching = screen()
			}
			mark := []chatlog.BackgroundTask{{ID: "pull", Kind: chatlog.BackgroundOther, Started: int64(i + 1)}}
			if _, err := chat.Commit(ctx, chatlog.Batch{Background: &mark}); err != nil {
				t.Fatal(err)
			}
			load, fresh, err := watching(ctx)
			say(fmt.Sprintf("%v %s", fresh, load), err)
		case step.Shows != "":
			shows = step.Shows
			say(shows, nil)
		case step.Rows != nil:
			q := step.Rows
			page, err := timeline.ReadRows(ctx, chat, timeline.Query{From: q.From, To: q.To, Limit: q.Limit, Work: q.Work, Waiting: q.Waiting})
			say(jsonOf(page), err)
		default:
			say(reads(log, chat, *step.Read), nil)
		}
	}
	return strings.Join(said, "\n") + "\n" + chatDump(t, path)
}

func reads(log *chatlog.Log, chat *chatlog.Chat, at int64) string {
	ctx := context.Background()
	var out []string
	say := func(name string, value any, err error) {
		out = append(out, name+" "+or(jsonOf(value), err))
	}
	seqs := func(read chatlog.Read, err error) (any, error) {
		found := []int64{read.Position}
		for _, e := range read.Entries {
			found = append(found, e.Seq)
		}
		return found, err
	}
	one := func(e chatlog.Entry, found bool, err error) (any, error) {
		return []any{found, e.Seq, e.ID, e.Changed}, err
	}
	inputs := func(all []chatlog.Input, err error) (any, error) {
		found := []any{}
		for _, in := range all {
			found = append(found, []any{in.ID, in.Author, in.Text, len(in.Pictures), in.Turn, in.State, in.Ring, in.Compact, in.From, in.BotInstructions, in.Ask, in.Shown})
		}
		return found, err
	}
	told := func(told harness.BotTold, err error) (any, error) {
		return []any{told.Instructions, told.RoutineChanges}, err
	}
	speech := func(s chatlog.Speech, err error) (any, error) {
		return []bool{s.ByAttn(), s.HoldsWords(), s.Waits(), s.Unseen()}, err
	}
	step, err := chat.ReadStep(ctx)
	h := step.Head
	say("head", []any{h.Position, h.AgentSession, h.AgentConfig, h.Journal.Host, h.Journal.Offset, h.JournalEnded, h.OutSeq, h.Harness, h.LeavingFor, h.Owed, h.Desired, h.DesiredGen, h.Applied, h.StoppedAt, append([]chatlog.BackgroundTask{}, h.Background...), h.TakenFrom("claude"), h.TakenFrom("codex")}, err)
	waits, held := []any{}, []any{}
	for _, w := range step.Waiting {
		waits = append(waits, []any{w.RPC, w.Method, w.Input})
	}
	for _, h := range step.Held {
		held = append(held, []any{h.Call, string(h.Request), h.Answer.Call, h.Answer.Choice, h.Answer.Words, h.Answer.Rule})
	}
	say("waiting", waits, nil)
	say("held", held, nil)
	v, err := inputs(step.Stored, nil)
	say("stored", v, err)
	state, err := chat.State(ctx)
	say("state", string(state), err)
	count, err := chat.Count(ctx, at, chatlog.Newest, chatlog.KindCall, chatlog.KindUser)
	say("count", count, err)
	v, err = one(chat.First(ctx, at, chatlog.KindEnd))
	say("first", v, err)
	v, err = seqs(chat.Changed(ctx, at))
	say("changed", v, err)
	v, err = seqs(chat.Page(ctx, at, 3))
	say("page", v, err)
	v, err = seqs(chat.From(ctx, at, 3))
	say("from", v, err)
	v, err = one(chat.Entry(ctx, "u/i1"))
	say("entry", v, err)
	v, err = seqs(chat.EntriesWithPrefix(ctx, "u/"))
	say("prefix", v, err)
	v, err = seqs(chat.EntriesWithPrefix(ctx, ""))
	say("prefix_empty", v, err)
	v, err = speech(chat.Speech(ctx))
	say("speech", v, err)
	v, err = speech(chat.SpeechBefore(ctx, at))
	say("speech_before", v, err)
	v, err = seqs(chat.Marks(ctx, at))
	say("marks", v, err)
	v, err = seqs(chat.Ends(ctx, at))
	say("ends", v, err)
	v, err = one(chat.EntryBefore(ctx, at, "card/"))
	say("entry_before", v, err)
	v, err = inputs(chat.InputsWithPrefix(ctx, "i"))
	say("inputs", v, err)
	v, err = inputs(chat.InputsWithPrefix(ctx, ""))
	say("inputs_empty", v, err)
	v, err = told(chat.BotTold(ctx, nil))
	say("told", v, err)
	v, err = told(chat.BotTold(ctx, &at))
	say("told_until", v, err)
	after, err := chat.EndsAfter(ctx, at)
	say("ends_after", after, err)
	last, err := chat.LastEnd(ctx)
	say("last_end", last, err)
	after, err = chat.ShownEndAfter(ctx, at)
	say("shown_end_after", after, err)
	run, err := chat.RunBefore(ctx, at)
	began := []int64{}
	for _, e := range run.Entries {
		began = append(began, e.Seq)
	}
	say("run_before", began, err)
	carried, err := chat.CarriedBy(ctx, "i1")
	say("carried", append([]string{}, carried...), err)
	v, err = inputs(chat.UnsettledRings(ctx))
	say("unsettled", v, err)
	lines, err := chat.Outbox(ctx)
	owed := []any{}
	for _, line := range lines {
		owed = append(owed, []any{line.Seq, line.Text})
	}
	say("outbox", owed, err)
	v, err = one(chat.LastSaid(ctx, func(key string) bool { return key == "speaks" }))
	say("last_said", v, err)
	holding, err := log.Holding(ctx, "s1")
	say("holding", append([]string{}, holding...), err)
	return strings.Join(out, "\n")
}

var (
	ana  = chatlog.Author{ID: "person:p-1", Name: "Ana"}
	lead = protocol.ChatFrom{Kind: protocol.ChatFromKindSession, ID: protocol.Ptr("s1"), Name: "Lead", Session: protocol.Ptr(protocol.SessionID("s1"))}
)

func commits(changes ...changeAsked) chatStep { return chatStep{Commit: &batchAsked{Entries: changes}} }

func adds(id string, data chatlog.Data) changeAsked { return changeAsked{Add: anEntry(id, data)} }

func notes(event chatlog.NoticeEvent, text string, at int64) changeAsked {
	return changeAsked{Note: anEntry("", chatlog.Notice{Event: event, Text: text, At: at})}
}

func readsAt(at int64) chatStep { return chatStep{Read: &at} }

func aCall(tool chatlog.ToolKind, subject string, status chatlog.CallStatus, started int64) chatlog.Call {
	return chatlog.Call{Tool: tool, Name: string(tool), Subject: subject, Status: status, Started: started}
}

func aSilentRunPastTheWindow() string {
	pull := chatStep{Pull: true}
	steps := []chatStep{
		commits(adds("u1", chatlog.User{Input: "u1", Author: ana, Text: "hello", At: 1}), adds("a1", chatlog.Assistant{Text: "hi"}), adds("e1", chatlog.End{Outcome: chatlog.Answered, At: 2})), pull,
		commits(adds("n1", chatlog.Attn{Input: "n1", From: lead, Text: "check the build", Held: true, At: 3})), pull,
	}
	for i := range timeline.WindowMax + 2 {
		steps = append(steps, commits(adds(fmt.Sprint("c", i), aCall(chatlog.ToolRead, "go.mod", chatlog.CallRunning, int64(4+i)))))
	}
	return jsonOf(append(steps, pull, chatStep{Reopen: true}, chatStep{Rows: &rowsAsked{}}, commits(adds("a2", chatlog.Assistant{Text: "It"})), pull, commits(changeAsked{Append: &[2]string{"a2", " is red"}}), pull, chatStep{Reopen: true},
		commits(adds("e2", chatlog.End{Outcome: chatlog.Answered, At: 200})), pull, chatStep{Rows: &rowsAsked{From: 1}}, chatStep{Rows: &rowsAsked{To: 50, Limit: 3}}))
}

func anAgentHidesItsWordsAndReports() string {
	pull, all := chatStep{Pull: true}, chatStep{Rows: &rowsAsked{From: 1}}
	attn := func(id string, held bool) changeAsked {
		return adds(id, chatlog.Attn{Input: id, From: lead, Text: "You have mail.", Held: held, At: 1})
	}
	wrote := func(id string) changeAsked {
		return adds(id, chatlog.User{Input: id, Author: ana, Text: "hello", At: 1})
	}
	said := func(id string) changeAsked { return adds(id, chatlog.Assistant{Text: "Nothing for you.", At: 2}) }
	ended := func(id string) changeAsked { return adds(id, chatlog.End{Outcome: chatlog.Answered, At: 9}) }
	hides := commits(notes(chatlog.NoticeHidden, "", 3))
	card := changeAsked{Place: anEntry("card/speaks", chatlog.Card{Module: "notes", Screen: "s", Text: "Pinned", At: 4})}
	return jsonOf([]chatStep{
		hides, commits(notes(chatlog.NoticeReported, "too early", 1)),
		commits(attn("n1", true)), pull, readsAt(9), commits(said("a1")), pull, readsAt(9), hides, commits(card), pull, readsAt(9), hides, {Reopen: true}, commits(ended("e1")), pull, all, readsAt(99), hides,
		commits(attn("n2", false)), pull, readsAt(99), commits(said("a2")), pull, commits(notes(chatlog.NoticeReported, "The build is red.", 5)), commits(notes(chatlog.NoticeReported, "The build is green.", 6)), pull, commits(ended("e2")), pull, all,
		commits(attn("n3", true)), commits(said("a3")), hides, commits(wrote("u3")), hides, pull, readsAt(99), commits(ended("e3")), pull, all,
		commits(wrote("u4")), hides, commits(said("a4"), ended("e4")), pull, all, readsAt(99),
		commits(adds("m5", chatlog.Notice{Event: chatlog.NoticeContinued, At: 7}), said("a5")), hides, pull,
	})
}

func anAnsweredRunPastTheWindow() string {
	steps := []chatStep{commits(adds("u1", chatlog.User{Input: "u1", Author: ana, Text: "think", At: 1000}), adds("a3", chatlog.Assistant{Text: "Halfway.", At: 1200}), adds("e5", chatlog.End{Outcome: chatlog.Answered, At: 3500, Usage: &chatlog.Usage{Input: 5, Output: 1}})),
		{Pull: true}, commits(changeAsked{Place: anEntry("card/k", chatlog.Card{Module: "notes", Screen: "pinned", Subject: json.RawMessage(`{"b": 1, "a": "<"}`), Text: "Pinned", At: 4500})}),
		commits(adds("u7", chatlog.User{Input: "u7", Author: ana, Text: "now build it", At: 5000})), {Pull: true}}
	for i := range timeline.WindowMax + 2 {
		steps = append(steps, commits(adds(fmt.Sprint("c", i), aCall(chatlog.ToolExecute, "make", chatlog.CallDone, 5001))))
		if i%20 == 0 {
			steps = append(steps, chatStep{Pull: true})
		}
	}
	return jsonOf(append(steps, commits(adds("e", chatlog.End{Outcome: chatlog.Answered, At: 9000})), chatStep{Pull: true}, chatStep{Reopen: true}, chatStep{Rows: &rowsAsked{To: 108, Limit: 1000}}, chatStep{Rows: &rowsAsked{From: 106, To: 108}}, readsAt(60)))
}

func aProgramLeavesTheWindow() string {
	steps := []chatStep{commits(adds("u1", chatlog.User{Input: "u1", Author: ana, Text: "look", At: 1000}), adds("c2", aCall(chatlog.ToolExecute, "a program", chatlog.CallRunning, 1100)))}
	var held []changeAsked
	for i := range timeline.WindowMin {
		call := aCall(chatlog.ToolRead, "", chatlog.CallDone, 1200)
		call.Parent = "c2"
		held = append(held, adds(fmt.Sprint("r", i), call))
	}
	push := aCall(chatlog.ToolExecute, "git push", chatlog.CallRunning, 1300)
	push.Parent, push.Approval = "c2", &chatlog.Approval{State: chatlog.ApprovalWaiting}
	steps = append(steps, commits(held...), chatStep{Commit: &batchAsked{Entries: []changeAsked{adds("push", push)}, Hold: []holdAsked{{Call: "push", Request: json.RawMessage("{}")}}}}, chatStep{Pull: true}, chatStep{Rows: &rowsAsked{Waiting: true}}, chatStep{Rows: &rowsAsked{From: 2, Work: "c2"}})
	push.Approval = &chatlog.Approval{State: chatlog.ApprovalAllowed, Choice: chatlog.ChoiceNow}
	return jsonOf(append(steps, chatStep{Commit: &batchAsked{Entries: []changeAsked{{Set: anEntry("push", push)}}, Answers: []holdAsked{{Call: "push", Choice: chatlog.ChoiceNow}}}}, chatStep{Pull: true}, chatStep{Rows: &rowsAsked{Waiting: true}}))
}

func leaves(id harness.ID) chatStep {
	return chatStep{Commit: &batchAsked{Leaving: &harness.Choice{Harness: id, Model: "m", Effort: "high"}}}
}

func aChatThatNeverStartedChangesHarness() string {
	return jsonOf([]chatStep{leaves("codex"), {Park: "claude"}, {Park: "codex"}, readsAt(0), {Hold: "codex"}, readsAt(0), leaves("claude"), {Park: "codex"}, {Park: "claude"}, {Park: "opencode"}, readsAt(0)})
}

func aChatChangesHarness() string {
	gen, late := int64(1), int64(0)
	notice := anEntry("m1", chatlog.Notice{Event: chatlog.NoticeModel, Model: &chatlog.Model{Harness: "codex", ID: "g"}, At: 5})
	return jsonOf([]chatStep{
		{Hold: "claude"}, {Hold: "claude"}, {Hold: "codex"}, {Park: "claude"},
		{Commit: &batchAsked{Session: "s1", Config: "cfg", State: protocol.Ptr("rev 1"), Journal: &markAsked{"h1/a", 40}, Desired: &chatlog.Desired{Harness: "claude", Model: "opus"}, Applied: &chatlog.Applied{Agent: "a", Harness: "claude", Model: "opus", DesiredGen: 1}}},
		readsAt(0), leaves("codex"), {Hold: "codex"}, {Park: "codex"}, {Park: "claude"}, readsAt(0), {Park: "claude"}, {Hold: "opencode"}, {Hold: "codex"}, readsAt(0),
		{Commit: &batchAsked{Session: "s2"}}, leaves("claude"), {Commit: &batchAsked{Stays: true}}, {Park: "codex"}, leaves("claude"), {Park: "codex"}, {Hold: "claude"}, readsAt(0), {Commit: &batchAsked{CaughtUp: true}}, readsAt(0),
		{Commit: &batchAsked{Settle: &settleAsked{Gen: 1, Model: harness.Choice{Harness: "claude", Model: "haiku"}, Notice: notice}}}, readsAt(0),
		{Commit: &batchAsked{Settle: &settleAsked{Gen: 1, Model: harness.Choice{Harness: "claude", Model: "sonnet"}}}}, {Commit: &batchAsked{Desired: &chatlog.Desired{Harness: "codex"}, ExpectedGen: &late}},
		{Commit: &batchAsked{Desired: &chatlog.Desired{Harness: "codex", PermissionMode: "auto"}, ExpectedGen: protocol.Ptr(int64(2))}}, {Commit: &batchAsked{Settle: &settleAsked{Gen: 3, Model: harness.Choice{Harness: "claude", Model: "haiku"}}}}, readsAt(gen),
		{Commit: &batchAsked{ForgetSession: true, Running: &gen}}, {Commit: &batchAsked{ForgetSession: true}}, {Commit: &batchAsked{}}, readsAt(0),
	})
}

func longWords() string {
	lines := func(count int, line string) string {
		var out []string
		for i := range count {
			out = append(out, strings.ReplaceAll(line, "N", strconv.Itoa(i)))
		}
		return strings.Join(out, "\n")
	}
	calls := []chatlog.Call{
		{Tool: chatlog.ToolExecute, Name: "Bash", Title: "Count", Subject: "seq 2000", Status: chatlog.CallDone, Output: chatlog.Output{Text: lines(2000, "line N") + "\r\n\n"}, Started: 2, Ended: 5},
		{Tool: chatlog.ToolExecute, Name: "Bash", Subject: "x", Status: chatlog.CallFailed, Output: chatlog.Output{Text: strings.Repeat("é", 3000)}, Started: 5, Ended: 4},
		{Tool: chatlog.ToolRead, Name: "Read", Subject: strings.Repeat("ü", 241), Title: "a\nb", Status: chatlog.CallDone, Output: chatlog.Output{Text: "x" + strings.Repeat("é", 600), FirstLine: 7}, Started: 1},
		{Tool: chatlog.ToolSearch, Name: "Grep", Subject: strings.Repeat("ü", 240), Status: chatlog.CallFailed, Output: chatlog.Output{Text: strings.Repeat("ab", 1500), Truncated: true}},
		{Tool: chatlog.ToolEdit, Name: "Edit", Subject: "a.go", Status: chatlog.CallDone, Diff: &chatlog.Diff{Added: 300, Patch: lines(300, "+N")}, Output: chatlog.Output{Text: "wrote it"}, Started: 6},
		{Tool: chatlog.ToolEdit, Name: "Edit", Subject: "a.go", Status: chatlog.CallRunning, Diff: &chatlog.Diff{Removed: 1, Patch: lines(200, "-N"), Truncated: true}, Output: chatlog.Output{Text: "writes"}, Started: 6},
		{Tool: chatlog.ToolExecute, Name: "Bash", Subject: "cat <<'E'\nhello\nE", Status: chatlog.CallRunning, Started: 9, Input: json.RawMessage(`{"z": [1, 2.50],"a":"<` + "\xe2\x80\xa8" + `>"}`), Server: "s", Paths: []string{"/a"}},
		{Tool: chatlog.ToolExecute, Name: "Bash", Subject: strings.Repeat("é", 2050), Status: chatlog.CallRunning, Started: 9},
		{Tool: "newer", Name: "New", Status: "odd", Output: chatlog.Output{Text: strings.Repeat("n", 5000)}},
	}
	steps := []chatStep{commits(adds("u1", chatlog.User{Input: "u1", Author: ana, Text: "words the agent read", Shown: "words", Ask: "a-1", At: 1, Pictures: []protocol.ChatPicture{{ID: "p", MediaType: "image/png", Width: 3, Height: 4}}})), {Pull: true}}
	for i, call := range calls {
		steps = append(steps, commits(adds(fmt.Sprint("c", i), call)))
	}
	return jsonOf(append(steps, chatStep{Pull: true}, commits(adds("a", chatlog.Assistant{Text: "Done & <dusted>\xe2\x80\xa8\x01"})), chatStep{Pull: true}, commits(adds("e", chatlog.End{Outcome: chatlog.CutShort, Calls: []string{"c6"}, At: 50})), chatStep{Pull: true}, chatStep{Rows: &rowsAsked{From: 2, To: 10, Work: "w2"}}))
}

func theWorkOfAHeldRunOpens() string {
	return jsonOf([]chatStep{
		commits(adds("m1", chatlog.Notice{Event: chatlog.NoticeContinued, ByAttn: true, At: 1}), adds("u/i1", chatlog.Attn{Input: "i1", From: lead, Text: "You have mail.", Held: true, At: 2}),
			adds("c1", aCall(chatlog.ToolRead, "a.go", chatlog.CallDone, 3)), adds("a1", chatlog.Assistant{Text: "Nothing for you.", At: 4}), adds("c2", aCall(chatlog.ToolRead, "b.go", chatlog.CallDone, 5)),
			adds("u/i2", chatlog.Attn{Input: "i2", From: lead, Text: "More mail.", At: 6})),
		{Pull: true}, {Rows: &rowsAsked{}}, {Rows: &rowsAsked{From: 3, To: 5, Work: "w3"}},
	})
}

func compactingAndCommands() string {
	compacting := func(c chatlog.Compaction) chatlog.Notice {
		return chatlog.Notice{Event: chatlog.NoticeCompacting, Compaction: &c, At: 3}
	}
	commands := func(id string, of harness.ID, items ...chatlog.SlashCommand) changeAsked {
		return adds(id, chatlog.Notice{Event: chatlog.NoticeCommands, Commands: &chatlog.SlashCommands{Harness: string(of), Items: items}, At: 1})
	}
	compact := chatlog.SlashCommand{Name: "compact", Kind: protocol.ChatSlashCommandKindCommand, Description: "Summarize", Hint: "<instructions>"}
	on := func(of harness.ID, changes ...changeAsked) chatStep {
		step := commits(changes...)
		step.Commit.Desired = &chatlog.Desired{Harness: of, Model: "m"}
		return step
	}
	pull := chatStep{Pull: true}
	done := chatlog.Notice{Event: chatlog.NoticeCompacted, Compaction: &chatlog.Compaction{Trigger: "full", Before: 900, After: 100}, At: 9}
	return jsonOf([]chatStep{
		on("claude", commands("k1", "claude", compact, chatlog.SlashCommand{Name: "clear"})), pull,
		commits(adds("n1", compacting(chatlog.Compaction{Trigger: "full"}))), pull, {Reopen: true},
		commits(changeAsked{Set: anEntry("n1", done)}), pull,
		commits(adds("u1", chatlog.User{Input: "u1", Author: ana, Text: "go", At: 10}), adds("n2", compacting(chatlog.Compaction{Trigger: "asked"}))), pull,
		commits(adds("e1", chatlog.End{Outcome: chatlog.Answered, At: 12})), pull, {Reopen: true},
		on("codex", commands("k2", "claude", compact)), pull,
		commits(commands("k3", "codex", chatlog.SlashCommand{Name: "review"})), pull,
		commits(commands("k4", "codex")), pull, {Reopen: true},
		{Rows: &rowsAsked{To: math.MaxInt64}},
	})
}

func rowsChangeBehindANewOne() string {
	done := func(id string) changeAsked {
		return changeAsked{Set: anEntry(id, aCall(chatlog.ToolRead, "a.go", chatlog.CallDone, 2))}
	}
	running := func(id string) changeAsked { return adds(id, aCall(chatlog.ToolRead, "a.go", chatlog.CallRunning, 2)) }
	return jsonOf([]chatStep{
		commits(adds("u1", chatlog.User{Input: "u1", Author: ana, Text: "go", At: 1}), adds("a1", chatlog.Assistant{}), running("c1"), running("c2")), {Pull: true},
		commits(changeAsked{Append: &[2]string{"a1", "On it."}}, done("c1"), done("c2")), {Pull: true},
	})
}

// madeUpChat is a chat in which anything follows anything, some of it wrong. A bot's chat also has what bot_chat_shows
// changes.
func madeUpChat(seed uint64, bots bool) string {
	r := rand.New(rand.NewPCG(seed, 9))
	one := func(in int) bool { return r.IntN(in) == 0 }
	of := func(texts ...string) string { return texts[r.IntN(len(texts))] }
	shows := func() string {
		if !bots {
			return ""
		}
		return of("last", "last", "sent", "sent", "all", "")
	}
	at := int64(1_795_989_762_000)
	now := func() int64 { at += int64(r.IntN(900)); return at }
	made := 0
	next := func(prefix string) string { made++; return prefix + strconv.Itoa(made) }
	var texts, open, ids []string
	calls := map[string]chatlog.Call{}
	approval := func() *chatlog.Approval {
		a := &chatlog.Approval{State: chatlog.ApprovalWaiting, Tool: of("", "Bash"), Reason: of("", "network")}
		if one(2) {
			a.Commands = [][]string{{"git", "git push"}, {"rm"}}
			a.Choices = [][]int{{0, 1}, {0}}
			a.Pick = r.IntN(2)
		}
		return a
	}
	newCall := func() (string, chatlog.Call) {
		tool := []chatlog.ToolKind{chatlog.ToolRead, chatlog.ToolEdit, chatlog.ToolExecute, chatlog.ToolSearch, chatlog.ToolAgent, chatlog.ToolPlan, chatlog.ToolOther}[r.IntN(7)]
		call := aCall(tool, of("a.go", "b.go", "make test", "", "cat <<E\nx\nE"), chatlog.CallRunning, now())
		call.Title = of("", "Read it", "a.go")
		if len(open) > 0 && one(3) {
			call.Parent = open[r.IntN(len(open))]
		}
		return next("c"), call
	}
	entry := func() []changeAsked {
		switch r.IntN(16) {
		case 0, 1:
			id := next("u/i")
			ids = append(ids, id)
			return []changeAsked{adds(id, chatlog.User{Input: id, Author: []chatlog.Author{ana, {}}[r.IntN(2)], Text: of("hi", "go on", ""), Shown: of("", "", "shown"), At: now()})}
		case 2, 3:
			id := next("n")
			return []changeAsked{adds(id, chatlog.Attn{Input: id, From: lead, Text: "You have mail.", Held: one(2), At: now()})}
		case 4, 5, 6:
			id := next("a")
			texts, ids = append(texts, id), append(ids, id)
			return []changeAsked{adds(id, chatlog.Assistant{Text: of("", " \n", "Working on it.", "Nothing for you.", "[[STATE: idle]]", "é"), Sent: bots && one(4), At: now()})}
		case 7:
			id := next("r")
			texts = append(texts, id)
			return []changeAsked{adds(id, chatlog.Reasoning{Text: of("", "Let me look", "hm"), At: now()})}
		case 8, 9, 10:
			id, call := newCall()
			open, texts = append(open, id), append(texts, id)
			calls[id] = call
			return []changeAsked{adds(id, call)}
		case 11:
			if len(open) == 0 {
				return nil
			}
			i := r.IntN(len(open))
			id := open[i]
			call := calls[id]
			open = slices.Delete(open, i, i+1)
			call.Status = []chatlog.CallStatus{chatlog.CallDone, chatlog.CallFailed, chatlog.CallInterrupted}[r.IntN(3)]
			call.Ended = now()
			call.Output = chatlog.Output{Text: of("", "ok\n", "line\r\nline"), Truncated: one(4)}
			if call.Tool == chatlog.ToolEdit {
				call.Diff = &chatlog.Diff{Added: 1, Removed: 2, Patch: "-a\n+b"}
			}
			calls[id] = call
			return []changeAsked{{Set: anEntry(id, call)}}
		case 12:
			if len(texts) == 0 {
				return nil
			}
			return []changeAsked{{Append: &[2]string{texts[len(texts)-1-r.IntN(min(2, len(texts)))], of(" more", "é", "", "\n")}}}
		case 13:
			end := chatlog.End{Outcome: []chatlog.Outcome{chatlog.Answered, chatlog.Answered, chatlog.Answered, chatlog.Interrupted, chatlog.Failed, chatlog.CutShort}[r.IntN(6)], At: now(), Harness: of("", "claude"), Model: of("", "opus"), Shows: shows()}
			if one(2) {
				end.Usage = &chatlog.Usage{Input: int64(r.IntN(500)), Output: 10, CachedRead: 3}
				end.Context = &chatlog.Context{Used: int64(r.IntN(900)), Size: int64(r.IntN(2) * 1000)}
				end.Cost = &chatlog.Cost{Amount: []float64{0.125, 1e-7, 3}[r.IntN(3)], Currency: "USD"}
			}
			if one(6) {
				end.Message, end.Reason, end.NotStarted = "could not run", chatlog.ReasonRateLimited, one(2)
				end.RateLimit = &chatlog.RateLimit{Name: of("", "5-hour"), ResetsAt: at + 5}
			}
			open = nil
			return []changeAsked{adds(next("e"), end)}
		case 14:
			id := of("card/", "card/speaks") + strconv.Itoa(made)
			if one(3) {
				id = "card/speaks"
			}
			made++
			card := chatlog.Card{Module: "notes", Screen: "s", Text: "Pinned", At: now()}
			if bots {
				card.Run, card.ByAgent = of("", "run"), one(2)
			}
			return []changeAsked{{Place: anEntry(id, card)}}
		}
		if one(3) {
			return []changeAsked{notes([]chatlog.NoticeEvent{chatlog.NoticeHidden, chatlog.NoticeReported}[r.IntN(2)], "All green.", now())}
		}
		n := chatlog.Notice{Event: []chatlog.NoticeEvent{chatlog.NoticeInterrupted, chatlog.NoticeContinued, chatlog.NoticeInfo, chatlog.NoticeReset, chatlog.NoticeModel, chatlog.NoticeCompacting, chatlog.NoticeCompacted, chatlog.NoticeCommands, chatlog.NoticeInstructions}[r.IntN(9)], At: now(), Text: of("", "", "words")}
		if one(2) {
			n.Author = &ana
		}
		switch n.Event {
		case chatlog.NoticeContinued:
			n.ByAttn = one(2)
		case chatlog.NoticeInterrupted:
			n.RequestID = of("", "r1")
			n.Withdrawn = []chatlog.Withdrawn{{Input: "i1", Author: ana, Text: "never mind"}}
		case chatlog.NoticeModel:
			n.Model = &chatlog.Model{Harness: "claude", ID: "opus", Effort: of("", "high")}
		case chatlog.NoticeCompacting, chatlog.NoticeCompacted:
			n.Compaction = &chatlog.Compaction{Trigger: []chatlog.CompactTrigger{chatlog.CompactIdle, chatlog.CompactFull, chatlog.CompactReturn}[r.IntN(3)], Before: 12345, After: int64(r.IntN(2) * 678)}
		case chatlog.NoticeCommands:
			n.Commands = &chatlog.SlashCommands{Harness: of("", "claude", "codex"), Items: []chatlog.SlashCommand{{Name: of("compact", "clear"), Description: of("", "Start fresh"), Hint: of("", "<h>")}}}
		case chatlog.NoticeInstructions:
			n.Instructions = protocol.Ptr(r.IntN(3))
		}
		return []changeAsked{adds(next("m"), n)}
	}
	batch := func() *batchAsked {
		b := &batchAsked{}
		for range r.IntN(5) {
			b.Entries = append(b.Entries, entry()...)
		}
		if one(4) {
			id, call := newCall()
			call.Approval = approval()
			calls[id] = call
			open = append(open, id)
			b.Entries = append(b.Entries, adds(id, call))
			b.Hold = append(b.Hold, holdAsked{Call: id, Request: json.RawMessage(`{"id": 1}`)})
		} else if one(4) {
			for _, id := range slices.Clone(open) {
				call := calls[id]
				if call.Approval == nil || call.Approval.State != chatlog.ApprovalWaiting {
					continue
				}
				answered := *call.Approval
				answered.State, answered.Choice, answered.Words = chatlog.ApprovalAllowed, chatlog.ChoiceAlways, of("", "sure")
				answered.Rule = &protocol.ApprovalRule{ID: "r", MadeAt: "now", MadeIn: "s", Pattern: "git *", Scope: "session"}
				call.Approval = &answered
				calls[id] = call
				b.Entries = append(b.Entries, changeAsked{Set: anEntry(id, call)})
				b.Answers = append(b.Answers, holdAsked{Call: id, Choice: answered.Choice, Words: answered.Words, Rule: answered.Rule})
			}
		}
		if one(12) {
			b.CancelHolds = true
		}
		if one(3) {
			in := &inputAsked{ID: "i" + strconv.Itoa(r.IntN(12)), Author: ana, Text: of("also this", ""), Turn: harness.TurnUse(r.IntN(3)), Compact: chatlog.CompactTrigger(of("", "", "idle")), Shown: of("", "shown"), Ask: of("", "a-1")}
			if one(3) {
				in.Author, in.From = chatlog.Author{}, &lead
				in.Ring = &protocol.InboxRingRecord{Address: "session:c", KeepTurn: protocol.Ptr(true)}
				in.Instructions = protocol.Ptr(r.IntN(4))
			}
			if one(4) {
				in.Pictures = []protocol.ChatPicture{{ID: "p", MediaType: "image/png", Width: 3, Height: 4}}
			}
			b.Inputs = append(b.Inputs, inputChangeAsked{Take: in})
		}
		if one(3) {
			id := "i" + strconv.Itoa(r.IntN(12))
			b.Inputs = append(b.Inputs, []inputChangeAsked{
				{Move: &moveAsked{ID: id, To: chatlog.InputSent, Prompt: of("", "i1"), Instructions: protocol.Ptr(r.IntN(9)), Routines: protocol.Ptr(int64(r.IntN(9)))}}, {Move: &moveAsked{ID: id, To: chatlog.InputSent}},
				{Move: &moveAsked{ID: id, To: chatlog.InputWithdrawn}}, {Move: &moveAsked{ID: id, To: "lost"}}, {Unsent: id}, {Settle: id},
			}[r.IntN(6)])
		}
		if one(5) {
			b.Out, b.Passed = []string{of("{}", "é"), "x"}, int64(r.IntN(6))
			b.Waits = append(b.Waits, waitAsked{int64(r.IntN(9)), "session/prompt", of("", "i1")})
		}
		if one(8) {
			b.Answered = []int64{int64(r.IntN(9))}
		}
		if one(5) {
			b.Journal, b.JournalEnded, b.Session = &markAsked{of("h1", "h2"), int64(r.IntN(4))}, of("", "gone"), of("", "s1")
			b.State, b.StoppedAt = protocol.Ptr(of("", "rev 1", "rev 2")), protocol.Ptr(int64(r.IntN(3)))
			if bots {
				b.Journal.Host += "/agent-1"
				if b.JournalEnded != "" {
					b.JournalEnded = b.Journal.Host
				}
			}
		}
		if one(6) {
			b.Desired = &chatlog.Desired{Harness: of("", "claude", "codex"), Model: of("", "opus"), PermissionMode: protocol.ChatPermissionMode(of("", "auto")), Shows: shows()}
		}
		if one(6) {
			b.Applied = &chatlog.Applied{Harness: of("", "claude", "codex"), Model: of("", "haiku"), Effort: of("", "low"), DesiredGen: int64(r.IntN(3)), Shows: shows()}
			if bots {
				b.Applied.Agent = of("", "agent-1")
			}
		}
		if len(ids) > 0 && one(15) {
			wrong := ids[r.IntN(len(ids))]
			b.Entries = append(b.Entries, []changeAsked{adds(wrong, chatlog.Assistant{Text: "twice"}), {Set: anEntry(wrong, chatlog.End{})}, {Append: &[2]string{wrong, "x"}}, {Append: &[2]string{"nobody \"é\"", "x"}}}[r.IntN(4)])
		}
		if one(12) {
			b.Running = protocol.Ptr(int64(r.IntN(made + 2)))
		}
		return b
	}
	var steps []chatStep
	if bots {
		steps = append(steps, chatStep{Shows: of("last", "sent", "all")}, chatStep{Reopen: true})
	}
	for range 45 {
		steps = append(steps, chatStep{Commit: batch()})
		if one(2) {
			reopen := one(6)
			steps = append(steps, chatStep{Pull: !reopen, Reopen: reopen})
		}
		if one(6) {
			q := rowsAsked{To: int64(r.IntN(made + 2)), Limit: r.IntN(9)}
			if one(2) {
				q.From = 1 + int64(r.IntN(made+1))
				q.Work = of("", "w"+strconv.FormatInt(q.From, 10))
			}
			steps = append(steps, chatStep{Rows: &q}, chatStep{Rows: &rowsAsked{Waiting: true}})
		}
		if one(15) {
			steps = append(steps, readsAt(int64(r.IntN(made+2))))
		}
	}
	return jsonOf(append(steps, chatStep{Reopen: true}, chatStep{Rows: &rowsAsked{Limit: 1000}}, chatStep{Rows: &rowsAsked{From: 1}}, readsAt(0), readsAt(math.MaxInt64)))
}
