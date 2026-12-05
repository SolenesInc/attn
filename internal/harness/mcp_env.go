package harness

import (
	"maps"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/launchenv"
)

func UserEnvLookup(h Host) func(string) string {
	env := UserEnv(h)
	return func(name string) string {
		return launchenv.Lookup(env, name)
	}
}

func SingleEnvRef(value string) (string, bool) {
	if !strings.HasPrefix(value, "${") || !strings.HasSuffix(value, "}") {
		return "", false
	}
	name := value[2 : len(value)-1]
	if !validEnvRefName(name) {
		return "", false
	}
	return name, true
}

func BearerEnvRef(headerName, value string) (string, bool) {
	if !strings.EqualFold(strings.TrimSpace(headerName), "Authorization") {
		return "", false
	}
	if len(value) <= len("Bearer ") || !strings.EqualFold(value[:len("Bearer ")], "Bearer ") {
		return "", false
	}
	return SingleEnvRef(strings.TrimSpace(value[len("Bearer "):]))
}

func HasEnvRef(value string) bool {
	for i := 0; i < len(value); i++ {
		if value[i] == '$' && i+1 < len(value) && value[i+1] == '{' {
			end := strings.IndexByte(value[i+2:], '}')
			if end > 0 && validEnvRefName(value[i+2:i+2+end]) {
				return true
			}
		}
	}
	return false
}

func ExpandEnvTemplate(value string, lookup func(string) string) string {
	if !HasEnvRef(value) {
		return value
	}
	var out strings.Builder
	out.Grow(len(value))
	for i := 0; i < len(value); {
		if value[i] == '$' && i+1 < len(value) && value[i+1] == '{' {
			end := strings.IndexByte(value[i+2:], '}')
			if end > 0 {
				name := value[i+2 : i+2+end]
				if validEnvRefName(name) {
					if lookup != nil {
						out.WriteString(lookup(name))
					}
					i += end + 3
					continue
				}
			}
		}
		out.WriteByte(value[i])
		i++
	}
	return out.String()
}

func ExpandEnvMap(values map[string]string, lookup func(string) string) map[string]string {
	if len(values) == 0 {
		return nil
	}
	out := make(map[string]string, len(values))
	for _, key := range slices.Sorted(maps.Keys(values)) {
		out[key] = ExpandEnvTemplate(values[key], lookup)
	}
	return out
}

func validEnvRefName(name string) bool {
	if name == "" {
		return false
	}
	for i := 0; i < len(name); i++ {
		c := name[i]
		if i == 0 {
			if !((c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || c == '_') {
				return false
			}
			continue
		}
		if !((c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '_') {
			return false
		}
	}
	return true
}
