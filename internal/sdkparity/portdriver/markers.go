package portdriver

import (
	"bytes"
	"encoding/json"
	"fmt"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/claudesdk"
)

// Markers is what a scenario's markers stand for in a run: Env is the host's environment for `$parent:<NAME>`,
// Sessions the first session id each earlier query yielded for `$session:N`, MCP each server's mcpServers entry for
// `$mcp:<name>`, and Tasks the task_id of each system/task_started message the query yielded for `$task:N`.
type Markers struct {
	Env      []string
	Sessions []string
	MCP      map[string]json.RawMessage
	Tasks    []string
}

// ResolveMarkers resolves only `$parent:<NAME>` against env, for options that carry no other marker.
func ResolveMarkers(options json.RawMessage, env []string) (json.RawMessage, error) {
	return Markers{Env: env}.Resolve(options)
}

// Resolve replaces each marker string in v with what it stands for, and leaves out an object member whose
// `$parent:<NAME>` the host does not hold, as the reference's env option leaves out a variable its parent lacks.
// Objects keep their key order.
func (m Markers) Resolve(v json.RawMessage) (json.RawMessage, error) {
	r := markers{Markers: m}
	resolved, _ := r.walk(v)
	if r.bad != nil {
		return nil, r.bad
	}
	return resolved, nil
}

type markers struct {
	Markers
	bad error
}

func (r *markers) walk(v json.RawMessage) (json.RawMessage, bool) {
	v = bytes.TrimSpace(v)
	if len(v) == 0 {
		return v, true
	}
	switch v[0] {
	case '{':
		var object claudesdk.Record[json.RawMessage]
		if err := json.Unmarshal(v, &object); err != nil {
			r.bad = err
			return v, true
		}
		kept := claudesdk.Record[json.RawMessage]{}
		for _, f := range object {
			if resolved, ok := r.walk(f.Value); ok {
				kept = append(kept, claudesdk.Field[json.RawMessage]{Key: f.Key, Value: resolved})
			}
		}
		return r.encode(kept), true
	case '[':
		var list []json.RawMessage
		if err := json.Unmarshal(v, &list); err != nil {
			r.bad = err
			return v, true
		}
		for i, x := range list {
			resolved, ok := r.walk(x)
			if !ok {
				r.bad = fmt.Errorf("%s in a list: the host has no such variable", x)
			}
			list[i] = resolved
		}
		return r.encode(list), true
	case '"':
		var s string
		if err := json.Unmarshal(v, &s); err != nil {
			r.bad = err
			return v, true
		}
		if name, ok := strings.CutPrefix(s, "$parent:"); ok {
			return r.parent(name)
		}
		if n, ok := strings.CutPrefix(s, "$session:"); ok {
			return r.nth(s, n, r.Sessions), true
		}
		if n, ok := strings.CutPrefix(s, "$task:"); ok {
			return r.nth(s, n, r.Tasks), true
		}
		if name, ok := strings.CutPrefix(s, "$mcp:"); ok {
			if entry, ok := r.MCP[name]; ok {
				return entry, true
			}
			r.bad = fmt.Errorf("%s: the scenario declares no MCP server %s", s, name)
		}
	}
	return v, true
}

func (r *markers) parent(name string) (json.RawMessage, bool) {
	for _, kv := range r.Env {
		if k, val, _ := strings.Cut(kv, "="); k == name {
			return r.encode(val), true
		}
	}
	return nil, false
}

func (r *markers) nth(marker, n string, values []string) json.RawMessage {
	i, err := strconv.Atoi(n)
	if err != nil || i < 0 || i >= len(values) || values[i] == "" {
		r.bad = fmt.Errorf("%s: the run has no such id yet", marker)
		return nil
	}
	return r.encode(values[i])
}

func (r *markers) encode(v any) json.RawMessage {
	b, err := json.Marshal(v)
	if err != nil {
		r.bad = err
	}
	return b
}

// SessionID is the session_id a yielded message carries, or "" when it carries none.
func SessionID(raw json.RawMessage) string {
	var m struct {
		SessionID string `json:"session_id"`
	}
	_ = json.Unmarshal(raw, &m)
	return m.SessionID
}

// TaskStarted is the task_id of a system/task_started message, or "" for any other message.
func TaskStarted(m claudesdk.Message) string {
	if m.Type != "system" || m.Subtype != "task_started" {
		return ""
	}
	var t struct {
		TaskID string `json:"task_id"`
	}
	_ = json.Unmarshal(m.Raw, &t)
	return t.TaskID
}
