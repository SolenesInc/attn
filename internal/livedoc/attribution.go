package livedoc

import (
	"errors"
	"fmt"
	"slices"
	"time"
	"unicode/utf8"
)

type AuthorKind string

const (
	AuthorUser    AuthorKind = "user"
	AuthorRefine  AuthorKind = "refine"
	AuthorAgent   AuthorKind = "agent"
	AuthorUnknown AuthorKind = "unknown"
)

type Author struct {
	Kind      AuthorKind `json:"kind"`
	SessionID string     `json:"session_id,omitempty"`
	Harness   string     `json:"harness,omitempty"`
	Name      string     `json:"name,omitempty"`
	ModelCall string     `json:"model_call,omitempty"`
}

type Edit struct {
	ID       string    `json:"id"`
	Author   Author    `json:"author"`
	Activity string    `json:"activity,omitempty"`
	At       time.Time `json:"at"`
	Reviewed bool      `json:"reviewed,omitempty"`
}

// ByUser is the author of the user's own typing, which makes no edit: text no span covers is the
// user's.
func ByUser() Edit {
	return Edit{Author: Author{Kind: AuthorUser}}
}

// HoldsUserText answers whether any byte of [start, end) is the user's: covered by no span.
func (f Fragment) HoldsUserText(start, end int) bool {
	covered := start
	for _, s := range f.Spans {
		if s.End <= covered {
			continue
		}
		if s.Start > covered || covered >= end {
			break
		}
		covered = s.End
	}
	return covered < end
}

func (e Edit) byUser() bool {
	return e.Author.Kind == AuthorUser
}

func (e Edit) onePrincipalWith(other Edit) bool {
	if e.ID == other.ID {
		return true
	}
	a, b := e.Author, other.Author
	return a.Kind == AuthorAgent && b.Kind == AuthorAgent && a.SessionID != "" && a.SessionID == b.SessionID
}

type Span struct {
	Start int    `json:"start"`
	End   int    `json:"end"`
	Edit  string `json:"edit"`
}

// Tombstone is a zero-width mark where an edit removed text. Marks at one offset keep their order.
type Tombstone struct {
	At      int      `json:"at"`
	Edit    string   `json:"edit"`
	Removed Fragment `json:"removed"`
}

type Fragment struct {
	Text       string      `json:"text"`
	Spans      []Span      `json:"spans,omitempty"`
	Tombstones []Tombstone `json:"tombstones,omitempty"`
}

type Document struct {
	Fragment
	Edits       map[string]Edit `json:"edits,omitempty"`
	Suggestions []Suggestion    `json:"suggestions,omitempty"`
	Threads     []Thread        `json:"threads,omitempty"`
	Collab      *Collab         `json:"collab,omitempty"`
}

func NewDocument(text string) *Document {
	return &Document{Fragment: Fragment{Text: text}}
}

// Apply applies op's splices in order, each at offsets in the text the splice before it left. It
// changes nothing when any splice does not fit.
func (d *Document) Apply(op Op, by Edit) error {
	if !by.byUser() {
		if by.ID == "" {
			return errors.New("an edit needs an id")
		}
		if _, taken := d.Edits[by.ID]; taken {
			return fmt.Errorf("edit %s already exists", by.ID)
		}
	}
	own := func(id string) bool {
		e, ok := d.Edits[id]
		if id == by.ID {
			e, ok = by, true
		}
		return ok && !e.Reviewed && e.onePrincipalWith(by)
	}
	f, removes := d.Fragment, false
	for i, s := range op.Splices {
		if err := f.fits(s); err != nil {
			return fmt.Errorf("splice %d: %w", i, err)
		}
		if s.Del > 0 {
			f, removes = f.deleted(s.At, s.At+s.Del, by, own), true
		}
		if s.Ins != "" {
			f = f.inserted(s.At, s.Ins, by)
		}
	}
	d.Fragment = f
	if !by.byUser() {
		if d.Edits == nil {
			d.Edits = map[string]Edit{}
		}
		d.Edits[by.ID] = by
	}
	if removes || !by.byUser() {
		d.dropUnreferencedEdits()
	}
	if !by.byUser() {
		d.Suggestions = slices.DeleteFunc(slices.Clone(d.Suggestions), func(s Suggestion) bool { return s.Edit == by.ID })
		if len(d.Suggestions) == 0 {
			d.Suggestions = nil
		}
	}
	d.Suggestions = throughSplices(d.Suggestions, op.Splices)
	d.Threads = threadsThroughSplices(d.Threads, d.Text, op.Splices)
	return nil
}

// Revert takes an unreviewed edit out wherever it is, inside removed text too: its text goes and
// its removed text comes back with its authors. It answers the splices that changed the text, in
// order, for transforming concurrent ops.
func (d *Document) Revert(id string) ([]Splice, error) {
	e, ok := d.Edits[id]
	if !ok {
		return nil, fmt.Errorf("no edit %s", id)
	}
	if e.Reviewed {
		return nil, fmt.Errorf("edit %s is reviewed", id)
	}
	var splices []Splice
	d.Fragment, splices = d.Fragment.reverted(id)
	d.dropUnreferencedEdits()
	d.Suggestions = throughSplices(d.Suggestions, splices)
	d.Threads = threadsThroughSplices(d.Threads, d.Text, splices)
	return splices, nil
}

// Review marks an edit reviewed and forgets the text it removed; its spans stay.
func (d *Document) Review(id string) error {
	e, ok := d.Edits[id]
	if !ok {
		return fmt.Errorf("no edit %s", id)
	}
	e.Reviewed = true
	d.Edits[id] = e
	d.Fragment = d.Fragment.withoutMarksOf(id)
	d.dropUnreferencedEdits()
	return nil
}

func (d *Document) dropUnreferencedEdits() {
	used := map[string]bool{}
	d.Fragment.references(used)
	for id := range d.Edits {
		if !used[id] {
			delete(d.Edits, id)
		}
	}
}

func (f Fragment) references(used map[string]bool) {
	for _, sp := range f.Spans {
		used[sp.Edit] = true
	}
	for _, t := range f.Tombstones {
		used[t.Edit] = true
		t.Removed.references(used)
	}
}

func (f Fragment) fits(s Splice) error {
	if s.At < 0 || s.Del < 0 || s.At+s.Del > len(f.Text) {
		return fmt.Errorf("%d bytes at %d do not fit in %d bytes of text", s.Del, s.At, len(f.Text))
	}
	if !runeStart(f.Text, s.At) || !runeStart(f.Text, s.At+s.Del) {
		return fmt.Errorf("%d bytes at %d split a character", s.Del, s.At)
	}
	return nil
}

func runeStart(text string, at int) bool {
	return at == len(text) || utf8.RuneStart(text[at])
}

func (f Fragment) empty() bool {
	return f.Text == "" && len(f.Tombstones) == 0
}

func (f Fragment) deleted(at, end int, by Edit, own func(string) bool) Fragment {
	var mark []Tombstone
	if !by.byUser() && !by.Reviewed {
		if removed := f.cut(at, end).withoutTextOf(own); !removed.empty() {
			mark = []Tombstone{{At: at, Edit: by.ID, Removed: removed}}
		}
	}
	return f.without(at, end, mark)
}

func (f Fragment) reverted(id string) (Fragment, []Splice) {
	var splices []Splice
	for i := len(f.Spans) - 1; i >= 0; i-- {
		if sp := f.Spans[i]; sp.Edit == id {
			f = f.collapsed(sp.Start, sp.End)
			splices = append(splices, Splice{At: sp.Start, Del: sp.End - sp.Start})
		}
	}
	for i := f.lastMarkOf(id); i >= 0; i = f.lastMarkOf(id) {
		t := f.Tombstones[i]
		f = f.restored(i)
		if t.Removed.Text != "" {
			splices = append(splices, Splice{At: t.At, Ins: t.Removed.Text})
		}
	}
	var marks []Tombstone
	for _, t := range f.Tombstones {
		if t.Removed, _ = t.Removed.reverted(id); !t.Removed.empty() {
			marks = append(marks, t)
		}
	}
	f.Tombstones = marks
	return f, splices
}

func (f Fragment) collapsed(at, end int) Fragment {
	var inside []Tombstone
	for _, t := range f.Tombstones {
		if t.At > at && t.At < end {
			t.At = at
			inside = append(inside, t)
		}
	}
	return f.without(at, end, inside)
}

func (f Fragment) without(at, end int, inPlaceOfInside []Tombstone) Fragment {
	n := end - at
	out := Fragment{Text: f.Text[:at] + f.Text[end:]}
	for _, sp := range f.Spans {
		switch {
		case sp.End <= at:
			out.Spans = append(out.Spans, sp)
		case sp.Start >= end:
			out.Spans = append(out.Spans, Span{sp.Start - n, sp.End - n, sp.Edit})
		default:
			if kept := (Span{min(sp.Start, at), max(sp.End, end) - n, sp.Edit}); kept.End > kept.Start {
				out.Spans = append(out.Spans, kept)
			}
		}
	}
	for _, t := range f.Tombstones {
		if t.At <= at {
			out.Tombstones = append(out.Tombstones, t)
		}
	}
	out.Tombstones = append(out.Tombstones, inPlaceOfInside...)
	for _, t := range f.Tombstones {
		if t.At >= end {
			t.At -= n
			out.Tombstones = append(out.Tombstones, t)
		}
	}
	out.Spans = joined(out.Spans)
	return out
}

func (f Fragment) cut(at, end int) Fragment {
	out := Fragment{Text: f.Text[at:end]}
	for _, sp := range f.Spans {
		if s, e := max(sp.Start, at), min(sp.End, end); e > s {
			out.Spans = append(out.Spans, Span{s - at, e - at, sp.Edit})
		}
	}
	for _, t := range f.Tombstones {
		if t.At > at && t.At < end {
			t.At -= at
			out.Tombstones = append(out.Tombstones, t)
		}
	}
	return out
}

func (f Fragment) withoutTextOf(drop func(string) bool) Fragment {
	for i := len(f.Spans) - 1; i >= 0; i-- {
		if sp := f.Spans[i]; drop(sp.Edit) {
			f = f.collapsed(sp.Start, sp.End)
		}
	}
	return f
}

func (f Fragment) inserted(at int, ins string, by Edit) Fragment {
	added := Fragment{Text: ins}
	if !by.byUser() {
		added.Spans = []Span{{0, len(ins), by.ID}}
	}
	before := 0
	for before < len(f.Tombstones) && f.Tombstones[before].At <= at {
		before++
	}
	return f.with(at, added, before)
}

func (f Fragment) lastMarkOf(id string) int {
	for i, t := range slices.Backward(f.Tombstones) {
		if t.Edit == id {
			return i
		}
	}
	return -1
}

func (f Fragment) restored(i int) Fragment {
	t := f.Tombstones[i]
	f.Tombstones = slices.Concat(f.Tombstones[:i], f.Tombstones[i+1:])
	return f.with(t.At, t.Removed, i)
}

func (f Fragment) with(at int, added Fragment, marksBefore int) Fragment {
	n := len(added.Text)
	out := Fragment{Text: f.Text[:at] + added.Text + f.Text[at:]}
	var after []Span
	for _, sp := range f.Spans {
		switch {
		case sp.End <= at:
			out.Spans = append(out.Spans, sp)
		case sp.Start >= at:
			after = append(after, Span{sp.Start + n, sp.End + n, sp.Edit})
		default:
			out.Spans = append(out.Spans, Span{sp.Start, at, sp.Edit})
			after = append(after, Span{at + n, sp.End + n, sp.Edit})
		}
	}
	for _, sp := range added.Spans {
		out.Spans = append(out.Spans, Span{sp.Start + at, sp.End + at, sp.Edit})
	}
	out.Spans = joined(append(out.Spans, after...))
	out.Tombstones = slices.Clone(f.Tombstones[:marksBefore])
	for _, t := range added.Tombstones {
		t.At += at
		out.Tombstones = append(out.Tombstones, t)
	}
	for _, t := range f.Tombstones[marksBefore:] {
		t.At += n
		out.Tombstones = append(out.Tombstones, t)
	}
	return out
}

func (f Fragment) withoutMarksOf(id string) Fragment {
	var marks []Tombstone
	for _, t := range f.Tombstones {
		if t.Edit == id {
			continue
		}
		if t.Removed = t.Removed.withoutMarksOf(id); !t.Removed.empty() {
			marks = append(marks, t)
		}
	}
	f.Tombstones = marks
	return f
}

func joined(spans []Span) []Span {
	var out []Span
	for _, sp := range spans {
		if k := len(out) - 1; k >= 0 && out[k].End == sp.Start && out[k].Edit == sp.Edit {
			out[k].End = sp.End
			continue
		}
		out = append(out, sp)
	}
	return out
}
