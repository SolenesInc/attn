package livedoc_test

import (
	"encoding/json"
	"fmt"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/livedoc"
	"pgregory.net/rapid"
)

type sent struct {
	op livedoc.Op
	by livedoc.Edit
}

type confirmed struct {
	op     livedoc.Op
	by     livedoc.Edit
	revert string
	review string
}

type client struct {
	name      string
	confirmed *livedoc.Document
	rev       int
	view      string
	inflight  *sent
	buffer    []sent
	outbox    []sent
	inbox     []confirmed
}

type sequencer struct {
	doc     *livedoc.Document
	log     []livedoc.Op
	clients []*client
}

func (s *sequencer) broadcast(c confirmed) {
	s.log = append(s.log, c.op)
	for _, cl := range s.clients {
		cl.inbox = append(cl.inbox, c)
	}
}

func (s *sequencer) receive(t *rapid.T, m sent) {
	op := m.op
	for _, applied := range s.log[op.Base:] {
		op = livedoc.Transform(op, applied)
	}
	if err := s.doc.Apply(op, m.by); err != nil {
		t.Fatalf("the daemon refused %+v from %s: %v", op, m.op.Client, err)
	}
	s.broadcast(confirmed{op: op, by: m.by})
}

func (c *client) send(m sent) {
	m.op.Base = c.rev
	c.inflight = &m
	c.outbox = append(c.outbox, m)
}

func (c *client) type_(t *rapid.T, k int) {
	op := livedoc.Op{ID: fmt.Sprintf("%s-%d", c.name, k), Client: c.name, Splices: drawSplices(t, c.view)}
	by := drawEdit(t, "e-"+op.ID)
	c.view = spliced(c.view, op.Splices)
	if c.inflight == nil {
		c.send(sent{op: op, by: by})
		return
	}
	c.buffer = append(c.buffer, sent{op: op, by: by})
}

func (c *client) receive(t *rapid.T) {
	m := c.inbox[0]
	c.inbox = c.inbox[1:]
	c.rev++
	var err error
	switch {
	case m.revert != "":
		var splices []livedoc.Splice
		splices, err = c.confirmed.Revert(m.revert)
		if fmt.Sprint(splices) != fmt.Sprint(m.op.Splices) {
			t.Fatalf("%s reverted %s with %v, the daemon with %v", c.name, m.revert, splices, m.op.Splices)
		}
	case m.review != "":
		err = c.confirmed.Review(m.review)
	default:
		err = c.confirmed.Apply(m.op, m.by)
	}
	if err != nil {
		t.Fatalf("%s could not follow the daemon's rev %d: %v", c.name, c.rev, err)
	}
	if c.inflight != nil && c.inflight.op.ID == m.op.ID {
		c.inflight = nil
		if len(c.buffer) > 0 {
			next := c.buffer[0]
			c.buffer = c.buffer[1:]
			c.send(next)
		}
		return
	}
	incoming := m.op
	if c.inflight != nil {
		incoming, c.inflight.op = livedoc.Transform(incoming, c.inflight.op), livedoc.Transform(c.inflight.op, incoming)
	}
	for i := range c.buffer {
		incoming, c.buffer[i].op = livedoc.Transform(incoming, c.buffer[i].op), livedoc.Transform(c.buffer[i].op, incoming)
	}
	c.view = spliced(c.view, incoming.Splices)
}

func (c *client) pendingView() string {
	text := c.confirmed.Text
	if c.inflight != nil {
		text = spliced(text, c.inflight.op.Splices)
	}
	for _, b := range c.buffer {
		text = spliced(text, b.op.Splices)
	}
	return text
}

func asJSON(doc *livedoc.Document) string {
	raw, err := json.Marshal(doc)
	if err != nil {
		panic(err)
	}
	return string(raw)
}

func TestConcurrentClientsConvergeOnTextAndAttribution(t *testing.T) {
	rapid.Check(t, func(t *rapid.T) {
		start := drawText(t, "start", 10)
		s := &sequencer{doc: livedoc.NewDocument(start)}
		for _, name := range []string{"c1", "c2"} {
			s.clients = append(s.clients, &client{name: name, confirmed: livedoc.NewDocument(start), view: start})
		}
		actions := rapid.IntRange(1, 40).Draw(t, "actions")
		for k := range actions {
			c := rapid.SampledFrom(s.clients).Draw(t, "client")
			switch rapid.IntRange(0, 9).Draw(t, "action") {
			case 0, 1, 2:
				c.type_(t, k)
			case 3, 4, 5:
				if len(c.outbox) > 0 {
					m := c.outbox[0]
					c.outbox = c.outbox[1:]
					s.receive(t, m)
				}
			case 6, 7:
				if len(c.inbox) > 0 {
					c.receive(t)
				}
			case 8:
				if ids := editIDs(s.doc, true); len(ids) > 0 {
					id := rapid.SampledFrom(ids).Draw(t, "revert")
					splices, err := s.doc.Revert(id)
					if err != nil {
						t.Fatal(err)
					}
					s.broadcast(confirmed{op: livedoc.Op{ID: fmt.Sprintf("revert-%d", k), Client: "daemon", Splices: splices}, revert: id})
				}
			case 9:
				if ids := editIDs(s.doc, false); len(ids) > 0 {
					id := rapid.SampledFrom(ids).Draw(t, "review")
					if err := s.doc.Review(id); err != nil {
						t.Fatal(err)
					}
					s.broadcast(confirmed{op: livedoc.Op{ID: fmt.Sprintf("review-%d", k), Client: "daemon"}, review: id})
				}
			}
			for _, cl := range s.clients {
				if got := cl.pendingView(); got != cl.view {
					t.Fatalf("%s shows %q, its confirmed copy and pending ops make %q", cl.name, cl.view, got)
				}
			}
		}
		for busy := true; busy; {
			busy = false
			for _, cl := range s.clients {
				for len(cl.outbox) > 0 || len(cl.inbox) > 0 {
					busy = true
					if len(cl.outbox) > 0 {
						m := cl.outbox[0]
						cl.outbox = cl.outbox[1:]
						s.receive(t, m)
					}
					if len(cl.inbox) > 0 {
						cl.receive(t)
					}
				}
			}
		}
		want := asJSON(s.doc)
		for _, cl := range s.clients {
			if cl.view != s.doc.Text {
				t.Fatalf("%s shows %q, the daemon holds %q", cl.name, cl.view, s.doc.Text)
			}
			if got := asJSON(cl.confirmed); got != want {
				t.Fatalf("%s's confirmed copy\n%s\nthe daemon's\n%s", cl.name, got, want)
			}
		}
	})
}

func TestASuggestionGoesStaleExactlyWhenAnOpChangesItsRange(t *testing.T) {
	rapid.Check(t, func(t *rapid.T) {
		text := drawText(t, "text", 12)
		if text == "" {
			t.Skip("no range to suggest for")
		}
		b := boundaries(text)
		i := rapid.IntRange(0, len(b)-2).Draw(t, "start")
		j := rapid.IntRange(i+1, len(b)-1).Draw(t, "end")
		doc := livedoc.NewDocument(text)
		doc.Suggestions = []livedoc.Suggestion{{ID: "s1", Edit: "e-s1", Start: b[i], End: b[j], Asked: text[b[i]:b[j]], State: livedoc.SuggestionReady, Mode: livedoc.SuggestionReplace}}
		bytes := make([]int, len(text))
		for k := range bytes {
			bytes[k] = k
		}
		asked := slices.Clone(bytes[b[i]:b[j]])
		next := len(bytes)
		for k := range rapid.IntRange(1, 8).Draw(t, "steps") {
			var splices []livedoc.Splice
			if ids := editIDs(doc, true); len(ids) > 0 && rapid.IntRange(0, 3).Draw(t, "revert") == 0 {
				var err error
				if splices, err = doc.Revert(rapid.SampledFrom(ids).Draw(t, "edit")); err != nil {
					t.Fatal(err)
				}
			} else {
				splices = drawSplices(t, doc.Text)
				if err := doc.Apply(livedoc.Op{ID: fmt.Sprint(k), Splices: splices}, drawEdit(t, fmt.Sprintf("e%d", k))); err != nil {
					t.Fatal(err)
				}
			}
			intact, at := true, slices.Index(bytes, asked[0])
			for _, s := range splices {
				var ins []int
				for range len(s.Ins) {
					ins = append(ins, next)
					next++
				}
				bytes = slices.Concat(bytes[:s.At], ins, bytes[s.At+s.Del:])
				at = slices.Index(bytes, asked[0])
				intact = intact && at >= 0 && at+len(asked) <= len(bytes) && slices.Equal(bytes[at:at+len(asked)], asked)
			}
			s := doc.Suggestions[0]
			if intact != (s.State == livedoc.SuggestionReady) {
				t.Fatalf("after %+v the asked text stayed intact through every splice: %v, the suggestion is %s", splices, intact, s.State)
			}
			if !intact {
				return
			}
			if s.Start != at || s.End != at+len(asked) {
				t.Fatalf("after %+v the suggestion covers [%d,%d), the asked text sits at [%d,%d)", splices, s.Start, s.End, at, at+len(asked))
			}
		}
	})
}
