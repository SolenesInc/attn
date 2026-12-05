package review

import (
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/textdiff"
)

// diffBudget bounds the search steps of one diff. Measured on 2026-11-10 on
// the user's Mac: a 5,000-line file rewritten whole takes 20M steps (46 ms),
// a 50,000-line file with a tenth of its lines changed 46M (89 ms); half of
// that file changed would take seconds. Past the budget the rest of the diff
// is one replaced block, and the caller says so.
const diffBudget = 100_000_000

// lineMap carries line numbers of one text into another. A line that survives
// maps to its line in the other text; a changed line maps to the lines that
// replaced it.
type lineMap struct {
	kept     []int
	lo, hi   []int
	length   int
	complete bool
}

func newLineMap(from, to []string) lineMap {
	fromChanged, toChanged, complete := textdiff.Changed(from, to, diffBudget)
	m := lineMap{kept: make([]int, len(from)), lo: make([]int, len(from)), hi: make([]int, len(from)), length: len(to), complete: complete}
	i, j := 0, 0
	for {
		i0, j0 := i, j
		for i < len(from) && fromChanged[i] {
			i++
		}
		for j < len(to) && toChanged[j] {
			j++
		}
		for k := i0; k < i; k++ {
			m.lo[k], m.hi[k] = j0+1, j
		}
		if i >= len(from) || j >= len(to) {
			return m
		}
		m.kept[i] = j + 1
		i++
		j++
	}
}

// span maps the lines from..to, 1-based and inside the text, to the lines that
// show them in the other text. A range whose lines are all gone maps to the
// one line where they were. ok is false when the other text is empty, so no
// line shows them.
func (m lineMap) span(from, to int) (start, end int, ok bool) {
	if m.length == 0 {
		return 0, 0, false
	}
	start, end = m.kept[from-1], m.kept[to-1]
	if start == 0 {
		start = m.lo[from-1]
	}
	if end == 0 {
		end = m.hi[to-1]
	}
	if end < start {
		start = min(max(start, 1), m.length)
		end = start
	}
	return start, end, true
}

// withHeads gives each row the line at head that it shows: a line now through
// the map from head to now, and a line removed since head through the map from
// base to head.
func withHeads(rows []protocol.ReviewRow, base, head, now []string) {
	if head == nil {
		return
	}
	nowToHead := make(map[int]int)
	if now != nil {
		for line, kept := range newLineMap(head, now).kept {
			if kept > 0 {
				nowToHead[kept] = line + 1
			}
		}
	}
	var baseToHead []int
	if base != nil {
		baseToHead = newLineMap(base, head).kept
	}
	for i := range rows {
		line := 0
		switch {
		case rows[i].Now != nil:
			line = nowToHead[*rows[i].Now]
		case rows[i].Old != nil && *rows[i].Old <= len(baseToHead):
			line = baseToHead[*rows[i].Old-1]
		}
		if line > 0 {
			rows[i].Head = protocol.Ptr(line)
		}
	}
}

// rows are the lines now..to of the text now with the change from base:
// unchanged and added lines, and the removed lines that sat between them.
func rows(base, now []string, from, to int) ([]protocol.ReviewRow, bool) {
	baseChanged, nowChanged, complete := textdiff.Changed(base, now, diffBudget)
	var out []protocol.ReviewRow
	i, j := 0, 0
	for i < len(base) || j < len(now) {
		switch {
		case i < len(base) && baseChanged[i]:
			if next := j + 1; next >= from && next <= to+1 {
				out = append(out, protocol.ReviewRow{Kind: "-", Old: protocol.Ptr(i + 1), Text: base[i]})
			}
			i++
		case j < len(now) && nowChanged[j]:
			if line := j + 1; line >= from && line <= to {
				out = append(out, protocol.ReviewRow{Kind: "+", Now: protocol.Ptr(line), Text: now[j]})
			}
			j++
		default:
			if line := j + 1; line >= from && line <= to {
				out = append(out, protocol.ReviewRow{Kind: " ", Old: protocol.Ptr(i + 1), Now: protocol.Ptr(line), Text: now[j]})
			}
			i++
			j++
		}
	}
	return out, complete
}
