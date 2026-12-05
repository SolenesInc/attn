package livedoc

import (
	"unicode"

	"github.com/victorarias/attn/internal/textdiff"
)

// Diff answers splices that turn a into b, each at offsets in the text the splice before it left:
// whole lines first, then words inside the lines that differ, so an outside write is attributed
// word by word.
func Diff(a, b string) []Splice {
	var out []Splice
	shift := 0
	for _, lines := range changed(a, b, lineBounds(a), lineBounds(b)) {
		oldText, newText := a[lines.aStart:lines.aEnd], b[lines.bStart:lines.bEnd]
		for _, words := range changed(oldText, newText, wordBounds(oldText), wordBounds(newText)) {
			out = append(out, Splice{
				At:  lines.aStart + words.aStart + shift,
				Del: words.aEnd - words.aStart,
				Ins: newText[words.bStart:words.bEnd],
			})
			shift += (words.bEnd - words.bStart) - (words.aEnd - words.aStart)
		}
	}
	return out
}

// diffBudget bounds the search steps of one diff, of lines or of words inside changed lines; past it
// the rest of the passage is one splice. On the largest Notebook file (651 KB, 1,478 lines,
// 2026-12-05) five agent rewrites, each 20 scattered word edits, a rewritten 60-line section and a new
// paragraph, diff in 11-19 ms to 26-38 splices, 600 scattered changed lines in 71 ms, and a whole-file
// rewrite in 100 ms to one splice. 10M steps gave the same splices in 86-145 ms.
const diffBudget = 1_000_000

type hunk struct{ aStart, aEnd, bStart, bEnd int }

func (h hunk) size() int { return max(h.aEnd-h.aStart, h.bEnd-h.bStart) }

// changed answers the byte ranges where a and b differ, in order, given each text cut into tokens:
// token i of a is a[ab[i]:ab[i+1]]. Two ranges whose kept text between them is no longer than either
// become one, so a rewritten passage is one change rather than new words threaded through the old
// spaces and short words it happened to keep.
func changed(a, b string, ab, bb []int) []hunk {
	var out []hunk
	for _, h := range tokenHunks(a, b, ab, bb) {
		if n := len(out); n > 0 && h.aStart-out[n-1].aEnd <= min(out[n-1].size(), h.size()) {
			out[n-1].aEnd, out[n-1].bEnd = h.aEnd, h.bEnd
			continue
		}
		out = append(out, h)
	}
	return out
}

func tokenHunks(a, b string, ab, bb []int) []hunk {
	aChanged, bChanged, _ := textdiff.Changed(tokens(a, ab), tokens(b, bb), diffBudget)
	var out []hunk
	i, j := 0, 0
	for {
		i0, j0 := i, j
		for i < len(aChanged) && aChanged[i] {
			i++
		}
		for j < len(bChanged) && bChanged[j] {
			j++
		}
		if i > i0 || j > j0 {
			out = append(out, hunk{ab[i0], ab[i], bb[j0], bb[j]})
		}
		if i >= len(aChanged) || j >= len(bChanged) {
			return out
		}
		i, j = i+1, j+1
	}
}

func tokens(text string, bounds []int) []string {
	out := make([]string, len(bounds)-1)
	for i := range out {
		out[i] = text[bounds[i]:bounds[i+1]]
	}
	return out
}

func lineBounds(text string) []int {
	bounds := []int{0}
	for i := 0; i < len(text); i++ {
		if text[i] == '\n' {
			bounds = append(bounds, i+1)
		}
	}
	if bounds[len(bounds)-1] != len(text) {
		bounds = append(bounds, len(text))
	}
	return bounds
}

// wordBounds cuts text into runs of letters and digits, runs of spaces, and single other characters.
func wordBounds(text string) []int {
	bounds := []int{0}
	class := func(r rune) int {
		switch {
		case unicode.IsLetter(r) || unicode.IsDigit(r) || r == '_':
			return 1
		case unicode.IsSpace(r):
			return 2
		}
		return 0
	}
	prev := -1
	for i, r := range text {
		c := class(r)
		if i > 0 && (c != prev || c == 0) {
			bounds = append(bounds, i)
		}
		prev = c
	}
	if len(text) > 0 {
		bounds = append(bounds, len(text))
	}
	return bounds
}
