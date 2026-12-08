package acp

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strconv"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/activity"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/statemarker"
	"github.com/victorarias/attn/internal/transcript"
)

// cursor is how far a transcript read got: the entry at seq, of which it read the first events events.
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

// readable is the log of a chat attn runs, for a reader of its conversation.
func (h *Harness) readable(ref harness.ConversationRef) (*chatlog.Chat, error) {
	if !h.enabled() || ref.Session == "" || h.host.Sessions().Get(ref.Session) == nil {
		return nil, harness.ErrTranscriptUnavailable
	}
	c, err := h.chat(ref.Session)
	if err != nil {
		return nil, err
	}
	return c.log, nil
}

func (h *Harness) Page(ctx context.Context, ref harness.ConversationRef, at string, limit int) (transcript.EventPage, error) {
	log, err := h.readable(ref)
	if err != nil {
		return transcript.EventPage{}, err
	}
	return page(ctx, log, at, limit)
}

// page reads the events after at, up to the first entry that can still show more, so each event is read once.
func page(ctx context.Context, log *chatlog.Chat, at string, limit int) (transcript.EventPage, error) {
	from, err := parseCursor(at)
	if err != nil {
		return transcript.EventPage{}, err
	}
	out := transcript.EventPage{Events: []transcript.Event{}, NextCursor: strings.TrimSpace(at), AtEnd: true}
	newest, err := newestSeq(ctx, log)
	if err != nil || newest == 0 {
		return out, err
	}
	for seq := from.seq; ; {
		read, err := log.From(ctx, seq, pageSize)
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
			if room := limit - len(out.Events); len(events)-skip > room {
				out.Events = append(out.Events, events[skip:skip+room]...)
				out.NextCursor, out.AtEnd = cursor{seq: e.Seq, events: skip + room}.String(), false
				return out, nil
			}
			out.Events = append(out.Events, events[skip:]...)
			out.NextCursor = cursor{seq: e.Seq, events: len(events)}.String()
			if open {
				return out, nil
			}
		}
		if len(read.Entries) < pageSize {
			return out, nil
		}
		seq = read.Entries[len(read.Entries)-1].Seq + 1
	}
}

func newestSeq(ctx context.Context, log *chatlog.Chat) (int64, error) {
	read, err := log.Page(ctx, 0, 1)
	if err != nil || len(read.Entries) == 0 {
		return 0, err
	}
	return read.Entries[0].Seq, nil
}

// readEvents is entryEvents for an entry of log: a call that never returned is over once its run ended.
func readEvents(ctx context.Context, log *chatlog.Chat, e chatlog.Entry, newest bool) ([]transcript.Event, bool, error) {
	over := false
	if call, ok := e.Data.(chatlog.Call); ok && call.Status == chatlog.CallRunning {
		var err error
		if over, err = log.EndsAfter(ctx, e.Seq); err != nil {
			return nil, false, err
		}
	}
	events, open := entryEvents(e, newest, over)
	return events, open, nil
}

// entryEvents is what a reader sees of an entry now, cursors aside, and whether the entry can still show more: a
// message is whole once another entry follows it, and a call once it returned or its run is over.
func entryEvents(e chatlog.Entry, newest, over bool) ([]transcript.Event, bool) {
	var events []transcript.Event
	open := false
	switch d := e.Data.(type) {
	case chatlog.User:
		events = append(events, transcript.Event{Timestamp: stamp(d.At), Kind: transcript.EventKindUser, Role: "user", Text: d.Text})
	case chatlog.Assistant:
		if open = newest; !open {
			events = append(events, transcript.Event{Timestamp: stamp(d.At), Kind: transcript.EventKindAssistant, Role: "assistant", Text: d.Text})
		}
	case chatlog.Reasoning:
		if open = newest; !open {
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
	if e.Message != "" {
		return e.Message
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
	for before := int64(0); ; {
		read, err := log.Page(ctx, before, pageSize)
		if err != nil || len(read.Entries) == 0 {
			return "", err
		}
		for i := len(read.Entries) - 1; i >= 0; i-- {
			if d, ok := read.Entries[i].Data.(chatlog.Assistant); ok {
				if reply := statemarker.Strip(d.Text); strings.TrimSpace(reply) != "" {
					if runes := []rune(reply); len(runes) > max {
						reply = string(runes[len(runes)-max:])
					}
					return reply, nil
				}
			}
		}
		before = read.Entries[0].Seq
	}
}

func (h *Harness) Window(ctx context.Context, ref harness.ConversationRef) (harness.AssistantWindow, bool) {
	log, err := h.readable(ref)
	if err != nil {
		return harness.AssistantWindow{}, false
	}
	read, err := log.Page(ctx, 0, pageSize+1)
	if err != nil {
		return harness.AssistantWindow{}, false
	}
	window := transcript.NewAnnotatableWindow()
	entries := read.Entries
	if len(entries) > pageSize {
		window.MarkPrefixOmitted()
		entries = entries[1:]
	}
	for i, e := range entries {
		events, _ := entryEvents(e, i == len(entries)-1, false)
		window.Apply(events)
	}
	messages, report := window.Snapshot()
	return harness.AssistantWindow{Status: protocol.SessionMessageWindowStatusReady, Messages: messages, Report: report}, true
}

func (h *Harness) Activity(ctx context.Context, ref harness.ConversationRef, kind, at string) (protocol.TranscriptActivityResult, error) {
	var result protocol.TranscriptActivityResult
	log, err := h.readable(ref)
	if err != nil {
		return result, nil
	}
	switch kind {
	case "head":
		read, err := log.Page(ctx, 0, pageSize)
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
			return page(ctx, log, at, limit)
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
	}
	return 0
}
