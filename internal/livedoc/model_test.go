package livedoc_test

import (
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/livedoc"
)

type item struct {
	mark    bool
	b       byte
	edit    string
	removed []item
}

type model struct {
	items []item
	edits map[string]livedoc.Edit
}

func newModel(text string) *model {
	return &model{items: itemsOf(livedoc.Fragment{Text: text}), edits: map[string]livedoc.Edit{}}
}

func itemsOf(f livedoc.Fragment) []item {
	var out []item
	marks := f.Tombstones
	for at := 0; at <= len(f.Text); at++ {
		for len(marks) > 0 && marks[0].At == at {
			out = append(out, item{mark: true, edit: marks[0].Edit, removed: itemsOf(marks[0].Removed)})
			marks = marks[1:]
		}
		if at == len(f.Text) {
			break
		}
		c := item{b: f.Text[at]}
		for _, sp := range f.Spans {
			if sp.Start <= at && at < sp.End {
				c.edit = sp.Edit
			}
		}
		out = append(out, c)
	}
	return out
}

func charIndex(items []item, at int) int {
	for i, it := range items {
		if !it.mark {
			if at == 0 {
				return i
			}
			at--
		}
	}
	return len(items)
}

func chars(items []item) string {
	var b strings.Builder
	for _, it := range items {
		if !it.mark {
			b.WriteByte(it.b)
		}
	}
	return b.String()
}

func (m *model) run(s step) (fails bool) {
	switch {
	case s.Revert != "":
		e, ok := m.edits[s.Revert]
		if !ok || e.Reviewed {
			return true
		}
		m.items = reverted(m.items, s.Revert)
	case s.Suggest != nil:
		text := chars(m.items)
		return s.Suggest.Start > s.Suggest.End || s.Suggest.End > len(text) || !boundary(text, s.Suggest.Start) || !boundary(text, s.Suggest.End)
	case s.Dismiss != "":
		return false
	case s.Review != "":
		e, ok := m.edits[s.Review]
		if !ok {
			return true
		}
		e.Reviewed = true
		m.edits[s.Review] = e
		m.items = withoutMarksOf(m.items, s.Review)
	default:
		return m.apply(*s.Op, *s.By)
	}
	m.dropUnreferenced()
	return false
}

func (m *model) apply(op livedoc.Op, by livedoc.Edit) (fails bool) {
	user := by.Author.Kind == livedoc.AuthorUser
	if !user {
		if _, taken := m.edits[by.ID]; taken || by.ID == "" {
			return true
		}
	}
	items := m.items
	for _, s := range op.Splices {
		text := chars(items)
		if s.At < 0 || s.Del < 0 || s.At+s.Del > len(text) || !boundary(text, s.At) || !boundary(text, s.At+s.Del) {
			return true
		}
		if s.Del > 0 {
			i, j := charIndex(items, s.At), charIndex(items, s.At+s.Del-1)+1
			var kept []item
			for _, it := range items[i:j] {
				if it.mark || !m.own(it.edit, by) {
					kept = append(kept, it)
				}
			}
			var mark []item
			if !user && !by.Reviewed && len(kept) > 0 {
				mark = []item{{mark: true, edit: by.ID, removed: kept}}
			}
			items = slices.Concat(items[:i], mark, items[j:])
		}
		var ins []item
		for k := range len(s.Ins) {
			c := item{b: s.Ins[k]}
			if !user {
				c.edit = by.ID
			}
			ins = append(ins, c)
		}
		at := charIndex(items, s.At)
		items = slices.Concat(items[:at], ins, items[at:])
	}
	m.items = items
	if !user {
		m.edits[by.ID] = by
	}
	m.dropUnreferenced()
	return false
}

func reverted(items []item, id string) []item {
	var out []item
	for _, it := range items {
		switch {
		case it.edit != id && !it.mark:
			out = append(out, it)
		case it.edit == id && it.mark:
			out = append(out, reverted(it.removed, id)...)
		case it.mark:
			if it.removed = reverted(it.removed, id); len(it.removed) > 0 {
				out = append(out, it)
			}
		}
	}
	return out
}

func boundary(text string, at int) bool {
	return at == len(text) || text[at]&0xC0 != 0x80
}

func (m *model) own(id string, by livedoc.Edit) bool {
	e, ok := m.edits[id]
	if id == by.ID {
		e, ok = by, true
	}
	oneSession := e.Author.Kind == livedoc.AuthorAgent && by.Author.Kind == livedoc.AuthorAgent && e.Author.SessionID != "" && e.Author.SessionID == by.Author.SessionID
	return ok && !e.Reviewed && (id == by.ID || oneSession)
}

func withoutMarksOf(items []item, id string) []item {
	var out []item
	for _, it := range items {
		if it.mark {
			if it.edit == id {
				continue
			}
			if it.removed = withoutMarksOf(it.removed, id); len(it.removed) == 0 {
				continue
			}
		}
		out = append(out, it)
	}
	return out
}

func (m *model) dropUnreferenced() {
	used := map[string]bool{}
	var walk func([]item)
	walk = func(items []item) {
		for _, it := range items {
			used[it.edit] = true
			walk(it.removed)
		}
	}
	walk(m.items)
	for id := range m.edits {
		if !used[id] {
			delete(m.edits, id)
		}
	}
}

func equalItems(a, b []item) bool {
	return slices.EqualFunc(a, b, func(x, y item) bool {
		return x.mark == y.mark && x.b == y.b && x.edit == y.edit && equalItems(x.removed, y.removed)
	})
}

func render(items []item) string {
	var b strings.Builder
	for _, it := range items {
		if it.mark {
			b.WriteString("◆" + it.edit + "{" + render(it.removed) + "}")
			continue
		}
		b.WriteByte(it.b)
		if it.edit != "" {
			b.WriteString("·" + it.edit + " ")
		}
	}
	return b.String()
}
