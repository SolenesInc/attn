package livedoc_test

import (
	"math/rand/v2"
	"strings"
	"testing"
	"unicode"

	"github.com/victorarias/attn/internal/livedoc"
	"github.com/victorarias/attn/internal/textdiff"
	"pgregory.net/rapid"
)

type diffCase struct {
	A       string           `json:"a"`
	B       string           `json:"b"`
	Splices []livedoc.Splice `json:"splices"`
}

type classRange struct {
	From  rune `json:"from"`
	To    rune `json:"to"`
	Class int  `json:"class"`
}

func diffed(a, b string) diffCase {
	return diffCase{A: a, B: b, Splices: livedoc.Diff(a, b)}
}

const (
	nbsp     = "\xc2\xa0"
	nextLine = "\xc2\x85"
	emSpace  = "\xe2\x80\x83"
	acute    = "\xcc\x81"
	grave    = "\xcc\x80"
	joiner   = "\xe2\x80\x8d"
)

var diffPieces = []string{"alpha", "b", "gamma", " ", " ", "  ", "\n", "\r\n", "\t", ".", ",", "_", "7", "é", "日", "x²", "½", "Ⅻ", "Ⓐ", "का", "े", "e" + acute, nbsp, nextLine, emSpace, "👩" + joiner + "💻"}

var diffs = rapid.Custom(func(t *rapid.T) diffCase {
	text := func(label string) string {
		return strings.Join(rapid.SliceOfN(rapid.SampledFrom(diffPieces), 0, 30).Draw(t, label), "")
	}
	a := text("a")
	if rapid.Bool().Draw(t, "unrelated") {
		return diffed(a, text("b"))
	}
	b := a
	for range rapid.IntRange(1, 4).Draw(t, "edits") {
		at := boundaries(b)
		i := rapid.IntRange(0, len(at)-1).Draw(t, "at")
		j := rapid.IntRange(i, min(i+8, len(at)-1)).Draw(t, "end")
		b = b[:at[i]] + rapid.SampledFrom(diffPieces).Draw(t, "ins") + b[at[j]:]
	}
	return diffed(a, b)
})

var diffCases = [][2]string{
	{"", ""},
	{"", "new\n"},
	{"old\n", ""},
	{"a\nb\n", "a\nb\n"},
	{"a\nc\n", "a\nb\nc\n"},
	{"no newline", "no newline\n"},
	{"red blue green", "red blue GREEN"},
	{"red blue green", "red green"},
	{"red blue green", "RED BLUE green"},
	{"one two three four five", "ONE two three four FIVE"},
	{"alpha b gamma", "ALPHA b GAMMA"},
	{"Title\nMiddle\nEnd\n", "Mine.\nTitle\nMiddle\nEnd\nTheirs.\n"},
	{"one\nkept\nthree\n", "ONE\nkept\nTHREE\n"},
	{"a long first line\nx\na long third line\n", "another opening\nx\nanother ending\n"},
	{"x² + y", "x³ + y"},
	{"Henry Ⅷ", "Henry Ⅸ"},
	{"½cup", "¼cup"},
	{"Ⓐgrade", "Ⓑgrade"},
	{"किताब", "किताबें"},
	{"cafe" + acute + "s", "cafe" + grave + "s"},
	{"non" + nbsp + "breaking here", "non breaking there"},
}

func budgetCases(t *testing.T) []diffCase {
	r := rand.New(rand.NewPCG(1, 2))
	drawn := func(n int, tokens []string) string {
		var b strings.Builder
		for range n {
			b.WriteString(tokens[r.IntN(len(tokens))])
		}
		return b.String()
	}
	lines := []string{"a\n", "b\n", "c\n"}
	words := []string{".", ",", ";"}
	cases := []diffCase{
		diffed(drawn(3000, lines), drawn(3000, lines)),
		diffed("head "+drawn(5000, words)+" tail", "head "+drawn(5000, words)+" tail"),
	}
	lineTokens := func(s string) []string { return strings.SplitAfter(s, "\n") }
	wordTokens := func(s string) []string { return strings.Split(s, "") }
	for i, tokens := range []func(string) []string{lineTokens, wordTokens} {
		if _, _, complete := textdiff.Changed(tokens(cases[i].A), tokens(cases[i].B), livedoc.DiffBudget); complete {
			t.Fatalf("budget case %d finishes inside the budget of %d steps", i, livedoc.DiffBudget)
		}
	}
	return cases
}

func wordClasses() []classRange {
	var out []classRange
	for r := rune(0); r <= unicode.MaxRune; r++ {
		class := livedoc.WordClass(r)
		if class == 0 {
			continue
		}
		if n := len(out); n > 0 && out[n-1].To == r-1 && out[n-1].Class == class {
			out[n-1].To = r
			continue
		}
		out = append(out, classRange{From: r, To: r, Class: class})
	}
	return out
}

var transformCases = [][2]livedoc.Op{
	{
		{ID: "a", Client: "c1", Splices: []livedoc.Splice{{At: 1, Del: 2, Ins: "xy"}}},
		{ID: "b", Client: "c2"},
	},
	{
		{ID: "a", Client: "c1", Splices: []livedoc.Splice{{At: 1, Del: 2, Ins: "xy"}}},
		{ID: "b", Client: "c2", Splices: []livedoc.Splice{{At: 0}}},
	},
	{
		{ID: "a", Client: "c2", Splices: []livedoc.Splice{{At: 0, Del: 6}}},
		{ID: "b", Client: "c1", Splices: []livedoc.Splice{{At: 2, Ins: "in"}, {At: 6, Del: 1, Ins: "out"}}},
	},
	{
		{ID: "a", Client: "c1", Splices: []livedoc.Splice{{At: 3, Ins: "one"}}},
		{ID: "b", Client: "c2", Splices: []livedoc.Splice{{At: 3, Ins: "two"}}},
	},
}
