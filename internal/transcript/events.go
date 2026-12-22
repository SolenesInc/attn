package transcript

import (
	"bufio"
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"regexp"
	"strconv"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/statemarker"
)

const (
	EventKindUser       = "user"
	EventKindAssistant  = "assistant"
	EventKindThinking   = "thinking"
	EventKindToolCall   = "tool_call"
	EventKindToolResult = "tool_result"
	EventKindError      = "error"
	EventKindCompaction = "compaction"
	EventKindCard       = "card"
	EventKindAttn       = "attn"

	defaultEventPageSize = 200
	cursorVersion        = "v1"
)

var (
	ErrInvalidCursor  = errors.New("invalid transcript cursor")
	ErrCursorMismatch = errors.New("transcript cursor does not match this transcript")
	ErrCursorPastEnd  = errors.New("transcript cursor is past the end of the transcript")

	bearerSecretPattern = sync.OnceValue(func() *regexp.Regexp {
		return regexp.MustCompile(`(?i)\b(bearer\s+)[A-Za-z0-9._~+/=-]+`)
	})
	assignmentSecretPattern = sync.OnceValue(func() *regexp.Regexp {
		return regexp.MustCompile(`(?i)(\b(?:api[_-]?key|access[_-]?token|auth[_-]?token|token|password|passwd|secret|authorization|cookie|private[_-]?key)\b\s*[:=]\s*)(?:"[^"]*"|'[^']*'|[^\s,;}]+)`)
	})
	knownTokenPattern = sync.OnceValue(func() *regexp.Regexp {
		return regexp.MustCompile(`\b(?:github_pat_[A-Za-z0-9_]{12,}|gh[opusr]_[A-Za-z0-9_]{20,}|sk-[A-Za-z0-9_-]{20,}|AKIA[0-9A-Z]{16})\b`)
	})
	urlCredentialPattern = sync.OnceValue(func() *regexp.Regexp {
		return regexp.MustCompile(`(https?://[^\s:/@]+:)[^\s/@]+(@)`)
	})
	privateKeyPattern = sync.OnceValue(func() *regexp.Regexp {
		return regexp.MustCompile(`(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----.*?-----END [A-Z ]*PRIVATE KEY-----`)
	})
	toolFailurePattern = sync.OnceValue(func() *regexp.Regexp {
		return regexp.MustCompile(`(?i)(?:process|script|command) exited with (?:code )?[1-9][0-9]*|["']?exit_code["']?\s*[:=]\s*[1-9][0-9]*`)
	})
)

type Event struct {
	Cursor     string `json:"cursor"`
	Timestamp  string `json:"timestamp,omitempty"`
	Kind       string `json:"kind"`
	Role       string `json:"role,omitempty"`
	Text       string `json:"text,omitempty"`
	ToolName   string `json:"tool_name,omitempty"`
	ToolCallID string `json:"tool_call_id,omitempty"`
	IsError    bool   `json:"is_error,omitempty"`
}

type EventPage struct {
	Events       []Event
	NextCursor   string
	AtEnd        bool
	BeforeCursor string
	AtStart      bool
}

type PageOptions struct {
	Forward bool
	Cursor  string
	Query   string
	Limit   int
}

func MatchesQuery(event Event, needle string) bool {
	if needle == "" {
		return true
	}
	return strings.Contains(strings.ToLower(event.Text), needle)
}

func HeadCursor(path string) (string, error) {
	f, err := os.Open(path)
	if err != nil {
		return "", err
	}
	defer f.Close()

	fingerprint, hasCompleteRecord, err := transcriptFingerprint(f)
	if err != nil {
		return "", err
	}
	if !hasCompleteRecord {
		return "", nil
	}
	info, err := f.Stat()
	if err != nil {
		return "", err
	}
	offset, err := offsetAfterLastNewline(f, info.Size())
	if err != nil || offset <= 0 {
		return "", err
	}
	return encodeEventCursor(fingerprint, offset, 0), nil
}

func offsetAfterLastNewline(f *os.File, size int64) (int64, error) {
	const chunkSize int64 = 4096
	for searchEnd := size; searchEnd > 0; {
		searchStart := max(int64(0), searchEnd-chunkSize)
		chunk := make([]byte, searchEnd-searchStart)
		if _, err := f.ReadAt(chunk, searchStart); err != nil {
			return 0, err
		}
		if newline := bytes.LastIndexByte(chunk, '\n'); newline >= 0 {
			return searchStart + int64(newline) + 1, nil
		}
		searchEnd = searchStart
	}
	return 0, nil
}

func ReadEventPage(path string, format Format, cursor string, maxEvents int) (EventPage, error) {
	return ReadPage(path, format, PageOptions{Forward: true, Cursor: cursor, Limit: maxEvents})
}

func ReadPage(path string, format Format, opts PageOptions) (EventPage, error) {
	f, err := os.Open(path)
	if err != nil {
		return EventPage{}, err
	}
	defer f.Close()
	return ReadPageFrom(f, format, opts)
}

func ReadPageFrom(f *os.File, format Format, opts PageOptions) (EventPage, error) {
	if opts.Forward {
		return readEventPageForward(f, format, opts.Cursor, opts.Query, opts.Limit)
	}
	return readEventPageBackward(f, format, opts.Cursor, opts.Query, opts.Limit)
}

func validateCursor(f *os.File, size int64, fingerprint string, hasCompleteRecord bool, cursor string) (int64, int, error) {
	cursorFingerprint, cursorOffset, cursorEventIndex, decodeErr := decodeEventCursor(cursor)
	if decodeErr != nil {
		return 0, 0, decodeErr
	}
	if !hasCompleteRecord || cursorFingerprint != fingerprint {
		return 0, 0, ErrCursorMismatch
	}
	if cursorOffset > size {
		return 0, 0, ErrCursorPastEnd
	}
	if cursorOffset > 0 {
		var previous [1]byte
		if _, err := f.ReadAt(previous[:], cursorOffset-1); err != nil || previous[0] != '\n' {
			return 0, 0, ErrInvalidCursor
		}
	}
	return cursorOffset, cursorEventIndex, nil
}

func readEventPageForward(f *os.File, format Format, cursor string, query string, maxEvents int) (EventPage, error) {
	if maxEvents <= 0 {
		maxEvents = defaultEventPageSize
	}
	info, err := f.Stat()
	if err != nil {
		return EventPage{}, err
	}
	fingerprint, hasCompleteRecord, err := transcriptFingerprint(f)
	if err != nil {
		return EventPage{}, err
	}

	offset := int64(0)
	skipEvents := 0
	if strings.TrimSpace(cursor) != "" {
		var validateErr error
		offset, skipEvents, validateErr = validateCursor(f, info.Size(), fingerprint, hasCompleteRecord, cursor)
		if validateErr != nil {
			return EventPage{}, validateErr
		}
	}

	if _, err := f.Seek(offset, io.SeekStart); err != nil {
		return EventPage{}, err
	}
	previousEvent, hasPreviousEvent, err := previousNormalizedEvent(f, format, offset)
	if err != nil {
		return EventPage{}, err
	}

	needle := strings.ToLower(query)
	page := EventPage{Events: []Event{}, NextCursor: strings.TrimSpace(cursor)}
	reader := bufio.NewReader(f)
	for {
		record, readErr := reader.ReadBytes('\n')
		complete := len(record) > 0 && record[len(record)-1] == '\n'
		if !complete {
			if readErr != nil && !errors.Is(readErr, io.EOF) {
				return EventPage{}, readErr
			}
			if hasCompleteRecord {
				page.NextCursor = encodeEventCursor(fingerprint, offset, 0)
			}
			page.AtEnd = true
			return page, nil
		}

		lineOffset := offset
		nextOffset := offset + int64(len(record))
		line := bytes.TrimSpace(record)
		allEvents, nextPreviousEvent, nextHasPreviousEvent := decodeEventRecord(
			format,
			line,
			previousEvent,
			hasPreviousEvent,
		)
		if skipEvents > len(allEvents) {
			return EventPage{}, ErrInvalidCursor
		}
		events := allEvents[skipEvents:]

		for i := range events {
			events[i].Cursor = encodeEventCursor(fingerprint, lineOffset, skipEvents+i+1)
			redactEvent(&events[i])
			if !MatchesQuery(events[i], needle) {
				continue
			}
			if len(page.Events) >= maxEvents {
				page.NextCursor = encodeEventCursor(fingerprint, lineOffset, skipEvents+i)
				page.AtEnd = false
				return page, nil
			}
			page.Events = append(page.Events, events[i])
			page.NextCursor = events[i].Cursor
		}
		previousEvent = nextPreviousEvent
		hasPreviousEvent = nextHasPreviousEvent

		offset = nextOffset
		skipEvents = 0
		if hasCompleteRecord && len(page.Events) < maxEvents {
			page.NextCursor = encodeEventCursor(fingerprint, offset, 0)
		}
		if readErr != nil {
			if errors.Is(readErr, io.EOF) {
				if hasCompleteRecord {
					page.NextCursor = encodeEventCursor(fingerprint, offset, 0)
				}
				page.AtEnd = true
				return page, nil
			}
			return EventPage{}, readErr
		}
	}
}

func decodeLineBackward(f *os.File, format Format, line []byte, lineOffset int64) ([]Event, error) {
	parsed := parseEventLine(format, bytes.TrimSpace(line))
	events := parsed.events
	if parsed.assistantEchoCandidate && len(events) == 1 && events[0].Kind == EventKindAssistant {
		prev, hasPrev, err := previousNormalizedEvent(f, format, lineOffset)
		if err != nil {
			return nil, err
		}
		if isDuplicateAssistantEcho(parsed, prev, hasPrev) {
			events = nil
		}
	}
	return events, nil
}

func readEventPageBackward(f *os.File, format Format, before string, query string, maxEvents int) (EventPage, error) {
	if maxEvents <= 0 {
		maxEvents = defaultEventPageSize
	}
	info, err := f.Stat()
	if err != nil {
		return EventPage{}, err
	}
	fingerprint, hasCompleteRecord, err := transcriptFingerprint(f)
	if err != nil {
		return EventPage{}, err
	}

	endOffset, err := offsetAfterLastNewline(f, info.Size())
	if err != nil {
		return EventPage{}, err
	}

	hasBefore := strings.TrimSpace(before) != ""
	if !hasCompleteRecord || endOffset == 0 {
		if hasBefore {
			if _, _, _, decodeErr := decodeEventCursor(before); decodeErr != nil {
				return EventPage{}, decodeErr
			}
			return EventPage{}, ErrCursorMismatch
		}
		return EventPage{Events: []Event{}, AtEnd: true, AtStart: true}, nil
	}

	page := EventPage{Events: []Event{}}
	needle := strings.ToLower(query)
	var scanBefore int64

	if hasBefore {
		cursorOffset, cursorEventIndex, validateErr := validateCursor(f, info.Size(), fingerprint, hasCompleteRecord, before)
		if validateErr != nil {
			return EventPage{}, validateErr
		}
		if cursorEventIndex > 0 {
			if _, err := f.Seek(cursorOffset, io.SeekStart); err != nil {
				return EventPage{}, err
			}
			record, readErr := bufio.NewReader(f).ReadBytes('\n')
			if len(record) == 0 || record[len(record)-1] != '\n' {
				if readErr != nil && !errors.Is(readErr, io.EOF) {
					return EventPage{}, readErr
				}
				return EventPage{}, ErrInvalidCursor
			}
			allEvents, err := decodeLineBackward(f, format, record, cursorOffset)
			if err != nil {
				return EventPage{}, err
			}
			if cursorEventIndex > len(allEvents) {
				return EventPage{}, ErrInvalidCursor
			}
			for j := cursorEventIndex - 1; j >= 0; j-- {
				ev := allEvents[j]
				ev.Cursor = encodeEventCursor(fingerprint, cursorOffset, j+1)
				redactEvent(&ev)
				if !MatchesQuery(ev, needle) {
					continue
				}
				if len(page.Events) >= maxEvents {
					page.AtStart = false
					return page, nil
				}
				page.Events = append(page.Events, ev)
				page.BeforeCursor = encodeEventCursor(fingerprint, cursorOffset, j)
			}
		}
		scanBefore = cursorOffset
	} else {
		page.NextCursor = encodeEventCursor(fingerprint, endOffset, 0)
		page.AtEnd = true
		scanBefore = endOffset
	}

	for scanBefore > 0 {
		line, lineStart, ok, err := previousCompleteLine(f, scanBefore)
		if err != nil {
			return EventPage{}, err
		}
		if !ok {
			break
		}
		allEvents, err := decodeLineBackward(f, format, line, lineStart)
		if err != nil {
			return EventPage{}, err
		}
		for j := len(allEvents) - 1; j >= 0; j-- {
			ev := allEvents[j]
			ev.Cursor = encodeEventCursor(fingerprint, lineStart, j+1)
			redactEvent(&ev)
			if !MatchesQuery(ev, needle) {
				continue
			}
			if len(page.Events) >= maxEvents {
				page.AtStart = false
				return page, nil
			}
			page.Events = append(page.Events, ev)
			page.BeforeCursor = encodeEventCursor(fingerprint, lineStart, j)
		}
		scanBefore = lineStart
	}

	page.AtStart = true
	page.BeforeCursor = ""
	return page, nil
}

func previousNormalizedEvent(f *os.File, format Format, before int64) (Event, bool, error) {
	for before > 0 {
		line, start, ok, err := previousCompleteLine(f, before)
		if err != nil {
			return Event{}, false, err
		}
		if !ok {
			return Event{}, false, nil
		}
		parsed := parseEventLine(format, bytes.TrimSpace(line))
		if len(parsed.events) > 0 {
			return parsed.events[len(parsed.events)-1], true, nil
		}
		before = start
	}
	return Event{}, false, nil
}

func previousCompleteLine(f *os.File, before int64) ([]byte, int64, bool, error) {
	end := before
	var last [1]byte
	if _, err := f.ReadAt(last[:], end-1); err != nil {
		return nil, 0, false, err
	}
	if last[0] == '\n' {
		end--
	}
	if end <= 0 {
		return nil, 0, false, nil
	}

	const chunkSize int64 = 4096
	for searchEnd := end; searchEnd > 0; {
		searchStart := max(int64(0), searchEnd-chunkSize)
		chunk := make([]byte, searchEnd-searchStart)
		if _, err := f.ReadAt(chunk, searchStart); err != nil {
			return nil, 0, false, err
		}
		if newline := bytes.LastIndexByte(chunk, '\n'); newline >= 0 {
			start := searchStart + int64(newline) + 1
			line := make([]byte, end-start)
			if _, err := f.ReadAt(line, start); err != nil {
				return nil, 0, false, err
			}
			return line, start, true, nil
		}
		searchEnd = searchStart
	}

	line := make([]byte, end)
	if _, err := f.ReadAt(line, 0); err != nil {
		return nil, 0, false, err
	}
	return line, 0, true, nil
}

func transcriptFingerprint(f *os.File) (string, bool, error) {
	if _, err := f.Seek(0, io.SeekStart); err != nil {
		return "", false, err
	}
	record, err := bufio.NewReader(f).ReadBytes('\n')
	if err != nil && !errors.Is(err, io.EOF) {
		return "", false, err
	}
	if len(record) == 0 || record[len(record)-1] != '\n' {
		return "", false, nil
	}
	sum := sha256.Sum256(bytes.TrimSpace(record))
	return hex.EncodeToString(sum[:16]), true, nil
}

func encodeEventCursor(fingerprint string, offset int64, eventIndex int) string {
	return fmt.Sprintf("%s:%s:%d:%d", cursorVersion, fingerprint, offset, eventIndex)
}

func decodeEventCursor(cursor string) (string, int64, int, error) {
	parts := strings.Split(strings.TrimSpace(cursor), ":")
	if len(parts) != 4 || parts[0] != cursorVersion || len(parts[1]) != 32 {
		return "", 0, 0, ErrInvalidCursor
	}
	if _, err := hex.DecodeString(parts[1]); err != nil {
		return "", 0, 0, ErrInvalidCursor
	}
	offset, err := strconv.ParseInt(parts[2], 10, 64)
	if err != nil || offset < 0 {
		return "", 0, 0, ErrInvalidCursor
	}
	eventIndex, err := strconv.Atoi(parts[3])
	if err != nil || eventIndex < 0 {
		return "", 0, 0, ErrInvalidCursor
	}
	return parts[1], offset, eventIndex, nil
}

type eventEnvelope struct {
	Type      string           `json:"type"`
	Timestamp string           `json:"timestamp"`
	Subtype   string           `json:"subtype"`
	Error     string           `json:"error"`
	Result    string           `json:"result"`
	IsError   bool             `json:"is_error"`
	Origin    *sliceLineOrigin `json:"origin"`
	Message   json.RawMessage  `json:"message"`
	Payload   json.RawMessage  `json:"payload"`
	Data      json.RawMessage  `json:"data"`
}

type eventMessage struct {
	Role    string          `json:"role"`
	Content json.RawMessage `json:"content"`
}

type eventContentBlock struct {
	Type      string          `json:"type"`
	Text      string          `json:"text"`
	Thinking  string          `json:"thinking"`
	ID        string          `json:"id"`
	Name      string          `json:"name"`
	Input     json.RawMessage `json:"input"`
	Arguments json.RawMessage `json:"arguments"`
	ToolUseID string          `json:"tool_use_id"`
	Content   json.RawMessage `json:"content"`
	IsError   bool            `json:"is_error"`
}

type parsedEventLine struct {
	events                 []Event
	assistantEchoCandidate bool
}

func parseEventLine(format Format, line []byte) parsedEventLine {
	if len(line) == 0 {
		return parsedEventLine{}
	}
	var envelope eventEnvelope
	if err := json.Unmarshal(line, &envelope); err != nil {
		return parsedEventLine{}
	}

	var parsed parsedEventLine
	switch format {
	case FormatClaude:
		parsed.events = parseClaudeEvent(envelope)
	case FormatCodex:
		parsed.events = parseCodexEvent(envelope)
		parsed.assistantEchoCandidate = envelope.Type == "response_item"
	}
	parsed.events = withoutStateMarkers(parsed.events)
	return parsed
}

func withoutStateMarkers(events []Event) []Event {
	kept := events[:0]
	for _, event := range events {
		if event.Kind == EventKindAssistant {
			event.Text = statemarker.Strip(event.Text)
			if strings.TrimSpace(event.Text) == "" {
				continue
			}
		}
		kept = append(kept, event)
	}
	return kept
}

func isDuplicateAssistantEcho(parsed parsedEventLine, previous Event, hasPrevious bool) bool {
	return parsed.assistantEchoCandidate &&
		len(parsed.events) == 1 &&
		parsed.events[0].Kind == EventKindAssistant &&
		hasPrevious &&
		previous.Kind == EventKindAssistant &&
		previous.Text == parsed.events[0].Text
}

func decodeEventRecord(format Format, line []byte, previous Event, hasPrevious bool) ([]Event, Event, bool) {
	parsed := parseEventLine(format, line)
	events := parsed.events
	if isDuplicateAssistantEcho(parsed, previous, hasPrevious) {
		events = nil
	}
	if len(events) == 0 {
		return events, previous, hasPrevious
	}
	return events, events[len(events)-1], true
}

func parseCodexEvent(envelope eventEnvelope) []Event {
	switch envelope.Type {
	case "event_msg":
		var payload struct {
			Type    string `json:"type"`
			Message string `json:"message"`
			Text    string `json:"text"`
			Error   string `json:"error"`
			Item    struct {
				Type    string          `json:"type"`
				Content json.RawMessage `json:"content"`
			} `json:"item"`
		}
		if json.Unmarshal(envelope.Payload, &payload) != nil {
			return nil
		}
		switch payload.Type {
		case "user_message":
			return textEvent(envelope.Timestamp, EventKindUser, "user", payload.Message)
		case "item_completed":
			if payload.Item.Type == "UserMessage" {
				return textEvent(envelope.Timestamp, EventKindUser, "user", extractEventContentText(payload.Item.Content))
			}
		case "agent_message":
			return textEvent(envelope.Timestamp, EventKindAssistant, "assistant", payload.Message)
		case "agent_reasoning":
			return textEvent(envelope.Timestamp, EventKindThinking, "assistant", payload.Text)
		}
		if strings.Contains(payload.Type, "error") || payload.Error != "" {
			return textEvent(envelope.Timestamp, EventKindError, "", firstNonEmpty(payload.Error, payload.Message))
		}
	case "response_item":
		var payload struct {
			Type    string          `json:"type"`
			Role    string          `json:"role"`
			Content json.RawMessage `json:"content"`
			Name    string          `json:"name"`
			CallID  string          `json:"call_id"`
			Input   json.RawMessage `json:"input"`
			Args    json.RawMessage `json:"arguments"`
			Output  json.RawMessage `json:"output"`
			Status  string          `json:"status"`
			Error   string          `json:"error"`
		}
		if json.Unmarshal(envelope.Payload, &payload) != nil {
			return nil
		}
		switch payload.Type {
		case "message":
			if payload.Role == "assistant" {
				return textEvent(envelope.Timestamp, EventKindAssistant, "assistant", extractEventContentText(payload.Content))
			}
		case "custom_tool_call", "function_call":
			return []Event{{
				Timestamp:  envelope.Timestamp,
				Kind:       EventKindToolCall,
				ToolName:   payload.Name,
				ToolCallID: payload.CallID,
				Text:       firstNonEmpty(renderJSONValue(payload.Input), renderJSONValue(payload.Args)),
				IsError:    strings.EqualFold(payload.Status, "failed"),
			}}
		case "custom_tool_call_output", "function_call_output":
			text := renderJSONValue(payload.Output)
			return []Event{{
				Timestamp:  envelope.Timestamp,
				Kind:       EventKindToolResult,
				ToolCallID: payload.CallID,
				Text:       text,
				IsError:    strings.EqualFold(payload.Status, "failed") || payload.Error != "" || toolFailurePattern().MatchString(text),
			}}
		}
		if strings.Contains(payload.Type, "error") || payload.Error != "" {
			return textEvent(envelope.Timestamp, EventKindError, "", payload.Error)
		}
	case "error":
		var payload struct {
			Message string `json:"message"`
			Error   string `json:"error"`
		}
		_ = json.Unmarshal(envelope.Payload, &payload)
		return textEvent(envelope.Timestamp, EventKindError, "", firstNonEmpty(payload.Error, payload.Message))
	}
	return nil
}

func parseClaudeEvent(envelope eventEnvelope) []Event {
	if envelope.Type != "user" && envelope.Type != "assistant" && envelope.Type != "system" && envelope.Type != "result" {
		return nil
	}

	if envelope.Type == "system" || envelope.Type == "result" {
		if envelope.IsError || strings.Contains(envelope.Subtype, "error") || envelope.Error != "" {
			return textEvent(envelope.Timestamp, EventKindError, "", firstNonEmpty(envelope.Error, envelope.Result, extractEventMessageText(envelope.Message)))
		}
		return nil
	}

	var message eventMessage
	if json.Unmarshal(envelope.Message, &message) != nil {
		return nil
	}
	kind := envelope.Type
	if kind == EventKindUser && envelope.Origin != nil && envelope.Origin.Kind != "human" {
		kind = ""
	}
	return parseMessageEvents(envelope.Timestamp, kind, message.Content)
}

func parseMessageEvents(timestamp, kind string, content json.RawMessage) []Event {
	blocks := decodeEventContent(content)
	var events []Event
	var textParts []string
	for _, block := range blocks {
		switch block.Type {
		case "text", "input_text", "output_text":
			if strings.TrimSpace(block.Text) != "" {
				textParts = append(textParts, block.Text)
			}
		case "thinking":
			if strings.TrimSpace(block.Thinking) != "" {
				events = append(events, Event{
					Timestamp: timestamp,
					Kind:      EventKindThinking,
					Role:      "assistant",
					Text:      block.Thinking,
				})
			}
		case "tool_use":
			events = append(events, Event{
				Timestamp:  timestamp,
				Kind:       EventKindToolCall,
				ToolName:   block.Name,
				ToolCallID: block.ID,
				Text:       renderJSONValue(block.Input),
			})
		case "toolCall":
			events = append(events, Event{
				Timestamp: timestamp, Kind: EventKindToolCall, ToolName: block.Name,
				ToolCallID: block.ID, Text: renderJSONValue(block.Arguments),
			})
		case "tool_result":
			events = append(events, Event{
				Timestamp:  timestamp,
				Kind:       EventKindToolResult,
				ToolCallID: block.ToolUseID,
				Text:       renderJSONValue(block.Content),
				IsError:    block.IsError,
			})
		}
	}

	text := strings.Join(textParts, "\n")
	if strings.TrimSpace(text) != "" {
		if kind == EventKindAssistant || kind == EventKindUser {
			events = append([]Event{{Timestamp: timestamp, Kind: kind, Role: kind, Text: text}}, events...)
		}
	}
	return events
}

func decodeEventContent(raw json.RawMessage) []eventContentBlock {
	if len(raw) == 0 {
		return nil
	}
	var text string
	if json.Unmarshal(raw, &text) == nil {
		return []eventContentBlock{{Type: "text", Text: text}}
	}
	var blocks []eventContentBlock
	if json.Unmarshal(raw, &blocks) == nil {
		return blocks
	}
	return nil
}

func extractEventMessageText(raw json.RawMessage) string {
	if len(raw) == 0 {
		return ""
	}
	var text string
	if json.Unmarshal(raw, &text) == nil {
		return text
	}
	var message eventMessage
	if json.Unmarshal(raw, &message) != nil {
		return ""
	}
	return extractEventContentText(message.Content)
}

func extractEventContentText(raw json.RawMessage) string {
	var parts []string
	for _, block := range decodeEventContent(raw) {
		if strings.TrimSpace(block.Text) != "" {
			parts = append(parts, block.Text)
		}
	}
	return strings.Join(parts, "\n")
}

func textEvent(timestamp, kind, role, text string) []Event {
	if strings.TrimSpace(text) == "" {
		return nil
	}
	return []Event{{Timestamp: timestamp, Kind: kind, Role: role, Text: text}}
}

func renderJSONValue(raw json.RawMessage) string {
	if len(raw) == 0 || bytes.Equal(bytes.TrimSpace(raw), []byte("null")) {
		return ""
	}
	var value any
	if json.Unmarshal(raw, &value) != nil {
		return strings.TrimSpace(string(raw))
	}
	value = redactJSONValue(value, "")
	if text, ok := value.(string); ok {
		var nested any
		if json.Unmarshal([]byte(text), &nested) == nil {
			nested = redactJSONValue(nested, "")
			if encoded, err := json.Marshal(nested); err == nil {
				return string(encoded)
			}
		}
		return RedactText(text)
	}
	encoded, err := json.Marshal(value)
	if err != nil {
		return ""
	}
	return string(encoded)
}

func redactEvent(event *Event) {
	event.Timestamp = strings.TrimSpace(event.Timestamp)
	event.Role = strings.TrimSpace(event.Role)
	event.ToolName = RedactText(strings.TrimSpace(event.ToolName))
	event.ToolCallID = RedactText(strings.TrimSpace(event.ToolCallID))
	event.Text = RedactText(strings.TrimSpace(event.Text))
}

func Shown(events []Event) []Event {
	events = withoutStateMarkers(events)
	for i := range events {
		redactEvent(&events[i])
	}
	return events
}

func RenderJSON(raw json.RawMessage) string { return renderJSONValue(raw) }

func RedactText(text string) string {
	if text == "" {
		return ""
	}
	text = privateKeyPattern().ReplaceAllString(text, "[REDACTED PRIVATE KEY]")
	text = bearerSecretPattern().ReplaceAllString(text, `${1}[REDACTED]`)
	text = assignmentSecretPattern().ReplaceAllString(text, `${1}[REDACTED]`)
	text = knownTokenPattern().ReplaceAllString(text, "[REDACTED]")
	text = urlCredentialPattern().ReplaceAllString(text, `${1}[REDACTED]${2}`)
	return text
}

func redactJSONValue(value any, key string) any {
	if isSensitiveKey(key) {
		return "[REDACTED]"
	}
	switch typed := value.(type) {
	case map[string]any:
		for childKey, child := range typed {
			typed[childKey] = redactJSONValue(child, childKey)
		}
		return typed
	case []any:
		for i := range typed {
			typed[i] = redactJSONValue(typed[i], "")
		}
		return typed
	case string:
		return RedactText(typed)
	default:
		return value
	}
}

func isSensitiveKey(key string) bool {
	normalized := strings.ToLower(strings.NewReplacer("-", "", "_", "", " ", "").Replace(key))
	switch normalized {
	case "apikey", "accesstoken", "authtoken", "token", "password", "passwd", "secret", "authorization", "cookie", "privatekey", "clientsecret":
		return true
	default:
		return strings.HasSuffix(normalized, "token") || strings.HasSuffix(normalized, "secret") || strings.HasSuffix(normalized, "password")
	}
}

func firstNonEmpty(values ...string) string {
	for _, value := range values {
		if strings.TrimSpace(value) != "" {
			return value
		}
	}
	return ""
}

func ReadErrorKind(err error) string {
	switch {
	case errors.Is(err, ErrInvalidCursor):
		return "invalid_cursor"
	case errors.Is(err, ErrCursorMismatch):
		return "cursor_mismatch"
	case errors.Is(err, ErrCursorPastEnd):
		return "cursor_past_end"
	default:
		return "transcript_unavailable"
	}
}
