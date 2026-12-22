package hooks

import (
	"encoding/json"
	"strings"
	"unicode/utf16"
)

// Claude Code 2.1.354 passes on a hook's additionalContext whole up to 10,000 UTF-16 units, and swaps a longer one for a file path and a preview.
const additionalContextUnits = 10_000

const subagentsWithoutTheParentsPrompt = "^(?!fork$)"

func ForSubagents(launchMap string) map[string][]HookEntry {
	if launchMap == "" {
		return nil
	}
	var outputs []Hook
	for _, block := range blocksOfWholeLines(launchMap, additionalContextUnits) {
		output, _ := json.Marshal(map[string]any{"hookSpecificOutput": map[string]string{"hookEventName": "SubagentStart", "additionalContext": block}})
		outputs = append(outputs, Hook{Type: "command", Command: "printf", Args: []string{"%s", withoutPlaceholders(output)}})
	}
	return map[string][]HookEntry{"SubagentStart": {{Matcher: subagentsWithoutTheParentsPrompt, Hooks: outputs}}}
}

// Claude Code 2.1.354 expands ${CLAUDE_PROJECT_DIR} in a hook's args, and drops a hook whose args name ${CLAUDE_PLUGIN_ROOT} or ${CLAUDE_PLUGIN_DATA}.
func withoutPlaceholders(output []byte) string {
	return strings.ReplaceAll(string(output), "$", `\u0024`)
}

func blocksOfWholeLines(text string, limit int) []string {
	var blocks []string
	start, end, units := 0, 0, 0
	for line := range strings.SplitAfterSeq(text, "\n") {
		size := utf16Units(line)
		if end > start && units+size > limit {
			blocks = append(blocks, text[start:end])
			start, units = end, 0
		}
		end += len(line)
		units += size
	}
	return append(blocks, text[start:end])
}

func utf16Units(text string) int {
	units := 0
	for _, r := range text {
		units += utf16.RuneLen(r)
	}
	return units
}
