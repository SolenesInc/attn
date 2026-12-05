package livedoc_test

import (
	"encoding/json"
	"fmt"
	"maps"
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
	Op      *livedoc.Op         `json:"op,omitempty"`
	By      *livedoc.Edit       `json:"by,omitempty"`
	Revert  string              `json:"revert,omitempty"`
	Review  string              `json:"review,omitempty"`
	Suggest *livedoc.Suggestion `json:"suggest,omitempty"`
	Dismiss string              `json:"dismiss,omitempty"`
	Fails   bool                `json:"fails,omitempty"`
	Splices []livedoc.Splice    `json:"splices,omitempty"`
	After   *livedoc.Document   `json:"after"`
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
	case s.Suggest != nil:
		return nil, doc.Suggest(*s.Suggest)
	case s.Dismiss != "":
		doc.Dismiss(s.Dismiss)
		return nil, nil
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
	case kind == 6:
		return step{Suggest: drawSuggestion(t, doc, k)}
	case kind == 7 && len(doc.Suggestions) > 0:
		ids := []string{"s-missing"}
		for _, s := range doc.Suggestions {
			ids = append(ids, s.ID)
		}
		return step{Dismiss: rapid.SampledFrom(ids).Draw(t, "dismiss")}
	case kind == 8 && len(doc.Suggestions) > 0:
		s := rapid.SampledFrom(doc.Suggestions).Draw(t, "accept")
		by := livedoc.Edit{ID: s.Edit, Author: s.Author, Activity: s.Action, At: time.Unix(0, 0).UTC(), Reviewed: true}
		op := livedoc.Op{ID: fmt.Sprintf("op%d", k), Splices: []livedoc.Splice{{At: s.Start, Del: s.End - s.Start, Ins: drawText(t, "accepted", 6)}}}
		return step{Op: &op, By: &by}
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

func drawSuggestion(t *rapid.T, doc *livedoc.Document, k int) *livedoc.Suggestion {
	ids := []string{fmt.Sprintf("s%d", k)}
	for _, s := range doc.Suggestions {
		ids = append(ids, s.ID)
	}
	at := func(name string) int {
		at := rapid.IntRange(0, len(doc.Text)+1).Draw(t, name)
		for at > 0 && at < len(doc.Text) && !utf8.RuneStart(doc.Text[at]) {
			at--
		}
		return at
	}
	start, end := at("start"), at("end")
	if start > end && rapid.Bool().Draw(t, "ordered") {
		start, end = end, start
	}
	s := livedoc.Suggestion{
		ID:     rapid.SampledFrom(ids).Draw(t, "suggestion"),
		Edit:   fmt.Sprintf("e-s%d", k),
		Author: livedoc.Author{Kind: livedoc.AuthorRefine, ModelCall: "m1"},
		Action: "tighten",
		Start:  start,
		End:    end,
		State:  rapid.SampledFrom([]livedoc.SuggestionState{livedoc.SuggestionPending, livedoc.SuggestionReady, livedoc.SuggestionFailed}).Draw(t, "state"),
		Mode:   livedoc.SuggestionReplace,
	}
	if start <= end && end <= len(doc.Text) {
		s.Asked = doc.Text[start:end]
	}
	if s.State == livedoc.SuggestionReady {
		s.Alternatives = []string{drawText(t, "alternative", 6)}
	}
	return &s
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
		sc.play(doc, drawStep(t, doc, k))
	}
	return sc
})

func (sc *scenario) play(doc *livedoc.Document, s step) {
	splices, err := s.run(doc)
	s.Fails, s.Splices, s.After = err != nil, splices, clone(doc)
	sc.Steps = append(sc.Steps, s)
}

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

type attributionCase struct {
	name  string
	start string
	steps []step
	text  string
	edits []string
}

func (c attributionCase) played() scenario {
	sc := scenario{Start: c.start}
	doc := livedoc.NewDocument(c.start)
	for _, s := range c.steps {
		sc.play(doc, s)
	}
	return sc
}

func writes(id string, a livedoc.Author, splices ...livedoc.Splice) step {
	by := livedoc.Edit{ID: id, Author: a, Activity: "File write", At: time.Unix(0, 0).UTC()}
	return step{Op: &livedoc.Op{ID: "op-" + id, Splices: splices}, By: &by}
}

var (
	otter       = livedoc.Author{Kind: livedoc.AuthorAgent, SessionID: "s1", Harness: "claude", Name: "otter"}
	fox         = livedoc.Author{Kind: livedoc.AuthorAgent, SessionID: "s2", Harness: "codex", Name: "fox"}
	sessionless = livedoc.Author{Kind: livedoc.AuthorAgent, Harness: "claude", Name: "otter"}
	unknown     = livedoc.Author{Kind: livedoc.AuthorUnknown}
	refine      = livedoc.Author{Kind: livedoc.AuthorRefine, ModelCall: "m1"}
	big         = livedoc.Splice{At: 5, Ins: " big"}
)

var attributionCases = []attributionCase{
	{
		name:  "reverting an edit inside another edit's removed text keeps it from coming back (7803af4)",
		start: "hello world",
		steps: []step{writes("A", otter, big), writes("B", fox, livedoc.Splice{At: 3, Del: 8}), {Revert: "A"}, {Revert: "B"}},
		text:  "hello world",
	},
	{
		name:  "an outside write deleting another outside write's text leaves a tombstone (2139c4f)",
		start: "hello world",
		steps: []step{writes("A", unknown, big), writes("B", unknown, livedoc.Splice{At: 5, Del: 4}), {Revert: "B"}},
		text:  "hello big world",
		edits: []string{"A"},
	},
	{
		name:  "a refinement deleting another refinement's text from the same model call leaves a tombstone",
		start: "hello world",
		steps: []step{writes("A", refine, big), writes("B", refine, livedoc.Splice{At: 5, Del: 4}), {Revert: "B"}},
		text:  "hello big world",
		edits: []string{"A"},
	},
	{
		name:  "two agent edits with no session deleting each other's text leave a tombstone",
		start: "hello world",
		steps: []step{writes("A", sessionless, big), writes("B", sessionless, livedoc.Splice{At: 5, Del: 4}), {Revert: "B"}},
		text:  "hello big world",
		edits: []string{"A"},
	},
	{
		name:  "an agent session deleting its own unreviewed text still leaves nothing to revert",
		start: "hello world",
		steps: []step{writes("A", otter, big), writes("B", otter, livedoc.Splice{At: 5, Del: 4})},
		text:  "hello world",
	},
}

func TestAttributionCasesEndWhereTheRulesSay(t *testing.T) {
	for _, r := range attributionCases {
		sc := r.played()
		for i, s := range sc.Steps {
			if s.Fails {
				t.Errorf("%s: step %d failed", r.name, i)
			}
		}
		last := sc.Steps[len(sc.Steps)-1].After
		if last.Text != r.text || !slices.Equal(editIDs(last, false), r.edits) {
			t.Errorf("%s: ends at %q with edits %v, want %q with %v", r.name, last.Text, editIDs(last, false), r.text, r.edits)
		}
	}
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
		m := &model{items: itemsOf(doc.Fragment), edits: maps.Clone(doc.Edits)}
		order := rapid.Permutation(editIDs(doc, true)).Draw(t, "reverts")
		if rapid.Bool().Draw(t, "buried first") {
			buried := onlyInsideMarks(doc.Fragment, order)
			order = slices.Concat(buried, slices.DeleteFunc(order, func(id string) bool { return slices.Contains(buried, id) }))
		}
		var gone []string
		for _, id := range order {
			if _, left := doc.Edits[id]; !left {
				continue
			}
			before := doc.Text
			splices, err := doc.Revert(id)
			if err != nil {
				t.Fatal(err)
			}
			m.run(step{Revert: id})
			if got := itemsOf(doc.Fragment); !equalItems(got, m.items) {
				t.Fatalf("revert %s:\n got %s\nwant %s", id, render(got), render(m.items))
			}
			if got, want := editIDs(doc, false), sortedKeys(m.edits); !slices.Equal(got, want) {
				t.Fatalf("revert %s: edits %v, model %v", id, got, want)
			}
			if got := spliced(before, splices); got != doc.Text {
				t.Fatalf("revert's splices give %q, the text is %q", got, doc.Text)
			}
			gone = append(gone, id)
			for _, g := range gone {
				if _, kept := doc.Edits[g]; kept || mentions(doc.Fragment, g) {
					t.Fatalf("edit %s is back after reverting %v:\n%s", g, gone, render(itemsOf(doc.Fragment)))
				}
			}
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

func mentions(f livedoc.Fragment, id string) bool {
	return slices.ContainsFunc(f.Spans, func(sp livedoc.Span) bool { return sp.Edit == id }) ||
		slices.ContainsFunc(f.Tombstones, func(tb livedoc.Tombstone) bool { return tb.Edit == id || mentions(tb.Removed, id) })
}

func onlyInsideMarks(f livedoc.Fragment, ids []string) []string {
	return slices.DeleteFunc(slices.Clone(ids), func(id string) bool {
		top := livedoc.Fragment{Spans: f.Spans}
		for _, tb := range f.Tombstones {
			top.Tombstones = append(top.Tombstones, livedoc.Tombstone{Edit: tb.Edit})
		}
		return mentions(top, id)
	})
}

func sortedKeys(m map[string]livedoc.Edit) []string {
	var out []string
	for k := range m {
		out = append(out, k)
	}
	sort.Strings(out)
	return out
}
