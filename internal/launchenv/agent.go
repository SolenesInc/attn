package launchenv

import (
	"slices"
	"strings"
)

func Without(env []string, keys ...string) []string {
	out := make([]string, 0, len(env))
	for _, entry := range env {
		key, _, _ := strings.Cut(entry, "=")
		if !slices.Contains(keys, key) {
			out = append(out, entry)
		}
	}
	return out
}
