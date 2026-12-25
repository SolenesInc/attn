package chat

import (
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
)

type Turn struct {
	Open               bool
	Stopped            bool
	Refused            bool
	Cancelled          bool
	Own                bool
	Compact            chatlog.CompactTrigger
	CompactInput       string
	ReportedCompaction bool
	Turned             bool
	logged             loggedRun
}

type loggedRun struct {
	begun   bool
	stopped bool
}

func (r *loggedRun) observe(e chatlog.Entry) {
	switch d := e.Data.(type) {
	case chatlog.End:
		*r = loggedRun{}
	case chatlog.Notice:
		switch {
		case d.Event == chatlog.NoticeInterrupted:
			r.stopped = true
		case d.Compaction != nil && !r.begun:
			*r = loggedRun{begun: true}
		}
	default:
		if !r.begun && chatlog.InRun(d) {
			*r = loggedRun{begun: true}
		}
	}
}

func (t *Turn) Reopen() {
	t.Open, t.Stopped = true, t.logged.stopped
}

func (t *Turn) Observe(e chatlog.Entry, openOnOutput bool) {
	t.logged.observe(e)
	switch d := e.Data.(type) {
	case chatlog.User:
		t.observeInput(d.Text)
	case chatlog.Attn:
		t.observeInput(d.Text)
	case chatlog.End:
		t.reset()
	case chatlog.Notice:
		if t.Open && d.Event == chatlog.NoticeInterrupted {
			t.Stopped = true
		}
	case chatlog.Assistant, chatlog.Reasoning, chatlog.Call:
		if openOnOutput && !t.Open {
			t.Open, t.Stopped, t.Cancelled, t.Own = true, false, false, true
		}
	}
}

func (t *Turn) observeInput(text string) {
	if !t.Open {
		t.Open, t.Stopped, t.Cancelled, t.Own = true, false, false, false
	}
	if IsCompactCommand(text) {
		t.Compact = chatlog.CompactRequest
	} else {
		t.Compact = ""
	}
}

func handed(in chatlog.Input, held bool, at int64) chatlog.Add {
	id := chatlog.HandedEntry + in.ID
	if in.From != nil {
		return chatlog.Add{ID: id, Data: chatlog.Attn{Input: in.ID, From: *in.From, Text: in.Text, Held: held, At: at}}
	}
	return chatlog.Add{ID: id, Data: chatlog.User{Input: in.ID, Author: in.Author, Text: in.Text, Pictures: in.Pictures, Ask: in.Ask, Shown: in.Shown, At: at}}
}

func (t *Turn) Begin(st *Step, in chatlog.Input, at int64) (chatlog.Entry, bool) {
	var added chatlog.Entry
	var hasEntry bool
	if in.Compact == "" {
		add := handed(in, in.From != nil && st.inBotChat(), at)
		st.Change(add)
		added, hasEntry = chatlog.Entry{ID: add.ID, Data: add.Data}, true
	}
	if !t.Open {
		t.Open, t.Stopped, t.Cancelled, t.Own = true, false, false, false
	}
	if in.Compact != "" {
		t.Compact, t.CompactInput = in.Compact, in.ID
	} else if IsCompactCommand(in.Text) {
		t.Compact, t.CompactInput = chatlog.CompactRequest, ""
	} else {
		t.Compact, t.CompactInput = "", ""
	}
	t.ReportedCompaction = false
	if in.Compact != chatlog.CompactIdle {
		t.Turned = true
	}
	return added, hasEntry
}

func (t *Turn) BeginOwn(idleCompact bool) {
	if !t.Open {
		t.Open, t.Stopped, t.Cancelled, t.Own = true, false, false, true
		if !idleCompact {
			t.Turned = true
		}
	}
}

func (t *Turn) Finish(st *Step, id string, end chatlog.End, at int64, harnessID harness.ID, quiet bool) chatlog.Entry {
	end.At, end.Harness, end.Shows = at, string(harnessID), st.Applied.Shows
	st.Change(chatlog.Add{ID: id, Data: end})
	t.reset()
	if !quiet {
		t.Turned = true
	}
	return chatlog.Entry{ID: id, Data: end}
}

func (t *Turn) Cancel(st *Step, stored []chatlog.Input, cancelHolds func(), sendCancel func() (bool, error)) (bool, error) {
	if !t.Open {
		return false, nil
	}
	if interrupt := FirstInterrupt(stored); interrupt != nil && !t.Stopped {
		st.Change(chatlog.Add{ID: "stop/" + interrupt.ID, Data: chatlog.Notice{Event: chatlog.NoticeInterrupted, Author: &interrupt.Author, At: st.Now()}})
		t.Stopped = true
	}
	if !t.Stopped && !st.Stopping() {
		return false, nil
	}
	t.Stopped = true
	if cancelHolds != nil {
		cancelHolds()
	}
	if !t.Cancelled {
		sent, err := sendCancel()
		if err != nil {
			return true, err
		}
		if sent {
			t.Cancelled = true
		}
	}
	return true, nil
}

func (t *Turn) TakeTurned() bool {
	turned := t.Turned
	t.Turned = false
	return turned
}

func (t *Turn) reset() {
	t.Open = false
	t.Stopped = false
	t.Refused = false
	t.Cancelled = false
	t.Own = false
	t.Compact = ""
	t.CompactInput = ""
	t.ReportedCompaction = false
}

func HasWork(stored []chatlog.Input) bool {
	for _, in := range stored {
		if in.Compact != chatlog.CompactIdle {
			return true
		}
	}
	return false
}

func OnlyIdleCompact(stored []chatlog.Input) bool { return len(stored) > 0 && !HasWork(stored) }
