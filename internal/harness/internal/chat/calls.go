package chat

import (
	"encoding/json"
	"strings"

	"github.com/victorarias/attn/internal/chatlog"
)

const (
	// outputMax is the characters of a call's output a call entry keeps: timeline.OutputChars' largest, the 4,096
	// characters 94.6% of 58,656 Claude Code commands print or fewer.
	outputMax = 4096
	// patchLines is the lines of a diff a call entry keeps: timeline.DiffLines, past the 62 lines 99% of 7,387 Claude
	// Code edits changed.
	patchLines = 200
)

func Bound(text string, tail bool) chatlog.Output {
	r := []rune(text)
	if len(r) <= outputMax {
		return chatlog.Output{Text: text}
	}
	if tail {
		return chatlog.Output{Text: string(r[len(r)-outputMax:]), Truncated: true}
	}
	return chatlog.Output{Text: string(r[:outputMax]), Truncated: true}
}

func Diff(old, new string) *chatlog.Diff {
	var removed []string
	if old != "" {
		removed = strings.Split(strings.TrimSuffix(old, "\n"), "\n")
	}
	var added []string
	if new != "" {
		added = strings.Split(strings.TrimSuffix(new, "\n"), "\n")
	}
	var patch []string
	for _, l := range removed {
		patch = append(patch, "-"+l)
	}
	for _, l := range added {
		patch = append(patch, "+"+l)
	}
	return Patch(patch)
}

// Patch is the diff whose lines start with "-", "+" or " ".
func Patch(lines []string) *chatlog.Diff {
	d := &chatlog.Diff{}
	for _, l := range lines {
		switch {
		case strings.HasPrefix(l, "+"):
			d.Added++
		case strings.HasPrefix(l, "-"):
			d.Removed++
		}
	}
	if len(lines) > patchLines {
		lines, d.Truncated = lines[:patchLines], true
	}
	d.Patch = strings.Join(lines, "\n")
	return d
}

var (
	subjectKeys     = []string{"command", "CommandLine", "file_path", "notebook_path", "path", "pattern", "url", "query", "description"}
	descriptionKeys = []string{"description", "toolSummary"}
)

func Subject(input json.RawMessage) string { return firstText(input, subjectKeys) }

// Description is what the agent said the call with this input does.
func Description(input json.RawMessage) string { return firstText(input, descriptionKeys) }

func firstText(input json.RawMessage, keys []string) string {
	var args map[string]any
	if json.Unmarshal(input, &args) != nil {
		return ""
	}
	for _, key := range keys {
		if s, ok := args[key].(string); ok && s != "" {
			return s
		}
	}
	return ""
}

func ParseMCPName(name string) (server, tool string, ok bool) {
	rest, found := strings.CutPrefix(name, "mcp__")
	if !found {
		return "", "", false
	}
	server, tool, found = strings.Cut(rest, "__")
	if !found || server == "" || tool == "" {
		return "", "", false
	}
	return server, tool, true
}
