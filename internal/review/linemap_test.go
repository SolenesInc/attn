package review

import (
	"testing"

	"pgregory.net/rapid"
)

func linesFrom(t *rapid.T, label string) []string {
	return rapid.SliceOfN(rapid.SampledFrom([]string{"a", "b", "c", "d", "}", ""}), 0, 40).Draw(t, label)
}

func edited(t *rapid.T, from []string) []string {
	out := append([]string{}, from...)
	for _, op := range rapid.SliceOfN(rapid.IntRange(0, 2), 0, 8).Draw(t, "edits") {
		at := rapid.IntRange(0, len(out)).Draw(t, "at")
		switch {
		case op == 0:
			out = append(out[:at], append([]string{rapid.SampledFrom([]string{"a", "x", "y", ""}).Draw(t, "line")}, out[at:]...)...)
		case op == 1 && at < len(out):
			out = append(out[:at], out[at+1:]...)
		case at < len(out):
			out[at] = rapid.SampledFrom([]string{"a", "x", "z"}).Draw(t, "replacement")
		}
	}
	return out
}

func TestLineMapIsTheIdentityWithNoChange(t *testing.T) {
	rapid.Check(t, func(t *rapid.T) {
		lines := linesFrom(t, "lines")
		if len(lines) == 0 {
			return
		}
		m := newLineMap(lines, lines)
		from := rapid.IntRange(1, len(lines)).Draw(t, "from")
		to := rapid.IntRange(from, len(lines)).Draw(t, "to")
		if start, end, ok := m.span(from, to); !ok || start != from || end != to {
			t.Fatalf("span(%d, %d) = %d, %d, %t with no change", from, to, start, end, ok)
		}
	})
}

func TestLineMapNeverReordersLines(t *testing.T) {
	rapid.Check(t, func(t *rapid.T) {
		head := linesFrom(t, "head")
		now := edited(t, head)
		m := newLineMap(head, now)
		last := 0
		for i, line := range m.kept {
			if line == 0 {
				continue
			}
			if line <= last {
				t.Fatalf("head line %d maps to %d, after an earlier line mapped to %d", i+1, line, last)
			}
			if head[i] != now[line-1] {
				t.Fatalf("head line %d %q maps to now line %d %q", i+1, head[i], line, now[line-1])
			}
			last = line
		}
		if len(head) == 0 {
			return
		}
		from := rapid.IntRange(1, len(head)).Draw(t, "from")
		later := rapid.IntRange(from, len(head)).Draw(t, "later")
		to := rapid.IntRange(later, len(head)).Draw(t, "to")
		start, end, ok := m.span(from, to)
		laterStart, laterEnd, _ := m.span(later, to)
		if ok != (len(now) > 0) {
			t.Fatalf("span(%d, %d) reports ok=%t into %d lines", from, to, ok, len(now))
		}
		if ok && (start < 1 || end > len(now)) {
			t.Fatalf("span(%d, %d) = %d, %d, outside the %d lines now", from, to, start, end, len(now))
		}
		if start > end {
			t.Fatalf("span(%d, %d) = %d, %d runs backwards", from, to, start, end)
		}
		if laterStart < start || laterEnd < end {
			t.Fatalf("span(%d, %d) = %d, %d starts before span(%d, %d) = %d, %d", later, to, laterStart, laterEnd, from, to, start, end)
		}
	})
}
