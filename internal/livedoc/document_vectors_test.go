package livedoc_test

import (
	"encoding/json"
	"flag"
	"fmt"
	"math/rand/v2"
	"os"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/livedoc"
)

var (
	updateDocuments = flag.Bool("update-documents", false, "rewrite testdata/document-vectors.json")
	documentCount   = flag.Int("document-count", 60, "how many documents to write")
	documentSeed    = flag.Uint64("document-seed", 7, "the seed of the documents")
)

const documentVectorsPath = "testdata/document-vectors.json"

type documentStep struct {
	Do      string                 `json:"do"`
	ID      string                 `json:"id,omitempty"`
	Op      *livedoc.Op            `json:"op,omitempty"`
	By      *livedoc.Edit          `json:"by,omitempty"`
	Suggest *livedoc.Suggestion    `json:"suggest,omitempty"`
	Thread  *livedoc.Thread        `json:"thread,omitempty"`
	Message *livedoc.ThreadMessage `json:"message,omitempty"`
	Flag    bool                   `json:"flag,omitempty"`
	Threads []string               `json:"threads,omitempty"`
	Drafts  []string               `json:"drafts,omitempty"`
	Start   int                    `json:"start,omitempty"`
	End     int                    `json:"end,omitempty"`

	WantErr     string           `json:"want_err,omitempty"`
	WantSplices []livedoc.Splice `json:"want_splices,omitempty"`
	WantHolds   bool             `json:"want_holds,omitempty"`
	WantAfter   string           `json:"want_after"`
}

type documentVector struct {
	Start string         `json:"start"`
	Steps []documentStep `json:"steps"`
}

func (s documentStep) run(doc *livedoc.Document) documentStep {
	var err error
	s.WantSplices, s.WantHolds, s.WantErr = nil, false, ""
	switch s.Do {
	case "apply":
		err = doc.Apply(*s.Op, *s.By)
	case "revert":
		s.WantSplices, err = doc.Revert(s.ID)
	case "review":
		err = doc.Review(s.ID)
	case "suggest":
		err = doc.Suggest(*s.Suggest)
	case "dismiss":
		doc.Dismiss(s.ID)
	case "open":
		err = doc.OpenThread(*s.Thread)
	case "reply":
		err = doc.ReplyThread(s.ID, *s.Message, s.Flag)
	case "resolve":
		err = doc.ResolveThread(s.ID, s.Flag)
	case "publish":
		doc.PublishThreadDrafts(s.Threads, s.Drafts)
	case "fit":
		for i := range doc.Threads {
			doc.Threads[i].Start, doc.Threads[i].End = s.Start, s.End
			doc.Threads[i] = doc.Threads[i].FitAnchor(doc.Text)
		}
	case "holds":
		s.WantHolds = doc.HoldsUserText(s.Start, s.End)
	}
	if err != nil {
		s.WantErr = err.Error()
	}
	s.WantAfter = marshal(doc)
	return s
}

type documentMaker struct {
	*rand.Rand
	next int
}

func (m *documentMaker) id(prefix string) string {
	m.next++
	return fmt.Sprintf("%s%d", prefix, m.next)
}

func (m *documentMaker) text(most int) string {
	parts := []string{"a", "b ", "retry", "é", "日", "\n", "🚀", "<&>", "one two ", "retry bounded"}
	var b strings.Builder
	for range m.IntN(most + 1) {
		b.WriteString(parts[m.IntN(len(parts))])
	}
	return b.String()
}

func (m *documentMaker) place(text string) int {
	if m.IntN(25) == 0 {
		return m.IntN(len(text)+4) - 1
	}
	at := m.IntN(len(text) + 1)
	for at < len(text) && text[at]&0xC0 == 0x80 {
		at++
	}
	return at
}

func (m *documentMaker) span(text string) (int, int) {
	a, b := m.place(text), m.place(text)
	if m.IntN(20) == 0 {
		return a, b
	}
	return min(a, b), max(a, b)
}

func (m *documentMaker) author() livedoc.Author {
	return []livedoc.Author{
		{Kind: livedoc.AuthorAgent, SessionID: "s1", Harness: "claude", Name: "otter"},
		{Kind: livedoc.AuthorAgent, SessionID: "s2", Name: "fox & hen"},
		{Kind: livedoc.AuthorAgent},
		{Kind: livedoc.AuthorRefine, ModelCall: "m1"},
		{Kind: livedoc.AuthorUnknown},
	}[m.IntN(5)]
}

func (m *documentMaker) edit() livedoc.Edit {
	if m.IntN(3) == 0 {
		return livedoc.ByUser()
	}
	zone := time.FixedZone("", 3600*m.IntN(3))
	at := time.Unix(1_800_000_000+int64(m.IntN(1000)), int64(m.IntN(3))*120_000_000).In(zone)
	e := livedoc.Edit{ID: m.id("e"), Author: m.author(), At: at, Reviewed: m.IntN(8) == 0}
	if m.IntN(2) == 0 {
		e.Activity = "File write"
	}
	if m.IntN(30) == 0 {
		e.ID = ""
	}
	return e
}

func (m *documentMaker) splices(text string) []livedoc.Splice {
	var out []livedoc.Splice
	for range m.IntN(4) {
		s := livedoc.Splice{}
		if m.IntN(2) == 0 {
			start, end := m.span(text)
			s.At, s.Del = max(0, start), max(0, end-start)
		} else {
			s.At = max(0, m.place(text))
		}
		if s.Del == 0 || m.IntN(3) == 0 {
			s.Ins = m.text(3)
		}
		out = append(out, s)
		if s.At+s.Del <= len(text) {
			text = text[:s.At] + s.Ins + text[s.At+s.Del:]
		}
	}
	return out
}

func anyOf[T any](m *documentMaker, items []T, id func(T) string) string {
	if len(items) == 0 || m.IntN(12) == 0 {
		return "missing"
	}
	return id(items[m.IntN(len(items))])
}

func (m *documentMaker) message() livedoc.ThreadMessage {
	msg := livedoc.ThreadMessage{ID: m.id("m"), Author: m.author(), Text: m.text(2), CreatedAt: time.Unix(1_800_000_000, 5).UTC(), Pending: m.IntN(2) == 0}
	if m.IntN(15) == 0 {
		msg.ID = ""
	}
	return msg
}

func (m *documentMaker) step(doc *livedoc.Document) documentStep {
	threadID := func(t livedoc.Thread) string { return t.ID }
	suggestionID := func(s livedoc.Suggestion) string { return s.ID }
	itself := func(id string) string { return id }
	switch m.IntN(16) {
	case 0:
		return documentStep{Do: "revert", ID: anyOf(m, editIDs(doc, true), itself)}
	case 1:
		return documentStep{Do: "revert", ID: anyOf(m, editIDs(doc, false), itself)}
	case 2:
		return documentStep{Do: "review", ID: anyOf(m, editIDs(doc, false), itself)}
	case 3, 4:
		start, end := m.span(doc.Text)
		s := &livedoc.Suggestion{
			ID: m.id("s"), Edit: m.id("e"), Author: m.author(), Start: start, End: end,
			State: []livedoc.SuggestionState{livedoc.SuggestionPending, livedoc.SuggestionReady, livedoc.SuggestionFailed}[m.IntN(3)],
			Mode:  []livedoc.SuggestionMode{livedoc.SuggestionReplace, livedoc.SuggestionInsertAfter}[m.IntN(2)],
			Asked: m.text(2), Note: m.text(1),
		}
		if m.IntN(2) == 0 {
			s.Alternatives, s.Action, s.Ask = []string{m.text(2)}, "tighten", m.text(1)
		} else {
			s.Error = m.text(1)
		}
		if m.IntN(6) == 0 {
			s.ID = anyOf(m, doc.Suggestions, suggestionID)
		}
		return documentStep{Do: "suggest", Suggest: s}
	case 5:
		return documentStep{Do: "dismiss", ID: anyOf(m, doc.Suggestions, suggestionID)}
	case 6, 7:
		start, end := m.span(doc.Text)
		t := &livedoc.Thread{ID: m.id("t"), Start: start, End: end, Kind: []string{"question", "comment", "other"}[m.IntN(3)], Resolved: m.IntN(6) == 0}
		if start >= 0 && start <= end && end <= len(doc.Text) && m.IntN(6) != 0 {
			t.Quote = strings.ToValidUTF8(doc.Text[start:end], "")
		}
		for range 1 + m.IntN(2) {
			t.Messages = append(t.Messages, m.message())
		}
		switch m.IntN(20) {
		case 0:
			t.ID = ""
		case 1:
			t.Messages = nil
		case 2:
			t.ID = anyOf(m, doc.Threads, threadID)
		}
		return documentStep{Do: "open", Thread: t}
	case 8:
		msg := m.message()
		if m.IntN(5) == 0 && len(doc.Threads) > 0 {
			msg.ID = doc.Threads[0].Messages[0].ID
		}
		return documentStep{Do: "reply", ID: anyOf(m, doc.Threads, threadID), Message: &msg, Flag: m.IntN(3) == 0}
	case 9:
		return documentStep{Do: "resolve", ID: anyOf(m, doc.Threads, threadID), Flag: m.IntN(2) == 0}
	case 10:
		s := documentStep{Do: "publish"}
		if m.IntN(2) == 0 {
			s.Threads = []string{anyOf(m, doc.Threads, threadID)}
		}
		if m.IntN(2) == 0 && len(doc.Threads) > 0 {
			s.Drafts = []string{doc.Threads[0].Messages[0].ID}
		}
		return s
	case 11:
		start, end := m.span(doc.Text)
		return documentStep{Do: "fit", Start: start, End: end}
	case 12:
		start, end := m.span(doc.Text)
		return documentStep{Do: "holds", Start: max(0, start), End: max(0, end)}
	}
	by := m.edit()
	if ids := editIDs(doc, false); m.IntN(30) == 0 && len(ids) > 0 {
		by.ID = ids[0]
	}
	op := livedoc.Op{ID: m.id("op"), Client: "c", Splices: m.splices(doc.Text)}
	return documentStep{Do: "apply", Op: &op, By: &by}
}

func madeUpDocuments() []documentVector {
	m := &documentMaker{Rand: rand.New(rand.NewPCG(*documentSeed, 1))}
	var out []documentVector
	for range *documentCount {
		v := documentVector{Start: m.text(8)}
		doc := livedoc.NewDocument(v.Start)
		for range 14 {
			v.Steps = append(v.Steps, m.step(doc).run(doc))
		}
		out = append(out, v)
	}
	return out
}

func TestDocumentVectors(t *testing.T) {
	if *updateDocuments {
		lines := []string{}
		for _, v := range madeUpDocuments() {
			lines = append(lines, marshal(v))
		}
		if err := os.WriteFile(documentVectorsPath, []byte("[\n"+strings.Join(lines, ",\n")+"\n]\n"), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	raw, err := os.ReadFile(documentVectorsPath)
	if err != nil {
		t.Fatal(err)
	}
	var vectors []documentVector
	if err := json.Unmarshal(raw, &vectors); err != nil {
		t.Fatal(err)
	}
	for i, v := range vectors {
		doc := livedoc.NewDocument(v.Start)
		for j, want := range v.Steps {
			if got := want.run(doc); got.WantAfter != want.WantAfter || got.WantErr != want.WantErr || got.WantHolds != want.WantHolds || !slices.Equal(got.WantSplices, want.WantSplices) {
				t.Fatalf("document %d step %d %s:\n got %s\nwant %s", i, j, want.Do, marshal(got), marshal(want))
			}
		}
	}
}
