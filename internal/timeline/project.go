package timeline

import (
	"encoding/json"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/protocol"
)

type Options struct {
	Work string
	Over bool
	Live bool
}

type placed struct {
	row     any
	id      string
	seq     int64
	end     bool
	folds   bool
	call    *chatlog.Call
	began   int64
	endedAt int64
}

func Rows(entries []chatlog.Entry, o Options) []Row {
	rows, made := fold(place(entries, o), o.Over)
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

func place(entries []chatlog.Entry, o Options) []placed {
	lastEnd := -1
	for i, e := range entries {
		if _, ok := e.Data.(chatlog.End); ok {
			lastEnd = i
		}
	}
	silent := silentTurns(entries, o.Over)
	items := make([]placed, 0, len(entries))
	for i, e := range entries {
		if silent[i] {
			continue
		}
		runOver := o.Over || i < lastEnd
		streaming := o.Live && i == len(entries)-1 && !runOver && !chatlog.Posted(e.Data)
		p := placed{id: e.ID, seq: e.Seq}
		switch d := e.Data.(type) {
		case chatlog.User:
			if label, ok := RoutineNoteLabel(d.Input, d.Text); ok {
				p.row = protocol.ChatNoticeRow{Tag: "notice", ID: e.ID, Entry: int(e.Seq), Event: protocol.ChatNoticeEventContinued, Text: label}
				break
			}
			p.row = protocol.ChatUserRow{Tag: "user", ID: e.ID, Entry: int(e.Seq), Author: author(&d.Author), Text: d.Text, At: nonzero(d.At)}
		case chatlog.Assistant:
			p.row = protocol.ChatAssistantRow{Tag: "assistant", ID: e.ID, Entry: nonzero(e.Seq), Text: d.Text, Streaming: truthy(streaming), At: nonzero(d.At)}
			p.began = d.At
		case chatlog.Reasoning:
			p.row = protocol.ChatReasoningRow{Tag: "reasoning", ID: e.ID, Entry: nonzero(e.Seq), Text: d.Text, Streaming: truthy(streaming), At: nonzero(d.At)}
			p.folds, p.began = true, d.At
		case chatlog.Call:
			p.row = callRow(e, d, runOver)
			p.folds, p.call, p.began, p.endedAt = true, &d, d.Started, d.Ended
		case chatlog.Notice:
			if d.Quiet() {
				continue
			}
			p.row = noticeRow(e, d)
		case chatlog.End:
			items = append(items, placed{id: e.ID, seq: e.Seq, end: true})
			if d.Outcome == chatlog.Answered {
				continue
			}
			p.row = protocol.ChatEndRow{Tag: "end", ID: e.ID, Entry: int(e.Seq), Outcome: protocol.ChatRunOutcome(d.Outcome), Message: optional(endMessage(d)), Reason: optional(d.Reason)}
		default:
			continue
		}
		items = append(items, p)
	}
	return items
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
		Subject: optional(subject),
		Summary: optional(summary),
		Status:  protocol.ChatCallStatus(status),
		Diff:    presentDiff(d.Diff),
		Output:  presentOutput(d.Tool, d.Output, status),
	}
	if d.Ended != 0 && d.Ended >= d.Started {
		row.Ms = nonzero(d.Ended - d.Started)
	}
	return row
}

var noticeWords = map[chatlog.NoticeEvent]string{
	chatlog.NoticeInterrupted: "interrupted",
	chatlog.NoticeContinued:   "continued",
	chatlog.NoticeModel:       "switched the model",
	chatlog.NoticeCompacted:   "compacted the context",
}

func noticeRow(e chatlog.Entry, d chatlog.Notice) protocol.ChatNoticeRow {
	text := d.Text
	if text == "" {
		text = noticeWords[d.Event]
		if d.Author != nil && d.Author.Name != "" {
			text = d.Author.Name + " " + text
		}
	}
	row := protocol.ChatNoticeRow{Tag: "notice", ID: e.ID, Entry: int(e.Seq), Event: protocol.ChatNoticeEvent(d.Event), Author: author(d.Author), Text: text, RequestID: optional(d.RequestID)}
	for _, w := range d.Withdrawn {
		row.Withdrawn = append(row.Withdrawn, protocol.ChatWithdrawnInput{Input: optional(w.Input), Author: protocol.ChatAuthor{ID: w.Author.ID, Name: w.Author.Name}, Text: w.Text})
	}
	return row
}

func endMessage(d chatlog.End) string {
	if d.Message != "" || d.Outcome != chatlog.CutShort {
		return d.Message
	}
	return "the agent stopped before it answered"
}

func RoutineNoteLabel(input, text string) (string, bool) {
	if !strings.HasPrefix(input, "routine-note/") && !strings.HasPrefix(input, "worker-note/") {
		return "", false
	}
	first, _, _ := strings.Cut(text, "\n")
	first = strings.Replace(first, "From your routine", "From the routine", 1)
	first = strings.Replace(first, "From your worker", "From worker", 1)
	return strings.TrimSuffix(first, "."), true
}

const quietMarker = "NO_REPLY"

func silentTurns(entries []chatlog.Entry, over bool) map[int]bool {
	hidden := map[int]bool{}
	for i, e := range entries {
		switch d := e.Data.(type) {
		case chatlog.Assistant:
			if d.Posted && strings.HasPrefix(e.ID, "post/wanswer/") {
				hidden[i] = true
			}
			if !d.Posted && strings.TrimSpace(d.Text) == quietMarker {
				hidden[i] = true
			}
		case chatlog.User:
			if !strings.HasPrefix(d.Input, "worker-note/") {
				continue
			}
			said, ended, j := "", over, i+1
		turn:
			for ; j < len(entries); j++ {
				switch next := entries[j].Data.(type) {
				case chatlog.Assistant:
					if !next.Posted {
						said += next.Text
					}
				case chatlog.User:
					break turn
				case chatlog.End:
					ended = true
					break turn
				}
			}
			said = strings.TrimSpace(said)
			if said != quietMarker && !(said == "" && ended) && !(!ended && strings.HasPrefix(quietMarker, said)) {
				continue
			}
			for k := i; k < j && k < len(entries); k++ {
				if a, ok := entries[k].Data.(chatlog.Assistant); ok && a.Posted {
					continue
				}
				hidden[k] = true
			}
		}
	}
	return hidden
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
			if items[i].end {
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
		calls := 0
		for _, p := range stretch {
			if p.call != nil {
				calls++
			}
		}
		if calls < 2 {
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
		work := workRow(stretch)
		rows = append(rows, placed{row: work, id: work.ID, seq: stretch[0].seq})
		made[work.ID] = stretch
		i = end
	}
	return rows, made
}

func workRow(stretch []placed) protocol.ChatWorkRow {
	kinds := map[string]int{}
	files := map[string]bool{}
	var began, ended int64
	for _, p := range stretch {
		if p.call == nil {
			continue
		}
		kinds[string(p.call.Tool)]++
		if p.call.Tool == chatlog.ToolEdit && p.call.Subject != "" {
			files[p.call.Subject] = true
		}
		if began == 0 {
			began = p.began
		}
		ended = max(ended, p.began, p.endedAt)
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
