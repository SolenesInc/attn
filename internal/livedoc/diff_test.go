package livedoc_test

import (
	"testing"

	"github.com/victorarias/attn/internal/livedoc"
	"pgregory.net/rapid"
)

func TestDiffTurnsOneTextIntoTheOther(t *testing.T) {
	rapid.Check(t, func(t *rapid.T) {
		a := drawText(t, "a", 40)
		var b string
		if rapid.Bool().Draw(t, "unrelated") {
			b = drawText(t, "b", 40)
		} else {
			b = spliced(a, drawSplices(t, a))
		}
		splices := livedoc.Diff(a, b)
		doc := livedoc.NewDocument(a)
		if err := doc.Apply(livedoc.Op{Splices: splices}, livedoc.ByUser()); err != nil {
			t.Fatalf("Diff(%q, %q) = %+v does not apply: %v", a, b, splices, err)
		}
		if doc.Text != b {
			t.Fatalf("Diff(%q, %q) = %+v makes %q", a, b, splices, doc.Text)
		}
	})
}
