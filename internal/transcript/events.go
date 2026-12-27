package transcript

import (
	"bytes"
	"encoding/json"
	"errors"
	"regexp"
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
