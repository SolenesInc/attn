package chat

import (
	"context"
	"slices"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
)

type Tail struct {
	loaded     bool
	seen       int64
	last       int64
	newest     chatlog.Entry
	saying     chatlog.Entry
	calls      map[string]chatlog.Call
	compaction *Compaction
	commands   []chatlog.SlashCommand
}

type TailOptions struct {
	OpenOnOutput     bool
	LoadRunningCalls bool
	TrackAllCalls    bool
	LoadContinue     func(e chatlog.Entry) bool
	OnObserve        func(e chatlog.Entry, seqAdvanced bool)
}

func CallID(agent, toolID string) string { return "c/" + agent + "/" + toolID }

func EndID(agent string, got Received) string {
	if got.Exited != nil {
		return "end/" + agent + "/exit"
	}
	return "end/" + agent + "/" + strconv.FormatInt(got.End, 10)
}

func (t *Tail) ensureCalls() {
	if t.calls == nil {
		t.calls = map[string]chatlog.Call{}
	}
}

func (t *Tail) Sync(ctx context.Context, c *Chat, agentID string, position int64, turn *Turn, opts TailOptions) error {
	t.ensureCalls()
	if !t.loaded {
		t.loaded, t.seen = true, 0
		if err := t.load(ctx, c, agentID, turn, opts); err != nil {
			t.loaded = false
			return err
		}
		t.follow(c, t.newest)
		c.ReportUsage(ctx)
		return nil
	}
	if position > 0 && position <= t.seen {
		return nil
	}
	read, err := c.Log().Changed(ctx, t.seen)
	if err != nil {
		return err
	}
	ended, answered := false, false
	for _, e := range read.Entries {
		t.Observe(string(c.h.def.ID()), agentID, e, turn, opts)
		t.follow(c, e)
		if end, ok := e.Data.(chatlog.End); ok {
			ended, answered = true, answered || end.Outcome == chatlog.Answered
		}
	}
	t.seen = read.Position
	if answered {
		c.h.host.Events().Replied(c.ID())
	}
	if ended {
		c.ReportUsage(ctx)
	}
	return nil
}

// follow says a message of the agent once a later entry shows that the message ended.
func (t *Tail) follow(c *Chat, e chatlog.Entry) {
	if said, ok := t.saying.Data.(chatlog.Assistant); ok && e.Seq > t.saying.Seq {
		c.h.host.Events().Said(c.ID(), said.Text)
		t.saying = chatlog.Entry{}
	}
	if _, says := e.Data.(chatlog.Assistant); says {
		t.saying = e
	}
}

func (t *Tail) load(ctx context.Context, c *Chat, agentID string, turn *Turn, opts TailOptions) error {
	cmds, err := CommandsOf(ctx, c.Log(), string(c.h.def.ID()))
	if err != nil {
		return err
	}
	t.commands = cmds
	t.calls = map[string]chatlog.Call{}
	if opts.LoadRunningCalls && agentID != "" {
		prefix := CallID(agentID, "")
		calls, err := c.Log().EntriesWithPrefix(ctx, prefix)
		if err != nil {
			return err
		}
		for _, e := range calls.Entries {
			if call, ok := e.Data.(chatlog.Call); ok && call.Status == chatlog.CallRunning {
				t.calls[e.ID] = call
			}
		}
	}
	var run []chatlog.Entry
	ended := false
	before := int64(0)
	for {
		page, err := c.Log().Page(ctx, before, PageSize)
		if err != nil {
			return err
		}
		if before == 0 {
			t.seen = page.Position
		}
		for i := len(page.Entries) - 1; i >= 0; i-- {
			e := page.Entries[i]
			if ended {
				if opts.LoadContinue == nil || !opts.LoadContinue(e) {
					return nil
				}
				continue
			}
			run = append(run, e)
			switch e.Data.(type) {
			case chatlog.User, chatlog.Attn, chatlog.End:
				t.observeAll(c, agentID, run, turn, opts)
				if opts.LoadContinue == nil {
					return nil
				}
				more := true
				for _, re := range run {
					if !opts.LoadContinue(re) {
						more = false
						break
					}
				}
				if !more {
					return nil
				}
				ended = true
			}
		}
		if len(page.Entries) < PageSize {
			if !ended {
				t.observeAll(c, agentID, run, turn, opts)
			}
			return nil
		}
		before = page.Entries[0].Seq
	}
}

func (t *Tail) observeAll(c *Chat, agentID string, newestFirst []chatlog.Entry, turn *Turn, opts TailOptions) {
	harnessID := string(c.h.def.ID())
	for i := len(newestFirst) - 1; i >= 0; i-- {
		t.Observe(harnessID, agentID, newestFirst[i], turn, opts)
	}
}

func (t *Tail) Observe(harnessID, agentID string, e chatlog.Entry, turn *Turn, opts TailOptions) {
	t.ensureCalls()
	if call, ok := e.Data.(chatlog.Call); ok {
		if opts.TrackAllCalls {
			if strings.HasPrefix(e.ID, "c/") {
				t.calls[e.ID] = call
			}
		} else if agentID != "" && strings.HasPrefix(e.ID, CallID(agentID, "")) {
			if call.Status == chatlog.CallRunning {
				t.calls[e.ID] = call
			} else {
				delete(t.calls, e.ID)
			}
		}
	}
	if comp, ok := RecoverCompaction(agentID, e); ok {
		t.compaction = comp
	}
	seqAdvanced := e.Seq > t.last
	if seqAdvanced {
		t.last = e.Seq
		t.newest = e
		if turn != nil {
			turn.Observe(e, opts.OpenOnOutput)
		}
		if d, ok := e.Data.(chatlog.Notice); ok {
			if d.Model != nil && d.Model.Harness != "" && d.Model.Harness != harnessID {
				t.commands = nil
			}
			if d.Event == chatlog.NoticeCommands && d.Commands != nil && (d.Commands.Harness == "" || d.Commands.Harness == harnessID) {
				t.commands = d.Commands.Items
			}
		}
	}
	if opts.OnObserve != nil {
		opts.OnObserve(e, seqAdvanced)
	}
}

func (t *Tail) Last() int64 { return t.last }

func (t *Tail) Newest() chatlog.Entry { return t.newest }

func (t *Tail) SetNewest(e chatlog.Entry) { t.newest = e }

func (t *Tail) Compaction() *Compaction { return t.compaction }

func (t *Tail) SetCompaction(c *Compaction) { t.compaction = c }

// CompactionFor is the compaction that StartCompactionFor logged by key under agent, or nil when there is none.
func (t *Tail) CompactionFor(ctx context.Context, c *Chat, agent, key string) (*Compaction, error) {
	id := compactionPrefix(agent) + key
	if t.compaction != nil && t.compaction.id == id {
		return t.compaction, nil
	}
	e, found, err := c.Log().Entry(ctx, id)
	if err != nil || !found {
		return nil, err
	}
	comp, _ := RecoverCompaction(agent, e)
	return comp, nil
}

func (t *Tail) Call(ctx context.Context, c *Chat, id string) (chatlog.Call, bool, error) {
	t.ensureCalls()
	if call, ok := t.calls[id]; ok {
		return call, true, nil
	}
	e, found, err := c.Log().Entry(ctx, id)
	if err != nil || !found {
		return chatlog.Call{}, false, err
	}
	call, ok := e.Data.(chatlog.Call)
	if ok {
		t.calls[id] = call
	}
	return call, ok, nil
}

func (t *Tail) PutCall(id string, call chatlog.Call) {
	t.ensureCalls()
	t.calls[id] = call
}

func (t *Tail) DeleteCall(id string) {
	delete(t.calls, id)
}

func (t *Tail) HasActiveBackground(agentID string) bool {
	prefix := CallID(agentID, "")
	for id, call := range t.calls {
		if strings.HasPrefix(id, prefix) && call.Task != "" && call.Status == chatlog.CallRunning {
			return true
		}
	}
	return false
}

func (t *Tail) Unreturned(agentID string) []string {
	prefix := CallID(agentID, "")
	var ids []string
	for id, call := range t.calls {
		if call.Status == chatlog.CallRunning && strings.HasPrefix(id, prefix) {
			ids = append(ids, id)
		}
	}
	slices.Sort(ids)
	return ids
}

func (t *Tail) ForgetReturned() {
	for id, call := range t.calls {
		if call.Status != chatlog.CallRunning {
			delete(t.calls, id)
		}
	}
}

func (t *Tail) SetCommands(st *Step, id string, harnessID harness.ID, cmds []chatlog.SlashCommand, at int64) bool {
	if slices.Equal(t.commands, cmds) {
		return false
	}
	st.Change(chatlog.Add{ID: id, Data: chatlog.Notice{
		Event:    chatlog.NoticeCommands,
		Commands: &chatlog.SlashCommands{Harness: string(harnessID), Items: cmds},
		At:       at,
	}})
	t.commands = cmds
	return true
}
