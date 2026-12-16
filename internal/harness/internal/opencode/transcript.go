package opencode

import (
	"context"
	"slices"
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

// history is the server that keeps ref's conversation, held against release until done is called.
func (a adapter) history(ctx context.Context, ref harness.ConversationRef) (at endpoint, done func(), err error) {
	profile := a.r.profileOf(ref)
	if ref.ID == "" || profile == "" || !a.r.serves(profile) {
		return endpoint{}, func() {}, harness.ErrTranscriptUnavailable
	}
	return a.r.reachHeld(ctx, profile)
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
	out := transcript.EventPage{Events: []transcript.Event{}, NextCursor: page.Cursor.Next, AtEnd: len(page.Data) < limit || page.Cursor.Next == ""}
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
				if max > 0 {
					if runes := []rune(reply); len(runes) > max {
						reply = string(runes[len(runes)-max:])
					}
				}
				return reply, nil
			}
		}
		if len(page.Data) < historyPage || page.Cursor.Next == "" || page.Cursor.Next == cursor {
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
	limits := transcript.AnnotatableWindowLimits()
	var collected []transcript.Event
	keptCount, keptChars := 0, 0
	olderText := false
	cursor := ""
	for !olderText {
		page, err := at.messages(ctx, ref.ID, "desc", cursor, "assistant", historyPage)
		if err != nil {
			return harness.AssistantWindow{}, false
		}
		for _, m := range page.Data {
			events, open := messageEvents(ref.ID, m)
			if open {
				continue
			}
			for j := len(events) - 1; j >= 0; j-- {
				ev := events[j]
				if ev.Kind != transcript.EventKindAssistant || ev.Text == "" {
					continue
				}
				ev.Cursor = m.ID + "." + strconv.Itoa(j)
				if limits.MaxMessageChars > 0 && len(ev.Text) > limits.MaxMessageChars {
					if limits.MaxMessages > 0 && keptCount >= limits.MaxMessages {
						olderText = true
						break
					}
					collected = append(collected, ev)
					continue
				}
				if (limits.MaxMessages > 0 && keptCount >= limits.MaxMessages) ||
					(limits.MaxTotalChars > 0 && keptChars+len(ev.Text) > limits.MaxTotalChars) {
					olderText = true
					break
				}
				collected = append(collected, ev)
				keptCount++
				keptChars += len(ev.Text)
			}
			if olderText {
				break
			}
		}
		if olderText || len(page.Data) < historyPage || page.Cursor.Next == "" || page.Cursor.Next == cursor {
			break
		}
		cursor = page.Cursor.Next
	}
	slices.Reverse(collected)
	window := transcript.NewAnnotatableWindow()
	if olderText {
		window.MarkPrefixOmitted()
	}
	window.Apply(collected)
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
