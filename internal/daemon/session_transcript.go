package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/activity"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/transcript"
)

const sessionTranscriptPageSize = 200

func (d *Daemon) runSessionTranscript(ctx context.Context, c command.Caller, a command.SessionTranscriptArgs) (any, error) {
	after := strings.TrimSpace(a.After)
	before := strings.TrimSpace(a.Before)
	if before != "" && after != "" {
		return nil, command.Usage("pass {before} or {after}, not both")
	}

	target := strings.TrimSpace(a.ID)
	if target == "" {
		if c.Session == "" {
			return nil, command.Refuse(command.CodeNoSession, "no session: pass {id} or run inside an attn session")
		}
		target = string(c.Session)
	}
	match, err := d.resolveTargetSession(target, c.Profile)
	if err != nil {
		return nil, sessionRefusal(target, err, sessionTranscriptRefusal(command.CodeSessionNotFound))
	}
	session := d.profileStore(match.ProfileID()).SessionLedgerEntry(match.ID())
	if session == nil || !c.Sees(session.ProfileID) {
		return nil, sessionTranscriptRefusal(command.CodeSessionNotFound)
	}

	req := protocol.MonitorTranscriptPageMessage{Cmd: protocol.CmdMonitorTranscriptPage, SessionID: session.ID}
	if after != "" {
		req.Forward = protocol.Ptr(true)
		if after != "start" {
			req.Cursor = protocol.Ptr(after)
		}
	} else if before != "" {
		req.Cursor = protocol.Ptr(before)
	}
	if a.Query != "" {
		req.Query = protocol.Ptr(a.Query)
	}
	answer, err := Call[protocol.MonitorTranscriptPageResult](ctx, d.router(), req)
	if err != nil {
		d.logf("session transcript %s: %v", session.ID, err)
		return nil, sessionTranscriptRefusal("transcript_unavailable")
	}
	if answer.ErrorKind != nil {
		return nil, sessionTranscriptRefusal(string(*answer.ErrorKind))
	}
	var page transcript.EventPage
	if err := json.Unmarshal([]byte(protocol.Deref(answer.Page)), &page); err != nil {
		return nil, sessionTranscriptRefusal("transcript_unavailable")
	}

	events := make([]protocol.SessionTranscriptEvent, 0, len(page.Events))
	for _, event := range page.Events {
		item := protocol.SessionTranscriptEvent{
			Cursor: event.Cursor,
			Kind:   event.Kind,
		}
		if event.Timestamp != "" {
			item.Timestamp = protocol.Ptr(event.Timestamp)
		}
		if event.Role != "" {
			item.Role = protocol.Ptr(event.Role)
		}
		if event.Text != "" {
			item.Text = protocol.Ptr(event.Text)
		}
		if event.ToolName != "" {
			item.ToolName = protocol.Ptr(event.ToolName)
		}
		if event.ToolCallID != "" {
			item.ToolCallID = protocol.Ptr(event.ToolCallID)
		}
		if event.IsError {
			item.IsError = protocol.Ptr(true)
		}
		events = append(events, item)
	}

	result := protocol.SessionTranscriptResult{
		SessionID:  session.ID,
		Events:     events,
		NextCursor: page.NextCursor,
		AtEnd:      page.AtEnd,
	}
	if after == "" {
		result.AtStart = protocol.Ptr(page.AtStart)
		if page.BeforeCursor != "" {
			result.BeforeCursor = protocol.Ptr(page.BeforeCursor)
		}
	}
	return result, nil
}

func sessionTranscriptRefusal(code string) *command.Refusal {
	return command.Refuse(code, "%s", SessionTranscriptErrorMessage(code))
}

func (d *Daemon) openInspectableTranscript(sessionID protocol.SessionID, agent string) *os.File {
	if !d.sessionPlace(sessionID).IsLocal() && !d.copiedSession(sessionID) {
		return nil
	}
	var binding store.SessionConversation
	if pid, ok := d.knownSessionProfile(sessionID); ok {
		binding = d.profileStore(pid).GetSessionConversation(sessionID)
	}
	if records := d.store.SessionRuntimeRecords(sessionID); records.HomeID != "" && binding.NativeID == "" {
		binding.NativeID, binding.TranscriptPath = records.ConversationNativeID, records.ConversationTranscriptPath
	}
	for _, path := range []string{binding.TranscriptPath, d.store.GetAgentDriverTranscriptPath(sessionID), d.sessionMonitor(sessionID).LiveTranscriptPath(agent)} {
		if path == "" {
			continue
		}
		if f, err := os.Open(path); err == nil {
			return f
		}
	}
	if _, keeps := d.keeperOf(agent); keeps && !d.conversationReady(agent, binding.NativeID) {
		return nil
	}
	ref := harness.ConversationRef{Harness: harness.ID(agent), Session: sessionID, ID: binding.NativeID}
	located := d.conversationsOf(ref).Locate(ref)
	if located == "" {
		return nil
	}
	if f, err := os.Open(located); err == nil {
		return f
	}
	return nil
}

func SessionTranscriptErrorMessage(code string) string {
	switch strings.TrimSpace(code) {
	case "session_not_found":
		return "The target session was not found"
	case "transcript_unavailable":
		return "The target transcript is unavailable"
	case "invalid_cursor":
		return "The transcript cursor is invalid"
	case "cursor_mismatch":
		return "The transcript cursor belongs to a different transcript"
	case "cursor_past_end":
		return "The transcript cursor is past the end of the transcript"
	default:
		return "Session transcript failed"
	}
}

type fileConversations struct{ d *Daemon }

func (f fileConversations) Page(_ context.Context, ref harness.ConversationRef, opts transcript.PageOptions) (transcript.EventPage, error) {
	file := f.d.openInspectableTranscript(ref.Session, string(ref.Harness))
	if file == nil {
		return transcript.EventPage{}, harness.ErrTranscriptUnavailable
	}
	defer file.Close()
	pausepoint.At(pausepoint.TranscriptPageResolved)
	var format transcript.Format
	if t, ok := harness.As[harness.Transcript](f.d.adapterOf(ref.Harness, f.d.kindOf(ref.Session))); ok {
		format = t.Format()
	}
	return transcript.ReadPageFrom(file, format, opts)
}

func (f fileConversations) LastReply(_ context.Context, ref harness.ConversationRef, max int) (string, error) {
	file := f.d.openInspectableTranscript(ref.Session, string(ref.Harness))
	if file == nil {
		return "", nil
	}
	defer file.Close()
	return transcript.ExtractLastAssistantMessageFrom(file, max)
}

func (f fileConversations) Window(_ context.Context, ref harness.ConversationRef) (harness.AssistantWindow, bool) {
	return f.d.sessionMonitor(ref.Session).AssistantWindow(ref.Harness)
}

func (f fileConversations) Activity(_ context.Context, ref harness.ConversationRef, kind, cursor string) (protocol.TranscriptActivityResult, error) {
	var result protocol.TranscriptActivityResult
	monitor := f.d.sessionMonitor(ref.Session)
	path := monitor.ActivityTranscript()
	if path == "" {
		return result, nil
	}
	result.Available = true
	switch kind {
	case "modified":
		info, err := os.Stat(path)
		if err != nil {
			return result, err
		}
		result.ModifiedAt = protocol.Ptr(info.ModTime().Format(time.RFC3339Nano))
	case "head":
		head, err := monitor.TranscriptHead()
		if err != nil {
			return result, err
		}
		result.Head = &head
	case "events":
		window, err := monitor.TranscriptEvents(cursor)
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

func (f fileConversations) Path(ref harness.ConversationRef) string {
	file := f.d.openInspectableTranscript(ref.Session, string(ref.Harness))
	if file == nil {
		return ""
	}
	defer file.Close()
	return file.Name()
}

func (f fileConversations) Check(refs []harness.ConversationRef, resumable func(id string) bool) map[harness.ConversationRef]harness.Availability {
	availability := make(map[harness.ConversationRef]harness.Availability, len(refs))
	for _, ref := range refs {
		availability[ref] = f.d.storedConversation(string(ref.Harness), resumable, ref.ID)
	}
	return availability
}

func (f fileConversations) Ready(ref harness.ConversationRef, resumable func(id string) bool) bool {
	return f.d.conversationReadyIn(string(ref.Harness), resumable, ref.ID)
}
