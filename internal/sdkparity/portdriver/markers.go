package portdriver

import (
	"encoding/json"
	"fmt"
	"strings"
)

// resolveMarkers replaces each `$parent:<NAME>` string in options with the host's variable NAME. The `$session:N` and
// `$mcp:<name>` markers belong to the sessions and mcp families.
func resolveMarkers(options json.RawMessage, env []string) (json.RawMessage, error) {
	var v any
	if err := json.Unmarshal(options, &v); err != nil {
		return nil, err
	}
	var bad error
	var walk func(any) any
	walk = func(v any) any {
		switch v := v.(type) {
		case map[string]any:
			for k, x := range v {
				v[k] = walk(x)
			}
		case []any:
			for i, x := range v {
				v[i] = walk(x)
			}
		case string:
			if name, ok := strings.CutPrefix(v, "$parent:"); ok {
				for _, kv := range env {
					if k, val, _ := strings.Cut(kv, "="); k == name {
						return val
					}
				}
				bad = fmt.Errorf("%s: the host has no variable %s", v, name)
			}
			if strings.HasPrefix(v, "$session:") || strings.HasPrefix(v, "$mcp:") {
				bad = fmt.Errorf("the marker %s is not ported", v)
			}
		}
		return v
	}
	v = walk(v)
	if bad != nil {
		return nil, bad
	}
	return json.Marshal(v)
}
