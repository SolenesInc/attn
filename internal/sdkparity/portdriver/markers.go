package portdriver

import (
	"bytes"
	"encoding/json"
	"fmt"
	"strings"

	"github.com/victorarias/attn/internal/claudesdk"
)

var resolveMarkers = ResolveMarkers

// ResolveMarkers replaces each `$parent:<NAME>` string in options with the host's variable NAME, and leaves out an
// object member whose variable the host does not hold, as the reference's env option leaves out a variable its
// parent lacks. Objects keep their key order. The `$session:N` and `$mcp:<name>` markers belong to the sessions and
// mcp families.
func ResolveMarkers(options json.RawMessage, env []string) (json.RawMessage, error) {
	r := markers{env: env}
	resolved, _ := r.walk(options)
	if r.bad != nil {
		return nil, r.bad
	}
	return resolved, nil
}

type markers struct {
	env []string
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
		if strings.HasPrefix(s, "$session:") || strings.HasPrefix(s, "$mcp:") {
			r.bad = fmt.Errorf("the marker %s is not ported", s)
		}
	}
	return v, true
}

func (r *markers) parent(name string) (json.RawMessage, bool) {
	for _, kv := range r.env {
		if k, val, _ := strings.Cut(kv, "="); k == name {
			return r.encode(val), true
		}
	}
	return nil, false
}

func (r *markers) encode(v any) json.RawMessage {
	b, err := json.Marshal(v)
	if err != nil {
		r.bad = err
	}
	return b
}
