package timeline

import (
	"cmp"
	"encoding/json"
	"math"
	"slices"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/protocol"
)

type Options struct {
	Work string
	Over bool
	Live bool
	run  runStart
	// hides is what a person does not see of the run that the entries end inside.
	hides hiding
	// tail is what the texts of that run are told of beyond the entries.
	tail chatlog.Texts
}

type hiding int

const (
	hidesNothing hiding = iota
	hidesWords
	hidesAll
)

func hidden(speech chatlog.Speech) hiding {
	switch {
	case speech.Waits():
		return hidesAll
	case speech.HoldsWords():
		return hidesWords
	}
	return hidesNothing
}

func (h hiding) shown(run []chatlog.Entry) []chatlog.Entry {
	switch h {
	case hidesAll:
		return chatlog.Shown(run)
	case hidesWords:
		return slices.DeleteFunc(slices.Clone(run), func(e chatlog.Entry) bool { return e.Data.Kind() == chatlog.KindAssistant })
	}
	return run
}

type runStart struct {
	entry  int64
	at     int64
	speech chatlog.Speech
	texts  chatlog.Texts
}

func (r *runStart) learn(e chatlog.Entry) {
	if _, end := e.Data.(chatlog.End); end {
		*r = runStart{}
		return
	}
	if r.entry == 0 && chatlog.InRun(e.Data) {
		r.entry, r.at = e.Seq, startedAt(e.Data)
	}
	r.speech.Hear(e.Data)
	r.texts.Hear(e)
}

// shown leaves out the entries of the runs that show nothing.
func shown(entries []chatlog.Entry, hides hiding) []chatlog.Entry {
	open := 0
	for i, e := range entries {
		if _, end := e.Data.(chatlog.End); end {
			open = i + 1
		}
	}
	kept, _ := chatlog.WithoutSilentRuns(entries[:open])
	return append(kept, hides.shown(entries[open:])...)
}

func (r runStart) lasted(end int64) *int {
	if r.at == 0 || end < r.at {
		return nil
	}
	return nonzero(end - r.at)
}

type placed struct {
	row     any
	id      string
	seq     int64
	end     bool
	message bool
	folds   bool
	text    bool
	call    *chatlog.Call
	began   int64
	endedAt int64
}

func Rows(entries []chatlog.Entry, o Options) []Row {
	items, held := place(shown(entries, o.hides), o)
	rows, made := fold(items, o.Over || o.Work != "")
	for parent, calls := range held {
		made[parent] = calls
	}
	if o.Work != "" {
		rows = made[o.Work]
	}
	out := make([]Row, 0, len(rows))
	for _, p := range rows {
		raw, err := json.Marshal(p.row)
		if err != nil {
			continue
		}
		out = append(out, Row{ID: p.id, JSON: raw})
	}
	return out
}

// place makes each entry's row. A call that another call made, as a subagent's do, is held under that call when that
// call is among the entries. Otherwise it is a row of its own while it waits on the person's answer, and no row at all
// once it does not.
func place(entries []chatlog.Entry, o Options) (items []placed, held map[string][]placed) {
	lastEnd, newest := -1, -1
	for i, e := range entries {
		switch e.Data.(type) {
		case chatlog.End:
			lastEnd, newest = i, i
		case chatlog.Card:
		default:
			newest = i
		}
	}
	var cards []placed
	parents := map[string]*protocol.ChatCallRow{}
	held = map[string][]placed{}
	items = make([]placed, 0, len(entries))
	next := o.run
	shows := messages(entries, o)
	for i, e := range entries {
		run := next
		next.learn(e)
		if chatlog.IsTakenBack(e.Data) {
			continue
		}
		runOver := o.Over || i < lastEnd
		streaming := o.Live && i == newest && !runOver
		p := placed{id: e.ID, seq: e.Seq}
		switch d := e.Data.(type) {
		case chatlog.User:
			p.row = protocol.ChatUserRow{Tag: "user", ID: e.ID, Entry: int(e.Seq), Author: author(&d.Author), Text: cmp.Or(d.Shown, d.Text), Pictures: d.Pictures, Ask: optional(d.Ask), At: nonzero(d.At)}
			p.message, p.began = true, d.At
		case chatlog.Attn:
			p.row = protocol.ChatAttnRow{Tag: "attn", ID: e.ID, Entry: int(e.Seq), From: d.From, Text: d.Text, At: nonzero(d.At)}
			p.message, p.began = true, d.At
		case chatlog.Assistant:
			p.row = protocol.ChatAssistantRow{Tag: "assistant", ID: e.ID, Entry: nonzero(e.Seq), Text: d.Text, Streaming: truthy(streaming), At: nonzero(d.At)}
			p.message, p.text, p.folds, p.began = shows[i], !shows[i], !shows[i], d.At
			if p.text && !chatlog.HasWords(d.Text) {
				continue
			}
		case chatlog.Reasoning:
			p.row = protocol.ChatReasoningRow{Tag: "reasoning", ID: e.ID, Entry: nonzero(e.Seq), Text: d.Text, Streaming: truthy(streaming), At: nonzero(d.At)}
			p.folds, p.began = true, d.At
		case chatlog.Call:
			row := callRow(e, d, runOver)
			p.row, p.call, p.began, p.endedAt = &row, &d, d.Started, d.Ended
			if parent := parents[d.Parent]; parent != nil {
				held[d.Parent] = append(held[d.Parent], p)
				holdCall(parent, d, e.Seq)
				continue
			}
			if d.Parent != "" && !waits(d) {
				continue
			}
			p.folds = row.Status != protocol.ChatCallStatusRunning
			parents[e.ID] = &row
		case chatlog.Notice:
			if d.Quiet() {
				continue
			}
			p.row, p.began = noticeRow(e, d), d.At
		case chatlog.Card:
			p.row = protocol.ChatCardRow{Tag: "card", ID: e.ID, Entry: int(e.Seq), Module: d.Module, Screen: d.Screen, Subject: subject(d.Subject), Text: d.Text, At: nonzero(d.At)}
			p.began = d.At
			if d.Run != "" {
				cards = append(cards, p)
				continue
			}
		case chatlog.End:
			items = append(items, placed{id: e.ID, seq: e.Seq, end: true, began: d.At})
			switch {
			case d.Outcome != chatlog.Answered:
				p.row = protocol.ChatEndRow{Tag: "end", ID: e.ID, Entry: int(e.Seq), Outcome: protocol.ChatRunOutcome(d.Outcome), Message: optional(endMessage(d)), Reason: optional(d.Reason), NotStarted: truthy(d.NotStarted), Harness: optional(d.Harness), RateLimit: rateLimit(d.RateLimit), At: nonzero(d.At), Ms: run.lasted(d.At)}
				items = append(items, p)
			case run.entry != 0:
				p.row = protocol.ChatTurnRow{Tag: "turn", ID: e.ID, Entry: int(e.Seq), At: nonzero(d.At), Ms: run.lasted(d.At)}
				items = append(items, p)
			}
			items, cards = append(items, cards...), nil
			continue
		default:
			continue
		}
		items = append(items, p)
	}
	items = append(items, cards...)
	for i := range items {
		if row, ok := items[i].row.(*protocol.ChatCallRow); ok && row.Calls != nil {
			items[i].folds = false
		}
	}
	return items, held
}

// messages tells for each entry whether it is a text that shows as a message, by its whole run.
func messages(entries []chatlog.Entry, o Options) []bool {
	shows := make([]bool, len(entries))
	texts, start := o.run.texts, 0
	runTo := func(end int) {
		for i := start; i < end; i++ {
			shows[i] = texts.Message(entries[i])
		}
		texts, start = chatlog.Texts{}, end
	}
	for i, e := range entries {
		texts.Hear(e)
		if _, end := e.Data.(chatlog.End); end {
			runTo(i + 1)
		}
	}
	texts.Join(o.tail)
	runTo(len(entries))
	return shows
}

func waits(d chatlog.Call) bool {
	return d.Approval != nil && d.Approval.State == chatlog.ApprovalWaiting
}

func holdCall(parent *protocol.ChatCallRow, d chatlog.Call, seq int64) {
	if parent.Calls == nil {
		parent.Calls = protocol.RecordInt32{}
	}
	n, _ := parent.Calls[string(d.Tool)].(int)
	parent.Calls[string(d.Tool)] = n + 1
	parent.To = nonzero(seq)
	if waits(d) {
		parent.Waiting = protocol.Ptr(protocol.Deref(parent.Waiting) + 1)
	}
}

func callRow(e chatlog.Entry, d chatlog.Call, runOver bool) protocol.ChatCallRow {
	status := d.Status
	if status == chatlog.CallRunning && runOver {
		status = chatlog.CallInterrupted
	}
	subject := oneLine(d.Subject)
	summary := oneLine(d.Title)
	if summary == subject {
		summary = ""
	}
	row := protocol.ChatCallRow{
		Tag:     "call",
		ID:      e.ID,
		Entry:   int(e.Seq),
		Kind:    protocol.ChatToolKind(d.Tool),
		Name:    d.Name,
		Server:  optional(d.Server),
		Subject: optional(subject),
		Summary: optional(summary),
		Command: presentCommand(d.Tool, d.Subject, subject),
		Status:  protocol.ChatCallStatus(status),
		Diff:    presentDiff(d.Diff),
		Output:  presentOutput(d.Tool, d.Output, status),
	}
	if d.Ended != 0 && d.Ended >= d.Started {
		row.Ms = nonzero(d.Ended - d.Started)
	}
	row.Approval = presentApproval(d.Approval, d.Subject)
	return row
}

func presentApproval(a *chatlog.Approval, subject string) *protocol.ChatCallApproval {
	if a == nil {
		return nil
	}
	shown := &protocol.ChatCallApproval{State: protocol.ChatCallApprovalState(a.State), Rule: a.Rule, Words: optional(a.Words), Reason: optional(a.Reason)}
	switch a.Choice {
	case chatlog.ChoiceNow, chatlog.ChoiceSession, chatlog.ChoiceAlways, chatlog.ChoiceRefuse:
		shown.Choice = protocol.Ptr(protocol.ChatApprovalChoice(a.Choice))
	}
	if a.State == chatlog.ApprovalWaiting {
		shown.Command = optional(subject)
	}
	if a.State == chatlog.ApprovalWaiting && len(a.Choices) > 0 {
		shown.Commands, shown.Choices, shown.Pick = a.Commands, a.Choices, protocol.Ptr(a.Pick)
	}
	return shown
}

var noticeWords = map[chatlog.NoticeEvent]string{
	chatlog.NoticeInterrupted: "interrupted",
	chatlog.NoticeContinued:   "continued",
	chatlog.NoticeModel:       "switched the model",
	chatlog.NoticeCompacted:   "compacted the context",
}

func noticeRow(e chatlog.Entry, d chatlog.Notice) protocol.ChatNoticeRow {
	text := d.Text
	if d.Compaction != nil {
		text = CompactionLine(d.Event, *d.Compaction)
	}
	if text == "" {
		text = noticeWords[d.Event]
		if d.Author != nil && d.Author.Name != "" {
			text = d.Author.Name + " " + text
		}
	}
	row := protocol.ChatNoticeRow{Tag: "notice", ID: e.ID, Entry: int(e.Seq), Event: protocol.ChatNoticeEvent(d.Event), Author: author(d.Author), Text: text, At: nonzero(d.At), RequestID: optional(d.RequestID)}
	for _, w := range d.Withdrawn {
		row.Withdrawn = append(row.Withdrawn, protocol.ChatWithdrawnInput{Input: optional(w.Input), Author: protocol.ChatAuthor{ID: w.Author.ID, Name: w.Author.Name}, Text: w.Text, Pictures: w.Pictures})
	}
	return row
}

var compactionCause = map[chatlog.CompactTrigger]string{
	chatlog.CompactIdle:    "while idle",
	chatlog.CompactFull:    "when full",
	chatlog.CompactRequest: "on request",
	chatlog.CompactReturn:  "before your message",
}

func CompactionLine(event chatlog.NoticeEvent, c chatlog.Compaction) string {
	cause := compactionCause[c.Trigger]
	switch event {
	case chatlog.NoticeCompacting:
		return "Compacting " + cause + "…"
	case chatlog.NoticeCompactionFailed:
		if c.Message == "" {
			return "Compaction failed"
		}
		return "Compaction failed: " + c.Message
	}
	line := "Compacted " + cause
	switch {
	case c.Before > 0 && c.After > 0:
		line += " · " + tokenCount(c.Before) + " → " + tokenCount(c.After) + " tokens"
	case c.Before > 0:
		line += " · from " + tokenCount(c.Before) + " tokens"
	}
	return line
}

func tokenCount(n int64) string {
	scaled := func(divisor float64, unit string) string {
		v := float64(n) / divisor
		digits := 1
		if v >= 100 || v == math.Trunc(v) {
			digits = 0
		}
		return strings.TrimSuffix(strconv.FormatFloat(v, 'f', digits, 64), ".0") + unit
	}
	switch {
	case n >= 1_000_000_000:
		return scaled(1e9, "b")
	case n >= 1_000_000:
		return scaled(1e6, "m")
	case n >= 1_000:
		return scaled(1e3, "k")
	}
	return strconv.FormatInt(n, 10)
}

func subject(raw json.RawMessage) any {
	if len(raw) == 0 {
		return nil
	}
	return raw
}

func rateLimit(l *chatlog.RateLimit) *protocol.ChatRateLimit {
	if l == nil {
		return nil
	}
	return &protocol.ChatRateLimit{Name: optional(l.Name), ResetsAt: nonzero(l.ResetsAt)}
}

func endMessage(d chatlog.End) string {
	if d.Message != "" || d.Outcome != chatlog.CutShort {
		return d.Message
	}
	return "the agent stopped before it answered"
}

func author(a *chatlog.Author) *protocol.ChatAuthor {
	if a == nil || a.ID == "" && a.Name == "" {
		return nil
	}
	return &protocol.ChatAuthor{ID: a.ID, Name: a.Name}
}

func fold(items []placed, over bool) (rows []placed, made map[string][]placed) {
	settled := len(items)
	if !over {
		settled = -1
		for i := len(items) - 1; i >= 0; i-- {
			if items[i].text {
				settled = i + 1
				break
			}
			if items[i].end || items[i].message {
				settled = i
				break
			}
		}
	}
	made = map[string][]placed{}
	for i := 0; i < len(items); {
		end := i
		for end < settled && items[end].folds {
			end++
		}
		stretch := items[i:end]
		calls, text := 0, false
		for _, p := range stretch {
			if p.call != nil {
				calls++
			}
			text = text || p.text
		}
		if calls < 2 && !text {
			if end == i {
				stretch = items[i : i+1]
				end = i + 1
			}
			for _, p := range stretch {
				if p.row != nil {
					rows = append(rows, p)
				}
			}
			i = end
			continue
		}
		var next int64
		if end < len(items) {
			next = items[end].began
		}
		work := workRow(stretch, text, next)
		rows = append(rows, placed{row: work, id: work.ID, seq: stretch[0].seq})
		made[work.ID] = stretch
		i = end
	}
	return rows, made
}

// workRow lasts from its first call to its last. One that holds a text lasts from its first step until next, when the item
// after it began.
func workRow(stretch []placed, text bool, next int64) protocol.ChatWorkRow {
	kinds := map[string]int{}
	files := map[string]bool{}
	var began, ended int64
	for _, p := range stretch {
		if p.call != nil {
			kinds[string(p.call.Tool)]++
			if p.call.Tool == chatlog.ToolEdit && p.call.Subject != "" {
				files[p.call.Subject] = true
			}
		} else if !text {
			continue
		}
		if began == 0 {
			began = p.began
		}
		ended = max(ended, p.began, p.endedAt)
	}
	if text {
		ended = max(ended, next)
	}
	from := stretch[0].seq
	calls := protocol.RecordInt32{}
	for kind, n := range kinds {
		calls[kind] = n
	}
	row := protocol.ChatWorkRow{Tag: "work", ID: "w" + strconv.FormatInt(from, 10), From: int(from), To: int(stretch[len(stretch)-1].seq), Calls: calls, Files: len(files)}
	if began != 0 && ended >= began {
		row.Ms = nonzero(ended - began)
	}
	return row
}
