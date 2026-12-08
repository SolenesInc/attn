package timeline

import (
	"strings"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/protocol"
)

const (
	// SubjectWidth is the characters of a subject or summary a row carries. Receipt (Sigma present.ts): of 132,956
	// calls in 400 Claude Code sessions, 83% of commands, paths and patterns are this long or shorter; a row draws one
	// line of it either way.
	SubjectWidth = 240
	// DiffLines is the lines of a diff a row carries. Receipt (Sigma present.ts): of 7,387 edits in those sessions the
	// largest changed 375 lines and 99% changed 62 or fewer.
	DiffLines = 200
	// ErrorChars is what a failed call shows at least. Receipt (Sigma present.ts): of 2,741 errors in those sessions 95%
	// fit.
	ErrorChars = 4096
)

// outputChars is the characters of a call's output a row carries, by kind. Receipt (Sigma present.ts): of 58,656
// commands in those sessions 94.6% print 4,096 characters or fewer; of 71,538 other results 80.5% fit 1,024. An edit
// shows its diff and a plan nothing.
var outputChars = map[chatlog.ToolKind]int{
	chatlog.ToolExecute: 4096,
	chatlog.ToolRead:    1024,
	chatlog.ToolSearch:  1024,
	chatlog.ToolFetch:   1024,
	chatlog.ToolAgent:   1024,
	chatlog.ToolOther:   1024,
	chatlog.ToolEdit:    0,
	chatlog.ToolPlan:    0,
}

// OutputChars is the most of a call's output a row of that kind carries.
func OutputChars(kind chatlog.ToolKind) int { return outputChars[kind] }

func oneLine(text string) string {
	line, _, _ := strings.Cut(text, "\n")
	if runes := []rune(line); len(runes) > SubjectWidth {
		return string(runes[:SubjectWidth-1]) + "…"
	}
	return line
}

func optional(text string) *string {
	if text == "" {
		return nil
	}
	return &text
}

func presentOutput(kind chatlog.ToolKind, out chatlog.Output, status chatlog.CallStatus) *protocol.ChatCallOutput {
	limit := outputChars[kind]
	if status == chatlog.CallRunning && limit == 0 {
		limit = outputChars[chatlog.ToolOther]
	}
	if status == chatlog.CallFailed {
		limit = max(limit, ErrorChars)
	}
	whole := strings.TrimRight(strings.ReplaceAll(out.Text, "\r\n", "\n"), "\n")
	if limit == 0 || whole == "" {
		return nil
	}
	if len(whole) <= limit {
		return &protocol.ChatCallOutput{Text: whole, Truncated: truthy(out.Truncated)}
	}
	if kind != chatlog.ToolExecute {
		return &protocol.ChatCallOutput{Text: validPrefix(whole, limit), Truncated: truthy(true)}
	}
	cut := validSuffix(whole, limit)
	if line := strings.IndexByte(cut, '\n'); line >= 0 {
		cut = cut[line+1:]
	}
	return &protocol.ChatCallOutput{Text: cut, Truncated: truthy(true)}
}

func presentDiff(d *chatlog.Diff) *protocol.ChatCallDiff {
	if d == nil {
		return nil
	}
	lines := strings.Split(d.Patch, "\n")
	patch, truncated := d.Patch, d.Truncated
	if len(lines) > DiffLines {
		patch, truncated = strings.Join(lines[:DiffLines], "\n"), true
	}
	return &protocol.ChatCallDiff{Added: d.Added, Removed: d.Removed, Patch: patch, Truncated: truthy(truncated)}
}

func truthy(b bool) *bool {
	if !b {
		return nil
	}
	return &b
}

func validPrefix(s string, n int) string {
	for n > 0 && n < len(s) && !isRuneStart(s[n]) {
		n--
	}
	return s[:n]
}

func validSuffix(s string, n int) string {
	from := len(s) - n
	for from < len(s) && !isRuneStart(s[from]) {
		from++
	}
	return s[from:]
}

func isRuneStart(b byte) bool { return b&0xC0 != 0x80 }
