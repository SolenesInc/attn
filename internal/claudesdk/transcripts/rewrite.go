package transcripts

import (
	"bytes"
	"encoding/json"

	"github.com/victorarias/attn/internal/claudesdk"
)

// changedKinds are the kinds of line a copy drops or writes anew.
var changedKinds = []string{"file-history-delta", "file-history-snapshot", "worktree-state", "bridge-session"}

var nameKinds = []string{"custom-title", "ai-title", "agent-name"}

// rewrite is what the fork's transcript holds for a line above the cut whose state belongs to the source session
// alone. Any other line goes over as it is.
func (c *forkCopy) rewrite(e entry) (lines []string, changed bool) {
	if !e.object {
		return nil, c.namesChangedKind(e.text)
	}
	switch e.kind {
	case "file-history-delta":
		return nil, true
	case "custom-title", "ai-title", "agent-name":
		return nil, c.o.WithoutNames
	case "file-history-snapshot":
		return []string{withoutBackups(e)}, true
	case "worktree-state":
		return []string{c.leaveWorktree(e)}, true
	case "bridge-session":
		return leaveBridge(e), true
	}
	return nil, false
}

func withoutBackups(e entry) string {
	f := e.canonical()
	snapshot, _ := f.last("snapshot")
	inner, _ := readFields(snapshot)
	return f.set("snapshot", json.RawMessage(inner.set("trackedFileBackups", json.RawMessage("{}")).text())).text()
}

func (c *forkCopy) namesChangedKind(text []byte) bool {
	kinds := changedKinds
	if c.o.WithoutNames {
		kinds = append(kinds, nameKinds...)
	}
	for _, kind := range kinds {
		if bytes.Contains(text, []byte(`"`+kind+`"`)) {
			return true
		}
	}
	return false
}

func (c *forkCopy) leaveWorktree(e entry) string {
	c.result.LeftWorktree = claudesdk.Opt[string]{}
	f := e.canonical()
	session, _ := f.last("worktreeSession")
	inner, _ := readFields(session)
	if path, ok := (entry{fields: inner}).str("worktreePath"); ok {
		c.result.LeftWorktree = claudesdk.Value(path)
	}
	return f.set("worktreeSession", json.RawMessage("null")).text()
}

type closedBridge struct {
	Type            string          `json:"type"`
	SessionID       json.RawMessage `json:"sessionId,omitempty"`
	BridgeSessionID string          `json:"bridgeSessionId"`
	LastSequenceNum int             `json:"lastSequenceNum"`
}

// leaveBridge follows an open Remote Control bridge with the line that closes it.
func leaveBridge(e entry) []string {
	if !e.is("bridgeSessionId") {
		return nil
	}
	closed := closedBridge{Type: "bridge-session"}
	closed.SessionID, _ = e.fields.last("sessionId")
	data, err := json.Marshal(closed)
	if err != nil {
		panic(err)
	}
	return []string{string(e.text), claudesdk.JSONStringify(data)}
}

// renamePlan renames the plan in the last slug the line names, as text.
func (c *forkCopy) renamePlan(raw []byte) string {
	from := `"slug":` + quote(c.o.Plan.From)
	i := bytes.LastIndex(raw, []byte(from))
	if c.o.Plan.From == "" || i < 0 {
		return string(raw)
	}
	return string(raw[:i]) + `"slug":` + quote(c.o.Plan.To) + string(raw[i+len(from):])
}
