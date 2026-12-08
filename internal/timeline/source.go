package timeline

import (
	"context"
	"slices"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
)

// readPage is how many entries one read of the log takes when the timeline pages through it.
const readPage = 256

// Source carries a chat's timeline to one screen: first the window of its newest entries, then, after each commit,
// the operations that turn the timeline it last handed out into the newest one. A screen that reads slowly is pulled
// from less often, so it gets fewer, larger changes, and nothing queues for it.
func Source(chat *chatlog.Chat, conversation string) courier.Source {
	s := &source{chat: chat, view: view{conversation: conversation}}
	return s.pull
}

type source struct {
	chat *chatlog.Chat
	view view
	held *Timeline
}

func (s *source) pull(ctx context.Context) ([]byte, bool, error) {
	if s.held == nil {
		if err := s.view.open(ctx, s.chat); err != nil {
			return nil, false, err
		}
		t, err := s.view.timeline(ctx, s.chat)
		if err != nil {
			return nil, false, err
		}
		s.held = &t
		load, err := Start(t)
		return load, true, err
	}
	for {
		if _, err := s.chat.Wait(ctx, s.view.position); err != nil {
			return nil, false, err
		}
		read, err := s.chat.Changed(ctx, s.view.position)
		if err != nil {
			return nil, false, err
		}
		s.view.apply(read)
		t, err := s.view.timeline(ctx, s.chat)
		if err != nil {
			return nil, false, err
		}
		ops := Diff(*s.held, t)
		s.held = &t
		if len(ops) > 0 {
			load, err := Change(ops)
			return load, false, err
		}
	}
}

type view struct {
	conversation string
	position     int64
	window       []chatlog.Entry
	before       int64
	newest       int64
	tokens       map[int64]int64
	context      int64
	contextAt    int64
	compactedAt  int64
	runStart     int64
	runStartedAt int64
	model        *chatlog.Model
}

func (v *view) open(ctx context.Context, chat *chatlog.Chat) error {
	v.tokens = map[int64]int64{}
	first, err := chat.Page(ctx, 0, WindowMin)
	if err != nil {
		return err
	}
	v.position = first.Position
	v.window = first.Entries
	if len(first.Entries) > 0 {
		v.before = first.Entries[0].Seq - 1
		v.newest = first.Entries[len(first.Entries)-1].Seq
	}
	marks, err := chat.Marks(ctx, v.before+1)
	if err != nil {
		return err
	}
	ended := int64(0)
	for _, e := range marks.Entries {
		v.learn(e)
		if _, end := e.Data.(chatlog.End); end {
			ended = e.Seq
		}
	}
	open, err := chat.RunFrom(ctx, ended, v.before+1)
	if err != nil {
		return err
	}
	for _, e := range append(open.Entries, first.Entries...) {
		v.learn(e)
	}
	return nil
}

// learn takes one entry, read in the order of the log, into what the view knows of the whole chat.
func (v *view) learn(e chatlog.Entry) {
	switch d := e.Data.(type) {
	case chatlog.End:
		v.tokens[e.Seq] = spent(d.Usage)
		if d.Context != nil && e.Seq >= v.contextAt {
			v.context, v.contextAt = d.Context.Used, e.Seq
		}
		v.runStart, v.runStartedAt = 0, 0
	case chatlog.Notice:
		if d.Event == chatlog.NoticeCompacted {
			v.compactedAt = max(v.compactedAt, e.Seq)
		}
		if d.Model != nil {
			v.model = d.Model
		}
	default:
		if v.runStart == 0 {
			v.runStart, v.runStartedAt = e.Seq, startedAt(e.Data)
		}
	}
}

func (v *view) apply(read chatlog.Read) {
	v.position = read.Position
	for _, e := range read.Entries {
		if e.Seq <= v.newest {
			if end, ok := e.Data.(chatlog.End); ok {
				v.tokens[e.Seq] = spent(end.Usage)
			}
			if i, found := slices.BinarySearchFunc(v.window, e.Seq, func(held chatlog.Entry, seq int64) int { return int(held.Seq - seq) }); found {
				v.window[i] = e
			}
			continue
		}
		v.newest = e.Seq
		v.learn(e)
		v.window = append(v.window, e)
	}
	if len(v.window) > WindowMax {
		leave := len(v.window) - WindowMin
		v.before = v.window[leave-1].Seq
		v.window = slices.Delete(v.window, 0, leave)
	}
}

func (v *view) timeline(ctx context.Context, chat *chatlog.Chat) (Timeline, error) {
	inputs, err := chat.Stored(ctx)
	if err != nil {
		return Timeline{}, err
	}
	return Timeline{Conversation: v.conversation, Rows: Rows(v.window, Options{Live: true}), Before: v.before, State: v.state(inputs)}, nil
}

func (v *view) state(inputs []chatlog.Input) protocol.ChatState {
	state := protocol.ChatState{Status: protocol.ChatStatusIdle}
	if v.runStart != 0 {
		state.Status = protocol.ChatStatusWorking
		state.Since = nonzero(v.runStartedAt)
	}
	var tokens int64
	for _, spent := range v.tokens {
		tokens += spent
	}
	state.Tokens = nonzero(tokens)
	if m := v.model; m != nil {
		state.Model = &protocol.ChatModelSelection{Provider: m.Provider, Model: optional(m.ID), Effort: optional(m.Effort)}
	}
	if v.contextAt > v.compactedAt && v.context > 0 {
		state.Context = nonzero(v.context)
	}
	for _, in := range inputs {
		state.Inbox = append(state.Inbox, protocol.ChatQueuedInput{Input: optional(in.ID), Author: author(&in.Author), Text: in.Text, Steer: in.Turn == harness.Steer})
	}
	return state
}

func spent(u *chatlog.Usage) int64 {
	if u == nil {
		return 0
	}
	return u.Input + u.Output + u.CachedRead + u.CachedWrite
}

func startedAt(d chatlog.Data) int64 {
	switch d := d.(type) {
	case chatlog.User:
		return d.At
	case chatlog.Assistant:
		return d.At
	case chatlog.Reasoning:
		return d.At
	case chatlog.Call:
		return d.Started
	}
	return 0
}
