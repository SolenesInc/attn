package chat

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/activity"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/statemarker"
	"github.com/victorarias/attn/internal/timeline"
	"github.com/victorarias/attn/internal/transcript"
)

type cursor struct {
	seq    int64
	events int
}

const cursorVersion = "c1"

func (c cursor) String() string { return fmt.Sprintf("%s:%d:%d", cursorVersion, c.seq, c.events) }

func parseCursor(s string) (cursor, error) {
	s = strings.TrimSpace(s)
	if s == "" {
		return cursor{}, nil
	}
	parts := strings.Split(s, ":")
	if len(parts) != 3 || parts[0] != cursorVersion {
		return cursor{}, transcript.ErrInvalidCursor
	}
	seq, seqErr := strconv.ParseInt(parts[1], 10, 64)
	events, eventsErr := strconv.Atoi(parts[2])
	if seqErr != nil || eventsErr != nil || seq < 0 || events < 0 {
		return cursor{}, transcript.ErrInvalidCursor
	}
	return cursor{seq: seq, events: events}, nil
}

func (h *Harness) readable(ref harness.ConversationRef) (*chatlog.Chat, error) {
	if !h.Enabled() || ref.Session == "" || h.host.Sessions().Get(ref.Session) == nil {
		return nil, harness.ErrTranscriptUnavailable
	}
	c, err := h.chat(ref.Session)
	if err != nil {
		return nil, err
	}
	return c.log, nil
}

func (h *Harness) Page(ctx context.Context, ref harness.ConversationRef, opts transcript.PageOptions) (transcript.EventPage, error) {
	log, err := h.readable(ref)
	if err != nil {
		return transcript.EventPage{}, err
	}
	return page(ctx, log, opts)
}

func page(ctx context.Context, log *chatlog.Chat, opts transcript.PageOptions) (transcript.EventPage, error) {
	limit := opts.Limit
	if limit <= 0 {
		limit = PageSize
	}
	if opts.Forward {
		return pageForward(ctx, log, opts.Cursor, opts.Query, limit)
	}
	return pageBackward(ctx, log, opts.Cursor, opts.Query, limit)
}

func pageForward(ctx context.Context, log *chatlog.Chat, at, query string, limit int) (transcript.EventPage, error) {
	from, err := parseCursor(at)
	if err != nil {
		return transcript.EventPage{}, err
	}
	out := transcript.EventPage{Events: []transcript.Event{}, NextCursor: strings.TrimSpace(at), AtEnd: true}
	newest, err := newestSeq(ctx, log)
	if err != nil || newest == 0 {
		return out, err
	}
	needle := strings.ToLower(query)
	endCursor := out.NextCursor
	for seq := from.seq; ; {
		read, err := log.From(ctx, seq, PageSize)
		if err != nil {
			return transcript.EventPage{}, err
		}
		for _, e := range read.Entries {
			events, open, err := readEvents(ctx, log, e, e.Seq == newest)
			if err != nil {
				return transcript.EventPage{}, err
			}
			skip := 0
			if e.Seq == from.seq {
				if from.events > len(events) {
					return transcript.EventPage{}, transcript.ErrInvalidCursor
				}
				skip = from.events
			}
			for i := skip; i < len(events); i++ {
				if !transcript.MatchesQuery(events[i], needle) {
					continue
				}
				if len(out.Events) >= limit {
					out.NextCursor = cursor{seq: e.Seq, events: i}.String()
					out.AtEnd = false
					return out, nil
				}
				out.Events = append(out.Events, events[i])
				out.NextCursor = events[i].Cursor
			}
			endCursor = cursor{seq: e.Seq, events: len(events)}.String()
			if open {
				out.NextCursor = endCursor
				return out, nil
			}
		}
		if len(read.Entries) < PageSize {
			out.NextCursor = endCursor
			return out, nil
		}
		seq = read.Entries[len(read.Entries)-1].Seq + 1
	}
}

func pageBackward(ctx context.Context, log *chatlog.Chat, before, query string, limit int) (transcript.EventPage, error) {
	hasBefore := strings.TrimSpace(before) != ""
	var bound cursor
	if hasBefore {
		var err error
		bound, err = parseCursor(before)
		if err != nil {
			return transcript.EventPage{}, err
		}
	}
	newest, err := newestSeq(ctx, log)
	if err != nil {
		return transcript.EventPage{}, err
	}
	if newest == 0 {
		if hasBefore {
			return transcript.EventPage{}, transcript.ErrCursorPastEnd
		}
		return transcript.EventPage{Events: []transcript.Event{}, AtEnd: true, AtStart: true}, nil
	}
	if hasBefore && bound.seq > newest {
		return transcript.EventPage{}, transcript.ErrCursorPastEnd
	}
	out := transcript.EventPage{Events: []transcript.Event{}, AtEnd: !hasBefore}
	pageBefore := int64(0)
	if hasBefore {
		switch {
		case bound.events > 0:
			pageBefore = bound.seq + 1
		case bound.seq <= 1:
			out.AtStart = true
			return out, nil
		default:
			pageBefore = bound.seq
		}
	}
	needle := strings.ToLower(query)
	headSet := false
	for {
		read, err := log.Page(ctx, pageBefore, PageSize)
		if err != nil {
			return transcript.EventPage{}, err
		}
		if len(read.Entries) == 0 {
			out.AtStart = true
			out.BeforeCursor = ""
			return out, nil
		}
		for i := len(read.Entries) - 1; i >= 0; i-- {
			e := read.Entries[i]
			events, open, err := readEvents(ctx, log, e, e.Seq == newest)
			if err != nil {
				return transcript.EventPage{}, err
			}
			if !hasBefore && (!headSet || open) {
				out.NextCursor = cursor{seq: e.Seq, events: len(events)}.String()
				headSet = true
			}
			end := len(events)
			if hasBefore && e.Seq == bound.seq {
				if bound.events > len(events) {
					return transcript.EventPage{}, transcript.ErrInvalidCursor
				}
				end = bound.events
			}
			for j := end - 1; j >= 0; j-- {
				if !transcript.MatchesQuery(events[j], needle) {
					continue
				}
				if len(out.Events) >= limit {
					out.AtStart = false
					return out, nil
				}
				out.Events = append(out.Events, events[j])
				out.BeforeCursor = cursor{seq: e.Seq, events: j}.String()
			}
		}
		if len(read.Entries) < PageSize {
			out.AtStart = true
			out.BeforeCursor = ""
			return out, nil
		}
		pageBefore = read.Entries[0].Seq
		if pageBefore <= 1 {
			out.AtStart = true
			out.BeforeCursor = ""
			return out, nil
		}
	}
}

func newestSeq(ctx context.Context, log *chatlog.Chat) (int64, error) {
	read, err := log.Page(ctx, 0, 1)
	if err != nil || len(read.Entries) == 0 {
		return 0, err
	}
	return read.Entries[0].Seq, nil
}

func readEvents(ctx context.Context, log *chatlog.Chat, e chatlog.Entry, newest bool) ([]transcript.Event, bool, error) {
	over := false
	if call, ok := e.Data.(chatlog.Call); ok && call.Status == chatlog.CallRunning {
		var err error
		if over, err = log.EndsAfter(ctx, e.Seq); err != nil {
			return nil, false, err
		}
	}
	events, open := entryEvents(log, e, newest, over)
	return events, open, nil
}

func entryEvents(log *chatlog.Chat, e chatlog.Entry, newest, over bool) ([]transcript.Event, bool) {
	var events []transcript.Event
	open := false
	switch d := e.Data.(type) {
	case chatlog.User:
		events = append(events, transcript.Event{Timestamp: stamp(d.At), Kind: transcript.EventKindUser, Role: "user", Text: Written(log, d.Text, d.Pictures)})
	case chatlog.Attn:
		events = append(events, transcript.Event{Timestamp: stamp(d.At), Kind: transcript.EventKindAttn, Role: "attn", Text: d.Text})
	case chatlog.Assistant:
		if open = newest; !open && !chatlog.IsTakenBack(d) {
			events = append(events, transcript.Event{Timestamp: stamp(d.At), Kind: transcript.EventKindAssistant, Role: "assistant", Text: d.Text})
		}
	case chatlog.Reasoning:
		if open = newest; !open && !chatlog.IsTakenBack(d) {
			events = append(events, transcript.Event{Timestamp: stamp(d.At), Kind: transcript.EventKindThinking, Role: "assistant", Text: d.Text})
		}
	case chatlog.Call:
		open = d.Status == chatlog.CallRunning && !over
		if len(d.Input) > 0 || !open {
			events = append(events, transcript.Event{Timestamp: stamp(d.Started), Kind: transcript.EventKindToolCall, ToolName: d.Name, ToolCallID: e.ID, Text: callInput(d)})
		}
		if !open {
			events = append(events, transcript.Event{Timestamp: stamp(d.Ended), Kind: transcript.EventKindToolResult, ToolName: d.Name, ToolCallID: e.ID, Text: d.Output.Text, IsError: d.Status != chatlog.CallDone})
		}
	case chatlog.Notice:
		if d.Compaction != nil {
			if open = d.Compacting(); !open {
				events = append(events, transcript.Event{Timestamp: stamp(d.At), Kind: transcript.EventKindCompaction, Text: timeline.CompactionLine(d.Event, *d.Compaction)})
			}
		} else if d.Event == chatlog.NoticeCompacted && d.Text != "" {
			events = append(events, transcript.Event{Timestamp: stamp(d.At), Kind: transcript.EventKindCompaction, Text: d.Text})
		}
	case chatlog.Card:
		events = append(events, transcript.Event{Timestamp: stamp(d.At), Kind: transcript.EventKindCard, Text: d.Text})
	case chatlog.End:
		if d.Outcome == chatlog.Failed || d.Outcome == chatlog.CutShort {
			events = append(events, transcript.Event{Timestamp: stamp(d.At), Kind: transcript.EventKindError, Text: endText(d)})
		}
	}
	events = transcript.Shown(events)
	for i := range events {
		events[i].Cursor = cursor{seq: e.Seq, events: i + 1}.String()
	}
	return events, open
}

func callInput(c chatlog.Call) string {
	if text := transcript.RenderJSON(c.Input); text != "" {
		return text
	}
	if c.Subject != "" {
		return c.Subject
	}
	return c.Title
}

func endText(e chatlog.End) string {
	if why := e.Why(); why != "" {
		return why
	}
	return "the run ended " + string(e.Outcome)
}

func stamp(ms int64) string {
	if ms <= 0 {
		return ""
	}
	return time.UnixMilli(ms).UTC().Format(time.RFC3339Nano)
}

func (h *Harness) LastReply(ctx context.Context, ref harness.ConversationRef, max int) (string, error) {
	log, err := h.readable(ref)
	if err != nil {
		return "", nil
	}
	last, ok, err := log.LastSaid(ctx, func(string) bool { return false })
	if err != nil || !ok {
		return "", err
	}
	reply := statemarker.Strip(last.Data.(chatlog.Assistant).Text)
	if runes := []rune(reply); len(runes) > max {
		reply = string(runes[len(runes)-max:])
	}
	return reply, nil
}

func (h *Harness) Window(ctx context.Context, ref harness.ConversationRef) (harness.AssistantWindow, bool) {
	log, err := h.readable(ref)
	if err != nil {
		return harness.AssistantWindow{}, false
	}
	read, err := log.Page(ctx, 0, PageSize+1)
	if err != nil {
		return harness.AssistantWindow{}, false
	}
	window := transcript.NewAnnotatableWindow()
	entries := read.Entries
	if len(entries) > PageSize {
		window.MarkPrefixOmitted()
		entries = entries[1:]
	}
	newest := int64(0)
	if len(entries) > 0 {
		newest = entries[len(entries)-1].Seq
	}
	entries, _ = chatlog.WithoutSilentRuns(entries)
	if entries, err = withoutFoldedTexts(ctx, log, entries); err != nil {
		return harness.AssistantWindow{}, false
	}
	for _, e := range entries {
		events, _ := entryEvents(log, e, e.Seq == newest, false)
		window.Apply(events)
	}
	messages, report := window.Snapshot()
	return harness.AssistantWindow{Status: protocol.SessionMessageWindowStatusReady, Messages: messages, Report: report}, true
}

// withoutFoldedTexts takes the newest entries of the chat.
func withoutFoldedTexts(ctx context.Context, log *chatlog.Chat, entries []chatlog.Entry) ([]chatlog.Entry, error) {
	texts, err := log.OpenTexts(ctx)
	if err != nil {
		return nil, err
	}
	var kept []chatlog.Entry
	for _, e := range slices.Backward(entries) {
		if _, end := e.Data.(chatlog.End); end {
			if texts, err = log.TextsUntil(ctx, e); err != nil {
				return nil, err
			}
		}
		if e.Data.Kind() != chatlog.KindAssistant || texts.Message(e) {
			kept = append(kept, e)
		}
	}
	slices.Reverse(kept)
	return kept, nil
}

func (h *Harness) Activity(ctx context.Context, ref harness.ConversationRef, kind, at string) (protocol.TranscriptActivityResult, error) {
	var result protocol.TranscriptActivityResult
	log, err := h.readable(ref)
	if err != nil {
		return result, nil
	}
	switch kind {
	case "head":
		read, err := log.Page(ctx, 0, PageSize)
		if err != nil || len(read.Entries) == 0 {
			return result, nil
		}
		result.Available = true
		for i, e := range read.Entries {
			events, open, err := readEvents(ctx, log, e, i == len(read.Entries)-1)
			if err != nil {
				return protocol.TranscriptActivityResult{}, err
			}
			result.Head = protocol.Ptr(cursor{seq: e.Seq, events: len(events)}.String())
			if open {
				break
			}
		}
	case "modified":
		read, err := log.Page(ctx, 0, 1)
		if err != nil || len(read.Entries) == 0 {
			return result, nil
		}
		result.Available = true
		result.ModifiedAt = protocol.Ptr(time.UnixMilli(changedAt(read.Entries[0].Data)).UTC().Format(time.RFC3339Nano))
	case "events":
		result.Available = true
		window, err := activity.ReadPages(at, func(at string, limit int) (transcript.EventPage, error) {
			return pageForward(ctx, log, at, "", limit)
		})
		if err != nil {
			kind := transcript.ReadErrorKind(err)
			if errors.Is(err, activity.ErrDeltaTooLarge) {
				kind = "delta_too_large"
			}
			result.ErrorKind, result.Error = protocol.Ptr(protocol.MonitorReadErrorKind(kind)), protocol.Ptr(err.Error())
			return result, nil
		}
		encoded, err := json.Marshal(window)
		if err != nil {
			return result, err
		}
		result.Window = protocol.Ptr(string(encoded))
	default:
		return result, fmt.Errorf("unknown transcript activity read %q", kind)
	}
	return result, nil
}

func changedAt(data chatlog.Data) int64 {
	switch d := data.(type) {
	case chatlog.User:
		return d.At
	case chatlog.Attn:
		return d.At
	case chatlog.Assistant:
		return d.At
	case chatlog.Reasoning:
		return d.At
	case chatlog.Call:
		return max(d.Started, d.Ended)
	case chatlog.Notice:
		return d.At
	case chatlog.End:
		return d.At
	case chatlog.Card:
		return d.At
	}
	return 0
}
