package opencode

import (
	"context"
	"strconv"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/transcript"
)

const (
	historyPage = 50
	replySearch = 20
)

// history is the server that keeps ref's conversation, started when it is not running, and done, which lets that
// server stop once nothing uses it.
func (a adapter) history(ctx context.Context, ref harness.ConversationRef) (at endpoint, done func(), err error) {
	profile := a.r.profileOf(ref)
	if ref.ID == "" || profile == "" || !a.r.serves(profile) {
		return endpoint{}, func() {}, harness.ErrTranscriptUnavailable
	}
	at, err = a.r.reach(ctx, profile)
	return at, func() { a.r.idleSoon(profile) }, err
}

// Page reads the conversation's finished messages from cursor, the server's own cursor past the last message read.
func (a adapter) Page(ctx context.Context, ref harness.ConversationRef, cursor string, limit int) (transcript.EventPage, error) {
	at, done, err := a.history(ctx, ref)
	defer done()
	if err != nil {
		return transcript.EventPage{}, err
	}
	if limit <= 0 || limit > historyPage {
		limit = historyPage
	}
	page, err := at.messages(ctx, ref.ID, "asc", cursor, "", limit)
	if err != nil {
		return transcript.EventPage{}, err
	}
	out := transcript.EventPage{Events: []transcript.Event{}, NextCursor: page.Cursor.Next, AtEnd: len(page.Data) < limit}
	for i, m := range page.Data {
		events, open := messageEvents(ref.ID, m)
		if open {
			out.AtEnd = true
			out.NextCursor = cursor
			if i > 0 {
				done, err := at.messages(ctx, ref.ID, "asc", cursor, "", i)
				if err != nil {
					return transcript.EventPage{}, err
				}
				out.NextCursor = done.Cursor.Next
			}
			break
		}
		for j := range events {
			events[j].Cursor = m.ID
		}
		out.Events = append(out.Events, events...)
	}
	if out.NextCursor == "" {
		out.NextCursor = cursor
	}
	return out, nil
}

func (a adapter) LastReply(ctx context.Context, ref harness.ConversationRef, max int) (string, error) {
	at, done, err := a.history(ctx, ref)
	defer done()
	if err != nil {
		return "", err
	}
	cursor := ""
	for range replySearch {
		page, err := at.messages(ctx, ref.ID, "desc", cursor, "assistant", historyPage)
		if err != nil {
			return "", err
		}
		for _, m := range page.Data {
			if m.Time.Completed == 0 {
				continue
			}
			if reply := m.reply(); strings.TrimSpace(reply) != "" {
				if runes := []rune(reply); len(runes) > max {
					reply = string(runes[len(runes)-max:])
				}
				return reply, nil
			}
		}
		if len(page.Data) < historyPage {
			return "", nil
		}
		cursor = page.Cursor.Next
	}
	return "", nil
}

func (a adapter) Window(ctx context.Context, ref harness.ConversationRef) (harness.AssistantWindow, bool) {
	at, done, err := a.history(ctx, ref)
	defer done()
	if err != nil {
		return harness.AssistantWindow{}, false
	}
	page, err := at.messages(ctx, ref.ID, "desc", "", "", historyPage+1)
	if err != nil {
		return harness.AssistantWindow{}, false
	}
	window := transcript.NewAnnotatableWindow()
	messages := page.Data
	if len(messages) > historyPage {
		window.MarkPrefixOmitted()
		messages = messages[:historyPage]
	}
	for i := len(messages) - 1; i >= 0; i-- {
		if events, open := messageEvents(ref.ID, messages[i]); !open {
			for j := range events {
				events[j].Cursor = messages[i].ID + "." + strconv.Itoa(j)
			}
			window.Apply(events)
		}
	}
	shown, report := window.Snapshot()
	return harness.AssistantWindow{Status: protocol.SessionMessageWindowStatusReady, Messages: shown, Report: report}, true
}

// messageEvents is what message m of conversation shows in its history, and whether m is still being written.
func messageEvents(conversation string, m serverMessage) ([]transcript.Event, bool) {
	if m.ID == instructionsID(conversation) {
		return nil, false
	}
	at := stamp(m.Time.Created)
	var events []transcript.Event
	switch m.Type {
	case "user", "synthetic":
		events = append(events, transcript.Event{Timestamp: at, Kind: transcript.EventKindUser, Role: "user", Text: m.said()})
	case "assistant":
		if m.Time.Completed == 0 {
			return nil, true
		}
		for _, c := range m.Content {
			switch c.Type {
			case "text":
				events = append(events, transcript.Event{Timestamp: at, Kind: transcript.EventKindAssistant, Role: "assistant", Text: c.Text})
			case "reasoning":
				events = append(events, transcript.Event{Timestamp: at, Kind: transcript.EventKindThinking, Role: "assistant", Text: c.Text})
			case "tool":
				events = append(events, transcript.Event{Timestamp: at, Kind: transcript.EventKindToolCall, ToolName: c.Name, ToolCallID: c.ID, Text: transcript.RenderJSON(c.State.Input)})
				var output []string
				for _, part := range c.State.Content {
					output = append(output, part.Text)
				}
				if len(output) == 0 {
					output = append(output, transcript.RenderJSON(c.State.Error))
				}
				events = append(events, transcript.Event{Timestamp: at, Kind: transcript.EventKindToolResult, ToolName: c.Name, ToolCallID: c.ID, Text: strings.Join(output, "\n"), IsError: c.State.Status != "completed"})
			}
		}
	case "idle":
		switch m.Outcome {
		case "failed":
			events = append(events, transcript.Event{Timestamp: at, Kind: transcript.EventKindError, Text: m.Error.String()})
		case "interrupted":
			events = append(events, transcript.Event{Timestamp: at, Kind: transcript.EventKindError, Text: "the turn was stopped"})
		}
	}
	return transcript.Shown(events), false
}

func stamp(ms int64) string {
	if ms == 0 {
		return ""
	}
	return time.UnixMilli(ms).UTC().Format(time.RFC3339Nano)
}
