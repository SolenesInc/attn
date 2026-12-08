// Package timeline makes a chat's timeline from its log, as Sigma's timeline/watch and timeline/rows did: the rows a
// screen draws and how the chat stands, the window of newest entries a screen opens with, older rows on request, and
// the operations that turn the timeline a screen holds into the newest one. Its wire shapes are the Chat* models of
// internal/protocol/schema/main.tsp.
package timeline

import (
	"encoding/json"

	"github.com/victorarias/attn/internal/protocol"
)

const (
	// WindowMin is how many of the newest entries a window holds at least, and WindowMax how many it holds before the
	// oldest leave it down to WindowMin: Sigma's Window defaults, which the app's chat reader was built and tested
	// against (Sigma protocol Window, 3c47d5f).
	WindowMin = 50
	WindowMax = 2 * WindowMin
	// PageRows is how many rows chat_rows answers when its caller names no limit: Sigma's TIMELINE_ROWS, a default the
	// app overrides.
	PageRows = 40
)

// Timeline is what a screen holds of a chat: rows oldest first, the entry before them, and how the chat stands.
type Timeline struct {
	Conversation string
	Rows         []Row
	// Before is the entry just before the window; 0 when the window starts the chat.
	Before int64
	State  protocol.ChatState
}

// Row is one row as a screen receives it: its id and its JSON, one of the Chat*Row models.
type Row struct {
	ID   string
	JSON json.RawMessage
}

func (t Timeline) wire() protocol.ChatTimeline {
	return protocol.ChatTimeline{Conversation: t.Conversation, Rows: rawRows(t.Rows), Before: nonzero(t.Before), State: t.State}
}

func (t Timeline) MarshalJSON() ([]byte, error) { return json.Marshal(t.wire()) }

// Page is the answer of chat_rows.
type Page struct {
	Rows   []Row
	Before int64
}

func (p Page) MarshalJSON() ([]byte, error) {
	return json.Marshal(protocol.ChatRowsPage{Rows: rawRows(p.Rows), Before: nonzero(p.Before)})
}

func rawRows(rows []Row) []any {
	raw := make([]any, len(rows))
	for i, r := range rows {
		raw[i] = r.JSON
	}
	return raw
}

func nonzero(n int64) *int {
	if n == 0 {
		return nil
	}
	v := int(n)
	return &v
}

// Start is the load a courier opens with: the whole timeline.
func Start(t Timeline) ([]byte, error) {
	return json.Marshal([]protocol.ChatTimelineStart{{Tag: "timeline", Timeline: t.wire()}})
}

// Change is a load of the operations that turn what a screen holds into the newest timeline.
func Change(ops []Op) ([]byte, error) {
	raw := make([]any, len(ops))
	for i, op := range ops {
		raw[i] = op
	}
	return json.Marshal([]protocol.ChatTimelineChange{{Tag: "change", Ops: raw}})
}
