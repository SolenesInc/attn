package chatlog_test

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"path/filepath"
	"reflect"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"pgregory.net/rapid"
)

type modelEntry struct {
	id      string
	changed int64
	data    chatlog.Data
}

type model struct {
	head    chatlog.Head
	state   []byte
	entries []modelEntry
	inputs  []chatlog.Input
	outbox  []chatlog.Line
	waiting []chatlog.Wait
}

func (m model) clone() model {
	m.entries = slices.Clone(m.entries)
	m.inputs = slices.Clone(m.inputs)
	m.outbox = slices.Clone(m.outbox)
	m.waiting = slices.Clone(m.waiting)
	return m
}

func (m model) entry(id string) int {
	return slices.IndexFunc(m.entries, func(e modelEntry) bool { return e.id == id })
}

// apply is the log's rule written out plainly: the state after b, whether b is refused, and whether b changes anything.
func (m model) apply(b chatlog.Batch) (model, bool) {
	next := m.clone()
	at := m.head.Position + 1
	changed := false
	for _, ch := range b.Entries {
		changed = true
		switch ch := ch.(type) {
		case chatlog.Add:
			if next.entry(ch.ID) >= 0 {
				return m, false
			}
			data := ch.Data
			if end, ok := data.(chatlog.End); ok && end.Outcome == chatlog.Answered && next.runIsSilent() {
				end.Outcome = chatlog.NoReply
				data = end
			}
			next.entries = append(next.entries, modelEntry{id: ch.ID, changed: at, data: data})
		case chatlog.Append:
			i := next.entry(ch.ID)
			if i < 0 {
				return m, false
			}
			switch d := next.entries[i].data.(type) {
			case chatlog.Assistant:
				d.Text += ch.Text
				next.entries[i].data = d
			case chatlog.Reasoning:
				d.Text += ch.Text
				next.entries[i].data = d
			case chatlog.Call:
				d.Output.Text += ch.Text
				next.entries[i].data = d
			default:
				return m, false
			}
			next.entries[i].changed = at
		case chatlog.Set:
			i := next.entry(ch.ID)
			if i < 0 || next.entries[i].data.Kind() != ch.Data.Kind() {
				return m, false
			}
			next.entries[i].data = ch.Data
			next.entries[i].changed = at
		}
	}
	for _, ch := range b.Inputs {
		switch ch := ch.(type) {
		case chatlog.Take:
			if slices.ContainsFunc(next.inputs, func(in chatlog.Input) bool { return in.ID == ch.Input.ID }) {
				continue
			}
			in := ch.Input
			in.State = chatlog.InputStored
			next.inputs = append(next.inputs, in)
			changed = true
		case chatlog.Move:
			i := slices.IndexFunc(next.inputs, func(in chatlog.Input) bool { return in.ID == ch.ID })
			if i < 0 || next.inputs[i].State != chatlog.InputStored || ch.To == chatlog.InputStored {
				return m, false
			}
			next.inputs[i].State = ch.To
			changed = true
		}
	}
	if b.Journal != nil && *b.Journal != next.head.Journal {
		if b.Journal.Host != next.head.Journal.Host {
			next.state = nil
		}
		next.head.Journal = *b.Journal
		changed = true
	}
	if b.State != nil && !bytes.Equal(b.State, next.state) {
		next.state = b.State
		changed = true
	}
	for _, line := range b.Out {
		next.head.OutSeq++
		next.outbox = append(next.outbox, chatlog.Line{Seq: next.head.OutSeq, Text: line})
		changed = true
	}
	kept := slices.DeleteFunc(slices.Clone(next.outbox), func(l chatlog.Line) bool { return l.Seq <= b.Passed })
	if len(kept) != len(next.outbox) {
		next.outbox = kept
		changed = true
	}
	for _, w := range b.Waits {
		if slices.ContainsFunc(next.waiting, func(x chatlog.Wait) bool { return x.RPC == w.RPC }) {
			return m, false
		}
		next.waiting = append(next.waiting, w)
		changed = true
	}
	for _, rpc := range b.Answered {
		i := slices.IndexFunc(next.waiting, func(x chatlog.Wait) bool { return x.RPC == rpc })
		if i < 0 {
			return m, false
		}
		next.waiting = slices.Delete(next.waiting, i, i+1)
		changed = true
	}
	if b.AgentSession != "" && b.AgentSession != next.head.AgentSession {
		next.head.AgentSession = b.AgentSession
		changed = true
	}
	if b.Background != nil && !slices.Equal(*b.Background, next.head.Background) {
		next.head.Background = *b.Background
		changed = true
	}
	if !changed {
		return m, true
	}
	next.head.Position = at
	slices.SortFunc(next.waiting, func(a, b chatlog.Wait) int { return int(a.RPC - b.RPC) })
	return next, true
}

// runIsSilent: attn's input started the open run and any run it continues, the person wrote nothing in it, and each
// message of the agent's is blank or the agent hid them.
func (m model) runIsSilent() bool {
	var run []chatlog.Data
	continuesAPersons, hidden := false, false
	for _, e := range m.entries {
		if e.data.Kind() == chatlog.KindEnd {
			run, continuesAPersons, hidden = nil, false, false
		} else if n, ok := e.data.(chatlog.Notice); ok {
			if n.Event == chatlog.NoticeContinued && len(run) == 0 {
				continuesAPersons = !n.ByAttn
			}
			hidden = hidden || n.Event == chatlog.NoticeHidden
		} else {
			run = append(run, e.data)
		}
	}
	if continuesAPersons || len(run) == 0 || run[0].Kind() != chatlog.KindAttn {
		return false
	}
	return !slices.ContainsFunc(run, func(d chatlog.Data) bool {
		said, ok := d.(chatlog.Assistant)
		text := strings.TrimSpace(said.Text)
		return d.Kind() == chatlog.KindUser || ok && text != "" && !hidden
	})
}

func (m model) since(after int64) []modelEntry {
	return slices.DeleteFunc(slices.Clone(m.entries), func(e modelEntry) bool { return e.changed <= after })
}

func TestCommitsFollowTheLogsRule(t *testing.T) {
	path := filepath.Join(t.TempDir(), "chatlog.db")
	log, err := chatlog.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { log.Close() })
	run := 0
	rapid.Check(t, func(t *rapid.T) {
		run++
		ctx := context.Background()
		ids := []string{fmt.Sprintf("a%d", run), fmt.Sprintf("b%d", run)}
		models := make([]model, len(ids))
		steps := rapid.IntRange(1, 12).Draw(t, "steps")
		for step := range steps {
			if rapid.IntRange(0, 9).Draw(t, fmt.Sprintf("reopen%d", step)) == 0 {
				if err := log.Close(); err != nil {
					t.Fatal(err)
				}
				if log, err = chatlog.Open(path); err != nil {
					t.Fatal(err)
				}
				for i, id := range ids {
					requireState(t, log.Chat(id), models[i])
				}
			}
			target := rapid.IntRange(0, len(ids)-1).Draw(t, fmt.Sprintf("chat%d", step))
			chat := log.Chat(ids[target])
			b := drawBatch(t, fmt.Sprint(step), models[target])
			want, ok := models[target].apply(b)
			var waiting []waiters
			for i, id := range ids {
				waiting = append(waiting, startWaiters(log.Chat(id), models[i].head.Position))
			}
			head, err := chat.Commit(ctx, b)
			if ok != (err == nil) || !ok && !errors.Is(err, chatlog.ErrConflict) {
				t.Fatalf("batch %#v: refused=%v, the rule says refused=%v (err %v)", b, err != nil, !ok, err)
			}
			if err == nil && !reflect.DeepEqual(head, want.head) {
				t.Fatalf("commit answered head %+v, want %+v", head, want.head)
			}
			models[target] = want
			for i, id := range ids {
				waiting[i].check(t, models[i].head.Position)
				requireState(t, log.Chat(id), models[i])
			}
			after := rapid.Int64Range(0, want.head.Position+1).Draw(t, fmt.Sprintf("after%d", step))
			read, err := chat.Changed(ctx, after)
			if err != nil {
				t.Fatal(err)
			}
			requireEntries(t, read, want.head.Position, want.since(after))
		}
		if err := log.Close(); err != nil {
			t.Fatal(err)
		}
		if log, err = chatlog.Open(path); err != nil {
			t.Fatal(err)
		}
		for i, id := range ids {
			requireState(t, log.Chat(id), models[i])
		}
		if err := log.Remove(ctx, ids[0]); err != nil {
			t.Fatal(err)
		}
		requireState(t, log.Chat(ids[0]), model{})
		requireState(t, log.Chat(ids[1]), models[1])
	})
}

type waiters struct {
	cancel  context.CancelFunc
	results []chan waited
	after   []int64
}

type waited struct {
	position int64
	err      error
}

func startWaiters(chat *chatlog.Chat, position int64) waiters {
	ctx, cancel := context.WithCancel(context.Background())
	w := waiters{cancel: cancel}
	for after := max(position-1, 0); after <= position; after++ {
		result := make(chan waited, 1)
		w.results = append(w.results, result)
		w.after = append(w.after, after)
		go func() {
			p, err := chat.Wait(ctx, after)
			result <- waited{p, err}
		}()
	}
	return w
}

// check: a waiter returns the position once it is past its own, and keeps waiting while it is not.
func (w waiters) check(t *rapid.T, position int64) {
	for i, result := range w.results {
		if w.after[i] >= position {
			continue
		}
		select {
		case got := <-result:
			if got.err != nil || got.position <= w.after[i] || got.position > position {
				t.Fatalf("waiter after %d got %+v, want a position past it, at most %d", w.after[i], got, position)
			}
		case <-time.After(fakeagent.HangGuard):
			t.Fatalf("waiter after %d never woke for position %d", w.after[i], position)
		}
	}
	w.cancel()
	for i, result := range w.results {
		if w.after[i] < position {
			continue
		}
		if got := <-result; got.err == nil {
			t.Fatalf("waiter after %d woke at position %d with no commit past it", w.after[i], got.position)
		}
	}
}

func requireState(t *rapid.T, chat *chatlog.Chat, m model) {
	ctx := context.Background()
	head, err := chat.Head(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(head, m.head) {
		t.Fatalf("head %+v, want %+v", head, m.head)
	}
	state, err := chat.State(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(state, m.state) {
		t.Fatalf("state %q, want %q", state, m.state)
	}
	read, err := chat.Page(ctx, 0, 1000)
	if err != nil {
		t.Fatal(err)
	}
	requireEntries(t, read, m.head.Position, m.entries)
	if len(m.entries) > 1 {
		before := rapid.IntRange(1, len(m.entries)).Draw(t, "before")
		limit := rapid.IntRange(1, len(m.entries)).Draw(t, "limit")
		page, err := chat.Page(ctx, read.Entries[before-1].Seq, limit)
		if err != nil {
			t.Fatal(err)
		}
		requireEntries(t, page, m.head.Position, m.entries[max(before-1-limit, 0):before-1])
	}
	stored, err := chat.Stored(ctx)
	if err != nil {
		t.Fatal(err)
	}
	var want []chatlog.Input
	for _, in := range m.inputs {
		if in.State == chatlog.InputStored {
			want = append(want, in)
		}
	}
	if !equalOrEmpty(stored, want) {
		t.Fatalf("stored inputs %+v, want %+v", stored, want)
	}
	outbox, err := chat.Outbox(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if !equalOrEmpty(outbox, m.outbox) {
		t.Fatalf("outbox %+v, want %+v", outbox, m.outbox)
	}
	waiting, err := chat.Waiting(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if !equalOrEmpty(waiting, m.waiting) {
		t.Fatalf("waiting %+v, want %+v", waiting, m.waiting)
	}
}

func requireEntries(t *rapid.T, read chatlog.Read, position int64, want []modelEntry) {
	if read.Position != position {
		t.Fatalf("read at position %d, want %d", read.Position, position)
	}
	if len(read.Entries) != len(want) {
		t.Fatalf("read %d entries, want %d: %+v", len(read.Entries), len(want), read.Entries)
	}
	for i, e := range read.Entries {
		w := want[i]
		if e.ID != w.id || e.Changed != w.changed || !reflect.DeepEqual(e.Data, w.data) {
			t.Fatalf("entry %d is %+v, want %+v", i, e, w)
		}
		if i > 0 && e.Seq <= read.Entries[i-1].Seq {
			t.Fatalf("entries out of order: %+v", read.Entries)
		}
	}
}

func equalOrEmpty[T any](got, want []T) bool {
	return len(got) == 0 && len(want) == 0 || reflect.DeepEqual(got, want)
}

// drawBatch draws a batch the rule mostly accepts, from what m holds, and now and then adds one change that
// contradicts the log. One batch in four holds only a mapper's state, as a step with no lines commits it.
func drawBatch(t *rapid.T, label string, m model) chatlog.Batch {
	if rapid.IntRange(0, 3).Draw(t, label+"stateOnly") == 0 {
		return chatlog.Batch{State: drawState(t, label)}
	}
	var b chatlog.Batch
	entries := slices.Clone(m.entries)
	for i := range rapid.IntRange(0, 4).Draw(t, label+"entries") {
		l := fmt.Sprintf("%se%d", label, i)
		op := rapid.IntRange(0, 2).Draw(t, l)
		var appendable []modelEntry
		for _, e := range entries {
			switch e.data.Kind() {
			case chatlog.KindAssistant, chatlog.KindReasoning, chatlog.KindCall:
				appendable = append(appendable, e)
			}
		}
		switch {
		case op == 1 && len(appendable) > 0:
			e := rapid.SampledFrom(appendable).Draw(t, l+"append")
			b.Entries = append(b.Entries, chatlog.Append{ID: e.id, Text: rapid.StringMatching("[a-z ]{1,6}").Draw(t, l+"text")})
		case op == 2 && len(entries) > 0:
			e := rapid.SampledFrom(entries).Draw(t, l+"set")
			b.Entries = append(b.Entries, chatlog.Set{ID: e.id, Data: drawData(t, l, e.data.Kind())})
		default:
			e := modelEntry{id: fmt.Sprintf("e%d", len(entries)), data: drawData(t, l, drawKind(t, l))}
			entries = append(entries, e)
			b.Entries = append(b.Entries, chatlog.Add{ID: e.id, Data: e.data})
		}
	}
	var stored []string
	for _, in := range m.inputs {
		if in.State == chatlog.InputStored {
			stored = append(stored, in.ID)
		}
	}
	for i := range rapid.IntRange(0, 2).Draw(t, label+"inputs") {
		l := fmt.Sprintf("%si%d", label, i)
		if len(stored) == 0 || rapid.Bool().Draw(t, l) {
			in := chatlog.Input{
				ID:      rapid.SampledFrom([]string{"i0", "i1", "i2", "i3"}).Draw(t, l+"id"),
				Author:  chatlog.Author{ID: "person:p-1", Name: rapid.SampledFrom([]string{"Ana", "Bo"}).Draw(t, l+"author")},
				Text:    rapid.StringMatching("[a-z]{0,5}").Draw(t, l+"text"),
				Turn:    rapid.SampledFrom([]harness.TurnUse{harness.Queue, harness.Steer, harness.Interrupt}).Draw(t, l+"turn"),
				Compact: rapid.SampledFrom([]chatlog.CompactTrigger{"", chatlog.CompactRequest, chatlog.CompactIdle, chatlog.CompactReturn}).Draw(t, l+"compact"),
			}
			if rapid.Bool().Draw(t, l+"from") {
				in.From = &ringer
			}
			b.Inputs = append(b.Inputs, chatlog.Take{Input: in})
			continue
		}
		k := rapid.IntRange(0, len(stored)-1).Draw(t, l+"move")
		b.Inputs = append(b.Inputs, chatlog.Move{ID: stored[k], To: rapid.SampledFrom([]chatlog.InputState{chatlog.InputSent, chatlog.InputWithdrawn}).Draw(t, l+"to")})
		stored = slices.Delete(stored, k, k+1)
	}
	if rapid.Bool().Draw(t, label+"journal") {
		b.Journal = &chatlog.Mark{Host: rapid.SampledFrom([]string{"h1", "h2"}).Draw(t, label+"host"), Offset: rapid.Int64Range(0, 3).Draw(t, label+"offset")}
	}
	b.Out = rapid.SliceOfN(rapid.StringMatching(`\{"id":[0-9]\}`), 0, 2).Draw(t, label+"out")
	b.Passed = rapid.Int64Range(0, m.head.OutSeq+1).Draw(t, label+"passed")
	var waiting []int64
	next := int64(1)
	for _, w := range m.waiting {
		waiting = append(waiting, w.RPC)
		next = max(next, w.RPC+1)
	}
	for i := range rapid.IntRange(0, 2).Draw(t, label+"waits") {
		b.Waits = append(b.Waits, chatlog.Wait{RPC: next, Method: "session/prompt", Input: fmt.Sprintf("i%d", i)})
		next++
	}
	if len(waiting) > 0 && rapid.Bool().Draw(t, label+"answer") {
		b.Answered = []int64{rapid.SampledFrom(waiting).Draw(t, label+"answered")}
	}
	b.AgentSession = rapid.SampledFrom([]string{"", "s1", "s2"}).Draw(t, label+"session")
	if rapid.Bool().Draw(t, label+"background") {
		var running []chatlog.BackgroundTask
		for i := range rapid.IntRange(0, 2).Draw(t, label+"tasks") {
			running = append(running, chatlog.BackgroundTask{ID: fmt.Sprintf("t%d", i), Kind: chatlog.BackgroundCommand, Description: "make", Started: rapid.Int64Range(0, 1).Draw(t, fmt.Sprintf("%sstarted%d", label, i))})
		}
		b.Background = &running
	}
	b.State = drawState(t, label)
	if rapid.IntRange(0, 5).Draw(t, label+"contradict") == 0 {
		contradict(t, label, m, &b)
	}
	return b
}

func drawState(t *rapid.T, label string) []byte {
	return rapid.SampledFrom([][]byte{nil, {}, []byte(`{"rev":1}`), []byte(`{"rev":2}`)}).Draw(t, label+"state")
}

func contradict(t *rapid.T, label string, m model, b *chatlog.Batch) {
	switch rapid.IntRange(0, 5).Draw(t, label+"how") {
	case 0:
		if len(m.entries) > 0 {
			b.Entries = append(b.Entries, chatlog.Add{ID: m.entries[0].id, Data: chatlog.Assistant{}})
			return
		}
	case 1:
		for _, e := range m.entries {
			if e.data.Kind() != chatlog.KindNotice {
				b.Entries = append(b.Entries, chatlog.Set{ID: e.id, Data: chatlog.Notice{Event: chatlog.NoticeModel}})
				return
			}
		}
	case 2:
		for _, e := range m.entries {
			switch e.data.Kind() {
			case chatlog.KindUser, chatlog.KindNotice, chatlog.KindEnd:
				b.Entries = append(b.Entries, chatlog.Append{ID: e.id, Text: "x"})
				return
			}
		}
	case 3:
		for _, in := range m.inputs {
			if in.State != chatlog.InputStored {
				b.Inputs = append(b.Inputs, chatlog.Move{ID: in.ID, To: chatlog.InputSent})
				return
			}
		}
	case 4:
		if len(m.waiting) > 0 {
			b.Waits = append(b.Waits, chatlog.Wait{RPC: m.waiting[0].RPC, Method: "session/prompt"})
			return
		}
	}
	b.Answered = append(b.Answered, 1<<40)
}

var ringer = protocol.ChatFrom{Kind: protocol.ChatFromKindSession, ID: protocol.Ptr("s1"), Name: "lead", Session: protocol.Ptr(protocol.SessionID("s1"))}

func drawKind(t *rapid.T, label string) chatlog.Kind {
	return rapid.SampledFrom([]chatlog.Kind{chatlog.KindUser, chatlog.KindAttn, chatlog.KindAssistant, chatlog.KindReasoning, chatlog.KindCall, chatlog.KindNotice, chatlog.KindEnd}).Draw(t, label+"kind")
}

func drawData(t *rapid.T, label string, kind chatlog.Kind) chatlog.Data {
	text := rapid.StringMatching("[a-z]{0,5}").Draw(t, label+"text")
	at := rapid.Int64Range(0, 1<<40).Draw(t, label+"at")
	switch kind {
	case chatlog.KindUser:
		return chatlog.User{Input: "i0", Author: chatlog.Author{ID: "person:p-1", Name: "Ana"}, Text: text, At: at}
	case chatlog.KindAttn:
		return chatlog.Attn{Input: "i0", Held: rapid.Bool().Draw(t, label+"held"), From: ringer, Text: text, At: at}
	case chatlog.KindAssistant:
		if rapid.Bool().Draw(t, label+"nothing") {
			text = rapid.SampledFrom([]string{"", " \n"}).Draw(t, label+"said")
		}
		return chatlog.Assistant{Text: text, At: at}
	case chatlog.KindReasoning:
		return chatlog.Reasoning{Text: text, At: at}
	case chatlog.KindCall:
		call := chatlog.Call{
			Tool: rapid.SampledFrom([]chatlog.ToolKind{chatlog.ToolRead, chatlog.ToolEdit, chatlog.ToolExecute}).Draw(t, label+"tool"),
			Name: "Bash", Title: text, Subject: "go test ./...",
			Status:  rapid.SampledFrom([]chatlog.CallStatus{chatlog.CallRunning, chatlog.CallDone, chatlog.CallFailed, chatlog.CallInterrupted}).Draw(t, label+"status"),
			Output:  chatlog.Output{Text: text},
			Started: at,
		}
		if rapid.Bool().Draw(t, label+"withInput") {
			call.Input = json.RawMessage(`{"command":"ls"}`)
			call.Diff = &chatlog.Diff{Added: 1, Removed: 2, Patch: "-a\n+b", Truncated: true}
		}
		return call
	case chatlog.KindNotice:
		event := rapid.SampledFrom([]chatlog.NoticeEvent{chatlog.NoticeInterrupted, chatlog.NoticeContinued, chatlog.NoticeHidden}).Draw(t, label+"event")
		n := chatlog.Notice{Event: event, ByAttn: event == chatlog.NoticeContinued && rapid.Bool().Draw(t, label+"byAttn"), Text: text, RequestID: "r1", At: at}
		if rapid.Bool().Draw(t, label+"withdrew") {
			n.Author = &chatlog.Author{ID: "person:p-1", Name: "Ana"}
			n.Withdrawn = []chatlog.Withdrawn{{Input: "i1", Author: chatlog.Author{ID: "person:p-1", Name: "Ana"}, Text: text}}
		}
		return n
	}
	e := chatlog.End{Outcome: rapid.SampledFrom([]chatlog.Outcome{chatlog.Answered, chatlog.Interrupted, chatlog.Failed, chatlog.CutShort}).Draw(t, label+"outcome"), At: at}
	if rapid.Bool().Draw(t, label+"usage") {
		e.StopReason = "end_turn"
		e.Calls = []string{"e1"}
		e.Usage = &chatlog.Usage{Input: 10, Output: 20, CachedRead: 30, CachedWrite: 1}
		e.Cost = &chatlog.Cost{Amount: 0.125, Currency: "USD"}
		e.Context = &chatlog.Context{Used: 19274, Size: 1000000}
	}
	return e
}

func TestAChatThatNoHarnessEverHeldMovesToThePickedOne(t *testing.T) {
	log, err := chatlog.Open(filepath.Join(t.TempDir(), "chatlog.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { log.Close() })
	ctx := context.Background()
	chat := log.Chat("c")
	pickB := harness.Choice{Harness: "b", Model: "m1"}
	notStarted := chatlog.Add{ID: "start", Data: chatlog.End{Outcome: chatlog.Failed, NotStarted: true, Message: "a is off", Harness: "a"}}
	if _, err := chat.Commit(ctx, chatlog.Batch{Entries: []chatlog.Change{notStarted}, Leaving: &pickB}); err != nil {
		t.Fatal(err)
	}

	if _, to, err := chat.Park(ctx, "a"); err != nil || to == nil || *to != pickB {
		t.Fatalf("park a, whose agent never started = (%+v, %v), want leaving for %+v", to, err, pickB)
	}
	if _, held, err := chat.Hold(ctx, "b"); err != nil || !held {
		t.Fatalf("hold by b = (%v, %v), want held", held, err)
	}
}

func TestHoldRefusesAHarnessTheChatIsNotLeavingFor(t *testing.T) {
	log, err := chatlog.Open(filepath.Join(t.TempDir(), "chatlog.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { log.Close() })
	ctx := context.Background()
	chat := log.Chat("c")

	if _, held, err := chat.Hold(ctx, "a"); err != nil || !held {
		t.Fatalf("first hold by a = (%v, %v), want held", held, err)
	}
	pickB := harness.Choice{Harness: "b", Model: "m1"}
	if _, err := chat.Commit(ctx, chatlog.Batch{Leaving: &pickB}); err != nil {
		t.Fatal(err)
	}
	if _, to, err := chat.Park(ctx, "a"); err != nil || to == nil || *to != pickB {
		t.Fatalf("park a = (%+v, %v), want leaving for %+v", to, err, pickB)
	}
	if _, held, err := chat.Hold(ctx, "c"); err != nil || held {
		t.Fatalf("hold by c while parked for b = (%v, %v), want refused", held, err)
	}
	head, err := chat.Head(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if head.Harness != "" || head.LeavingFor == nil || *head.LeavingFor != pickB {
		t.Fatalf("head after refused hold = %+v, want parked and still leaving for %+v", head, pickB)
	}
	if _, held, err := chat.Hold(ctx, "b"); err != nil || !held {
		t.Fatalf("hold by b = (%v, %v), want held", held, err)
	}
	if _, held, err := chat.Hold(ctx, "a"); err != nil || held {
		t.Fatalf("hold by a while b holds = (%v, %v), want refused", held, err)
	}
	pickC := harness.Choice{Harness: "c", Model: "m2"}
	if _, err := chat.Commit(ctx, chatlog.Batch{Leaving: &pickC}); err != nil {
		t.Fatal(err)
	}
	if _, to, err := chat.Park(ctx, "b"); err != nil || to == nil || *to != pickC {
		t.Fatalf("park b = (%+v, %v), want leaving for %+v", to, err, pickC)
	}
	if _, held, err := chat.Hold(ctx, "a"); err != nil || held {
		t.Fatalf("hold by parked a while parked for c = (%v, %v), want refused", held, err)
	}
	if _, held, err := chat.Hold(ctx, "c"); err != nil || !held {
		t.Fatalf("hold by c = (%v, %v), want held", held, err)
	}
	if head, err := chat.Head(ctx); err != nil || head.Harness != "c" || head.LeavingFor != nil {
		t.Fatalf("head after c held = (%+v, %v), want c with no leaving pick", head, err)
	}
}

func TestSettleModelYieldsToADesiredChangeMadeAfterItsGeneration(t *testing.T) {
	log, err := chatlog.Open(filepath.Join(t.TempDir(), "chatlog.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { log.Close() })
	ctx := context.Background()
	chat := log.Chat("c")
	commit := func(b chatlog.Batch) chatlog.Head {
		t.Helper()
		head, err := chat.Commit(ctx, b)
		if err != nil {
			t.Fatal(err)
		}
		return head
	}
	has := func(id string) bool {
		t.Helper()
		read, err := chat.Changed(ctx, 0)
		if err != nil {
			t.Fatal(err)
		}
		return slices.ContainsFunc(read.Entries, func(e chatlog.Entry) bool { return e.ID == id })
	}

	initial := commit(chatlog.Batch{Desired: &chatlog.Desired{Harness: "a", InstructionsVersion: 2, ToolsHash: "t1"}})
	picked := commit(chatlog.Batch{Desired: &chatlog.Desired{Harness: "a", Model: "picked", InstructionsVersion: 2, ToolsHash: "t1"}})
	afterStale := commit(chatlog.Batch{SettleModel: &chatlog.SettleModel{
		ExpectedGen: initial.DesiredGen,
		Harness:     "a",
		Model:       "launched",
		Notice:      &chatlog.Add{ID: "stale", Data: chatlog.Notice{Event: chatlog.NoticeModel, Text: "stale refusal"}},
	}})
	if afterStale.Desired.Model != "picked" || has("stale") {
		t.Fatalf("stale settle overwrote desired or wrote notice: head=%+v hasStale=%v", afterStale, has("stale"))
	}

	afterFresh := commit(chatlog.Batch{
		Applied: &chatlog.Applied{Agent: "a1", Harness: "a", Model: "settled", DesiredGen: picked.DesiredGen},
		SettleModel: &chatlog.SettleModel{
			ExpectedGen: picked.DesiredGen,
			Harness:     "a",
			Model:       "settled",
			Notice:      &chatlog.Add{ID: "fresh", Data: chatlog.Notice{Event: chatlog.NoticeModel, Text: "refused picked"}},
		},
	})
	if afterFresh.Desired.Model != "settled" || afterFresh.Desired.InstructionsVersion != 2 || afterFresh.Desired.ToolsHash != "t1" {
		t.Fatalf("fresh settle produced desired=%+v, want model=settled preserving instructions/tools", afterFresh.Desired)
	}
	if afterFresh.Applied.DesiredGen != afterFresh.DesiredGen || !has("fresh") {
		t.Fatalf("fresh settle did not align applied gen (%d vs %d) or write notice (%v)", afterFresh.Applied.DesiredGen, afterFresh.DesiredGen, has("fresh"))
	}

	staleGen := initial.DesiredGen
	if _, err := chat.Commit(ctx, chatlog.Batch{
		Desired:            &chatlog.Desired{Harness: "a", InstructionsVersion: 1, ToolsHash: "t1"},
		DesiredExpectedGen: &staleGen,
	}); !errors.Is(err, chatlog.ErrConflict) {
		t.Fatalf("stale DesiredExpectedGen commit = %v, want ErrConflict", err)
	}
	freshGen := afterFresh.DesiredGen
	bumped := commit(chatlog.Batch{
		Desired:            &chatlog.Desired{Harness: "a", Model: "settled", InstructionsVersion: 3, ToolsHash: "t1"},
		DesiredExpectedGen: &freshGen,
	})
	if bumped.Desired.InstructionsVersion != 3 || bumped.Desired.Model != "settled" || bumped.DesiredGen != afterFresh.DesiredGen+1 {
		t.Fatalf("fresh DesiredExpectedGen commit produced head=%+v", bumped)
	}
}

func TestAChatsStateLeavesWithTheHarnessThatWroteIt(t *testing.T) {
	log, err := chatlog.Open(filepath.Join(t.TempDir(), "chatlog.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { log.Close() })
	ctx := context.Background()
	chat := log.Chat("c")
	requireStateOf := func(when string, want string) {
		t.Helper()
		if got, err := chat.State(ctx); err != nil || string(got) != want {
			t.Fatalf("state %s = (%q, %v), want %q", when, got, err, want)
		}
	}

	if _, held, err := chat.Hold(ctx, "a"); err != nil || !held {
		t.Fatalf("hold by a = (%v, %v), want held", held, err)
	}
	if _, err := chat.Commit(ctx, chatlog.Batch{Journal: &chatlog.Mark{Host: "h1/agent", Offset: 40}, State: []byte(`{"rev":1}`)}); err != nil {
		t.Fatal(err)
	}
	pickB := harness.Choice{Harness: "b", Model: "m1"}
	if _, err := chat.Commit(ctx, chatlog.Batch{Leaving: &pickB}); err != nil {
		t.Fatal(err)
	}
	requireStateOf("while leaving for b", `{"rev":1}`)
	if _, _, err := chat.Park(ctx, "a"); err != nil {
		t.Fatal(err)
	}
	requireStateOf("after a parked", "")

	if _, held, err := chat.Hold(ctx, "b"); err != nil || !held {
		t.Fatalf("hold by b = (%v, %v), want held", held, err)
	}
	if _, err := chat.Commit(ctx, chatlog.Batch{Journal: &chatlog.Mark{Host: "h1/agent2"}, State: []byte(`{"rev":2}`)}); err != nil {
		t.Fatal(err)
	}
	pickC := harness.Choice{Harness: "c", Model: "m2"}
	if _, err := chat.Commit(ctx, chatlog.Batch{Leaving: &pickC}); err != nil {
		t.Fatal(err)
	}
	if _, held, err := chat.Hold(ctx, "c"); err != nil || !held {
		t.Fatalf("hold by c while b holds and leaves for c = (%v, %v), want held", held, err)
	}
	requireStateOf("after c took the chat from b", "")
}

func TestDurableStopHoldJournalEndedAndRingSettlement(t *testing.T) {
	log, err := chatlog.Open(filepath.Join(t.TempDir(), "chatlog.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { log.Close() })
	ctx := context.Background()
	c := log.Chat("c")

	stopped := int64(1700000000000)
	ring := &protocol.InboxRingRecord{Address: "session:c", Stamp: "2026-12-21T00:00:00Z", Typed: []string{"m1"}}
	ring2 := &protocol.InboxRingRecord{Address: "session:c", Stamp: "2026-12-21T00:00:01Z", Typed: []string{"m2"}}
	head, err := c.Commit(ctx, chatlog.Batch{
		Journal:   &chatlog.Mark{Host: "inc-1/a1", Offset: 10},
		StoppedAt: &stopped,
		Inputs: []chatlog.InputChange{
			chatlog.Take{Input: chatlog.Input{ID: "i1", Author: chatlog.Author{ID: "attn", Name: "attn"}, Text: "hi", Turn: harness.Queue, Ring: ring}},
			chatlog.Take{Input: chatlog.Input{ID: "i2", Author: chatlog.Author{ID: "attn", Name: "attn"}, Text: "yo", Turn: harness.Queue, Ring: ring2}},
		},
	})
	if err != nil {
		t.Fatal(err)
	}
	if head.StoppedAt != stopped {
		t.Fatalf("StoppedAt = %d, want %d", head.StoppedAt, stopped)
	}
	if unsettled, err := c.UnsettledRings(ctx); err != nil || len(unsettled) != 0 {
		t.Fatalf("stored rings should not be in UnsettledRings yet: %+v, %v", unsettled, err)
	}

	if _, err := c.Commit(ctx, chatlog.Batch{
		JournalEnded: "inc-1/a1",
		Inputs: []chatlog.InputChange{
			chatlog.Move{ID: "i1", To: chatlog.InputWithdrawn},
			chatlog.Move{ID: "i2", To: chatlog.InputSent},
		},
	}); err != nil {
		t.Fatal(err)
	}
	if _, err := c.Commit(ctx, chatlog.Batch{
		Inputs: []chatlog.InputChange{chatlog.MarkUnsent{ID: "i2"}},
	}); err != nil {
		t.Fatal(err)
	}

	unsettled, err := c.UnsettledRings(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if len(unsettled) != 2 || unsettled[0].ID != "i1" || unsettled[0].State != chatlog.InputWithdrawn || unsettled[1].ID != "i2" || unsettled[1].State != chatlog.InputUnsent {
		t.Fatalf("UnsettledRings = %+v, want [i1(withdrawn), i2(unsent)]", unsettled)
	}

	zero := int64(0)
	head, err = c.Commit(ctx, chatlog.Batch{
		Journal:   &chatlog.Mark{Host: "inc-1/a2", Offset: 0},
		StoppedAt: &zero,
		Inputs:    []chatlog.InputChange{chatlog.SettleRing{ID: "i1"}, chatlog.SettleRing{ID: "i2"}},
	})
	if err != nil {
		t.Fatal(err)
	}
	if head.StoppedAt != 0 || head.JournalEnded != "" {
		t.Fatalf("after clearing stop and starting new agent, head = (StoppedAt=%d, JournalEnded=%q), want (0, '')", head.StoppedAt, head.JournalEnded)
	}
	if unsettled, err := c.UnsettledRings(ctx); err != nil || len(unsettled) != 0 {
		t.Fatalf("UnsettledRings after SettleRing = %+v, %v, want empty", unsettled, err)
	}
}

func TestChatEntriesWithPrefixFiltersExactPrefix(t *testing.T) {
	log, err := chatlog.Open(filepath.Join(t.TempDir(), "chatlog.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { log.Close() })

	ctx := context.Background()
	c := log.Chat("c-prefix")
	if _, err := c.Commit(ctx, chatlog.Batch{
		Entries: []chatlog.Change{
			chatlog.Add{ID: "c/a1/first", Data: chatlog.Call{Name: "Bash", Status: chatlog.CallRunning, Task: "t1"}},
			chatlog.Add{ID: "c/a10/other", Data: chatlog.Call{Name: "Bash", Status: chatlog.CallRunning, Task: "t-other"}},
			chatlog.Add{ID: "c/a1/second", Data: chatlog.Call{Name: "Bash", Status: chatlog.CallDone}},
			chatlog.Add{ID: "end/a1/1", Data: chatlog.End{Outcome: chatlog.Answered}},
		},
	}); err != nil {
		t.Fatal(err)
	}

	got, err := c.EntriesWithPrefix(ctx, "c/a1/")
	if err != nil {
		t.Fatal(err)
	}
	if len(got.Entries) != 2 || got.Entries[0].ID != "c/a1/first" || got.Entries[1].ID != "c/a1/second" {
		t.Fatalf("EntriesWithPrefix(c/a1/) = %+v, want [c/a1/first, c/a1/second]", got.Entries)
	}
}
