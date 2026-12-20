package approvaljudge

import (
	"slices"
	"strings"
)

func Patterns(commands [][]string, choice []int) []string {
	var patterns []string
	for c, keep := range choice {
		pattern := strings.Join(commands[c], " ")
		if keep > 0 {
			pattern = strings.Join(commands[c][:keep], " ") + " *"
		}
		if !slices.Contains(patterns, pattern) {
			patterns = append(patterns, pattern)
		}
	}
	return patterns
}
