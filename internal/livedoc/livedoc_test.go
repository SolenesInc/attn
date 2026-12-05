package livedoc_test

import (
	"encoding/json"
	"fmt"
	"slices"
	"sort"
	"testing"
	"time"
	"unicode/utf8"

	"github.com/victorarias/attn/internal/livedoc"
	"pgregory.net/rapid"
)

var pieces = []string{"a", "b", " ", "\n", "é", "日"}

func drawText(t *rapid.T, label string, most int) string {
	n := rapid.IntRange(0, most).Draw(t, label+" length")
	text := ""
	for range n {
		text += rapid.SampledFrom(pieces).Draw(t, label)
	}
	return text
}

func boundaries(text string) []int {
	var out []int
	for i := range text {
		out = append(out, i)
	}
	return append(out, len(text))
}

func drawSplices(t *rapid.T, text string) []livedoc.Splice {
	n := rapid.IntRange(1, 3).Draw(t, "splices")
	var out []livedoc.Splice
	for range n {
		b := boundaries(text)
		i := rapid.IntRange(0, len(b)-1).Draw(t, "at")
		j := rapid.IntRange(i, min(i+5, len(b)-1)).Draw(t, "end")
		s := livedoc.Splice{At: b[i], Del: b[j] - b[i], Ins: drawText(t, "ins", 3)}
		text = spliced(text, []livedoc.Splice{s})
		out = append(out, s)
	}
	return out
}

func spliced(text string, splices []livedoc.Splice) string {
	for _, s := range splices {
		text = text[:s.At] + s.Ins + text[s.At+s.Del:]
	}
	return text
}

var authors = []livedoc.Author{
	{Kind: livedoc.AuthorUser},
	{Kind: livedoc.AuthorAgent, SessionID: "s1", Harness: "claude", Name: "otter"},
	{Kind: livedoc.AuthorAgent, SessionID: "s2", Harness: "codex", Name: "fox"},
	{Kind: livedoc.AuthorRefine, ModelCall: "m1"},
	{Kind: livedoc.AuthorUnknown},
}

func drawEdit(t *rapid.T, id string) livedoc.Edit {
	a := rapid.SampledFrom(authors).Draw(t, "author")
	if a.Kind == livedoc.AuthorUser {
		return livedoc.ByUser()
	}
	return livedoc.Edit{
		ID:       id,
		Author:   a,
		Activity: "File write",
		At:       time.Unix(int64(len(id)), 0).UTC(),
		Reviewed: rapid.IntRange(0, 5).Draw(t, "accepted") == 0,
	}
}

type step struct {
	Op      *livedoc.Op       `json:"op,omitempty"`
	By      *livedoc.Edit     `json:"by,omitempty"`
	Revert  string            `json:"revert,omitempty"`
	Review  string            `json:"review,omitempty"`
	Fails   bool              `json:"fails,omitempty"`
	Splices []livedoc.Splice  `json:"splices,omitempty"`
	After   *livedoc.Document `json:"after"`
}

type scenario struct {
	Start string `json:"start"`
	Steps []step `json:"steps"`
}

func (s step) run(doc *livedoc.Document) ([]livedoc.Splice, error) {
	switch {
	case s.Revert != "":
		return doc.Revert(s.Revert)
	case s.Review != "":
		return nil, doc.Review(s.Review)
	}
	return nil, doc.Apply(*s.Op, *s.By)
}

func editIDs(doc *livedoc.Document, unreviewedOnly bool) []string {
	var ids []string
	for id, e := range doc.Edits {
		if !unreviewedOnly || !e.Reviewed {
			ids = append(ids, id)
		}
	}
	sort.Strings(ids)
	return ids
}

func drawStep(t *rapid.T, doc *livedoc.Document, k int) step {
	kind := rapid.IntRange(0, 19).Draw(t, "kind")
	switch {
	case kind == 0 && len(doc.Edits) > 0:
		return step{Review: rapid.SampledFrom(editIDs(doc, false)).Draw(t, "review")}
	case kind <= 2 && len(editIDs(doc, true)) > 0:
		return step{Revert: rapid.SampledFrom(editIDs(doc, true)).Draw(t, "revert")}
	case kind == 3:
		ids := append(editIDs(doc, false), "e-missing")
		return step{Revert: rapid.SampledFrom(ids).Draw(t, "revert")}
	}
	op := livedoc.Op{ID: fmt.Sprintf("op%d", k), Splices: drawSplices(t, doc.Text)}
	if kind == 4 {
		bad := rapid.SampledFrom([]livedoc.Splice{
			{At: len(doc.Text) + 1},
			{At: 0, Del: len(doc.Text) + 1},
		}).Draw(t, "bad")
		if at := slices.IndexFunc([]byte(doc.Text), func(b byte) bool { return !utf8.RuneStart(b) }); at > 0 {
			bad = livedoc.Splice{At: at, Ins: "x"}
		}
		op.Splices = append(op.Splices, bad)
	}
	by := drawEdit(t, fmt.Sprintf("e%d", k))
	if kind == 5 && by.Author.Kind != livedoc.AuthorUser {
		by.ID = rapid.SampledFrom(append(editIDs(doc, false), "")).Draw(t, "reused id")
	}
	return step{Op: &op, By: &by}
}

func clone(doc *livedoc.Document) *livedoc.Document {
	raw, err := json.Marshal(doc)
	if err != nil {
		panic(err)
	}
	var out livedoc.Document
	if err := json.Unmarshal(raw, &out); err != nil {
		panic(err)
	}
	return &out
}

var scenarios = rapid.Custom(func(t *rapid.T) scenario {
	sc := scenario{Start: drawText(t, "start", 10)}
	doc := livedoc.NewDocument(sc.Start)
	n := rapid.IntRange(1, 12).Draw(t, "steps")
	for k := range n {
		s := drawStep(t, doc, k)
		splices, err := s.run(doc)
		s.Fails, s.Splices, s.After = err != nil, splices, clone(doc)
		sc.Steps = append(sc.Steps, s)
	}
	return sc
})

func TestAttributionFollowsTheModelOfMarksBetweenCharacters(t *testing.T) {
	rapid.Check(t, func(t *rapid.T) {
		sc := scenarios.Draw(t, "scenario")
		doc := livedoc.NewDocument(sc.Start)
		m := newModel(sc.Start)
		for i, s := range sc.Steps {
			_, err := s.run(doc)
			if wantErr := m.run(s); (err != nil) != wantErr {
				t.Fatalf("step %d %+v: error %v, model expected failure %v", i, s, err, wantErr)
			}
			if got := itemsOf(doc.Fragment); !equalItems(got, m.items) {
				t.Fatalf("step %d %+v:\n got %s\nwant %s", i, s, render(got), render(m.items))
			}
			if got, want := editIDs(doc, false), sortedKeys(m.edits); !slices.Equal(got, want) {
				t.Fatalf("step %d: edits %v, model %v", i, got, want)
			}
			for id, e := range m.edits {
				if doc.Edits[id] != e {
					t.Fatalf("step %d: edit %s is %+v, model %+v", i, id, doc.Edits[id], e)
				}
			}
		}
	})
}

func TestEveryOpKeepsTheDocumentWellFormed(t *testing.T) {
	rapid.Check(t, func(t *rapid.T) {
		sc := scenarios.Draw(t, "scenario")
		for i, s := range sc.Steps {
			if err := wellFormed(s.After.Fragment, s.After.Edits, true); err != nil {
				t.Fatalf("after step %d %+v: %v", i, s, err)
			}
		}
	})
}

func TestRevertRestoresRemovedTextWithItsAuthors(t *testing.T) {
	rapid.Check(t, func(t *rapid.T) {
		sc := scenarios.Draw(t, "scenario")
		doc := sc.Steps[len(sc.Steps)-1].After
		ids := editIDs(doc, true)
		if len(ids) == 0 {
			t.Skip("no unreviewed edit")
		}
		id := rapid.SampledFrom(ids).Draw(t, "edit")
		before := doc.Text
		want := slices.Clone(itemsOf(doc.Fragment))
		want = slices.DeleteFunc(want, func(it item) bool { return !it.mark && it.edit == id })
		restored := expanded(want, id)
		splices, err := doc.Revert(id)
		if err != nil {
			t.Fatal(err)
		}
		if got := itemsOf(doc.Fragment); !equalItems(got, restored) {
			t.Fatalf("revert %s:\n got %s\nwant %s", id, render(got), render(restored))
		}
		if got := spliced(before, splices); got != doc.Text {
			t.Fatalf("revert's splices give %q, the text is %q", got, doc.Text)
		}
		if _, still := doc.Edits[id]; still && !referencedInsideMarks(doc.Fragment, id) {
			t.Fatalf("edit %s survived its revert", id)
		}
	})
}

func TestTransformedOpsConvergeOnText(t *testing.T) {
	rapid.Check(t, func(t *rapid.T) {
		tc := transforms.Draw(t, "case")
		left := spliced(spliced(tc.Base, tc.A.Splices), tc.BAfterA.Splices)
		right := spliced(spliced(tc.Base, tc.B.Splices), tc.AAfterB.Splices)
		if left != right {
			t.Fatalf("a then b' gives %q, b then a' gives %q", left, right)
		}
	})
}

type transformCase struct {
	Base    string     `json:"base"`
	A       livedoc.Op `json:"a"`
	B       livedoc.Op `json:"b"`
	AAfterB livedoc.Op `json:"a_after_b"`
	BAfterA livedoc.Op `json:"b_after_a"`
}

var transforms = rapid.Custom(func(t *rapid.T) transformCase {
	base := drawText(t, "base", 10)
	clients := rapid.Permutation([]string{"c1", "c2"}).Draw(t, "clients")
	a := livedoc.Op{ID: "a", Client: clients[0], Splices: drawSplices(t, base)}
	b := livedoc.Op{ID: "b", Client: clients[1], Splices: drawSplices(t, base)}
	return transformCase{Base: base, A: a, B: b, AAfterB: livedoc.Transform(a, b), BAfterA: livedoc.Transform(b, a)}
})

func wellFormed(f livedoc.Fragment, edits map[string]livedoc.Edit, top bool) error {
	for i, sp := range f.Spans {
		if sp.Start < 0 || sp.End > len(f.Text) || sp.Start >= sp.End {
			return fmt.Errorf("span %+v outside %d bytes of text or empty", sp, len(f.Text))
		}
		if !utf8.ValidString(f.Text[sp.Start:sp.End]) {
			return fmt.Errorf("span %+v splits a character", sp)
		}
		if i > 0 {
			prev := f.Spans[i-1]
			if prev.End > sp.Start || prev.End == sp.Start && prev.Edit == sp.Edit {
				return fmt.Errorf("spans %+v and %+v overlap, are unsorted or unjoined", prev, sp)
			}
		}
		if _, ok := edits[sp.Edit]; !ok {
			return fmt.Errorf("span %+v names a missing edit", sp)
		}
	}
	for i, tb := range f.Tombstones {
		if tb.At < 0 || tb.At > len(f.Text) || !utf8.ValidString(f.Text[:tb.At]) {
			return fmt.Errorf("tombstone at %d outside %d bytes of text or inside a character", tb.At, len(f.Text))
		}
		if i > 0 && f.Tombstones[i-1].At > tb.At {
			return fmt.Errorf("tombstones out of order at %d", i)
		}
		if e, ok := edits[tb.Edit]; !ok || e.Reviewed {
			return fmt.Errorf("tombstone at %d names edit %s, which is missing or reviewed", tb.At, tb.Edit)
		}
		if tb.Removed.Text == "" && len(tb.Removed.Tombstones) == 0 {
			return fmt.Errorf("tombstone at %d holds nothing", tb.At)
		}
		if err := wellFormed(tb.Removed, edits, false); err != nil {
			return fmt.Errorf("inside tombstone at %d: %w", tb.At, err)
		}
	}
	if top {
		used := map[string]bool{}
		var walk func(livedoc.Fragment)
		walk = func(f livedoc.Fragment) {
			for _, sp := range f.Spans {
				used[sp.Edit] = true
			}
			for _, tb := range f.Tombstones {
				used[tb.Edit] = true
				walk(tb.Removed)
			}
		}
		walk(f)
		for id := range edits {
			if !used[id] {
				return fmt.Errorf("edit %s has nothing left but is kept", id)
			}
		}
	}
	return nil
}

func spansOf(spans []livedoc.Span, id string) []livedoc.Span {
	return slices.DeleteFunc(slices.Clone(spans), func(sp livedoc.Span) bool { return sp.Edit != id })
}

func marksOf(f livedoc.Fragment, id string) int {
	n := 0
	for _, tb := range f.Tombstones {
		if tb.Edit == id {
			n++
		}
		n += marksOf(tb.Removed, id)
	}
	return n
}

func referencedInsideMarks(f livedoc.Fragment, id string) bool {
	for _, tb := range f.Tombstones {
		if len(spansOf(tb.Removed.Spans, id)) > 0 || marksOf(tb.Removed, id) > 0 || referencedInsideMarks(tb.Removed, id) {
			return true
		}
	}
	return false
}

func sortedKeys(m map[string]livedoc.Edit) []string {
	var out []string
	for k := range m {
		out = append(out, k)
	}
	sort.Strings(out)
	return out
}
