package timeline

import (
	"encoding/json"

	"github.com/victorarias/attn/internal/protocol"
)

const (
	// WindowMin is how many of the newest entries a window holds at least, and WindowMax how many it holds before the
	// oldest leave it down to WindowMin: the window the app's chat reader was built and tested against (3c47d5f).
	WindowMin = 50
	WindowMax = 2 * WindowMin
	// PageRows is how many rows chat_rows answers when its caller names no limit, a default the app overrides.
	PageRows = 40
)

type Timeline struct {
	Conversation string
	Rows         []Row
	Before       int64
	State        protocol.ChatState
}

type Row struct {
	ID   string
	JSON json.RawMessage
}

func (t Timeline) wire() protocol.ChatTimeline {
	return protocol.ChatTimeline{Conversation: t.Conversation, Rows: rawRows(t.Rows), Before: nonzero(t.Before), State: t.State}
}

func (t Timeline) MarshalJSON() ([]byte, error) { return json.Marshal(t.wire()) }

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

func Start(t Timeline) ([]byte, error) {
	return json.Marshal([]protocol.ChatTimelineStart{{Tag: "timeline", Timeline: t.wire()}})
}

func Change(ops []Op) ([]byte, error) {
	raw := make([]any, len(ops))
	for i, op := range ops {
		raw[i] = op
	}
	return json.Marshal([]protocol.ChatTimelineChange{{Tag: "change", Ops: raw}})
}
