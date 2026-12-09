package livedoc_test

import (
	"testing"
	"time"

	"github.com/victorarias/attn/internal/livedoc"
)

func TestThreadsAnchorThroughSplicesReanchorAndRevert(t *testing.T) {
	now := time.Date(2026, 12, 9, 12, 0, 0, 0, time.UTC)
	cases := []struct {
		name       string
		initial    string
		start, end int
		quote      string
		resolved   bool
		splice     livedoc.Splice
		wantQuote  string
		wantOrphan bool
	}{
		{
			name:    "prefix insert shifts anchor",
			initial: "Keep retry bounded here.",
			start:   5, end: 18, quote: "retry bounded",
			splice:    livedoc.Splice{At: 0, Ins: "Lead. "},
			wantQuote: "retry bounded",
		},
		{
			name:    "suffix insert leaves anchor",
			initial: "Keep retry bounded here.",
			start:   5, end: 18, quote: "retry bounded",
			splice:    livedoc.Splice{At: 24, Ins: " Done."},
			wantQuote: "retry bounded",
		},
		{
			name:    "damaged quote re-anchors uniquely",
			initial: "Keep retry bounded here.",
			start:   5, end: 18, quote: "retry bounded",
			splice:    livedoc.Splice{At: 5, Del: 13, Ins: "moved and retry bounded"},
			wantQuote: "retry bounded",
		},
		{
			name:    "multi-byte UTF-8 quote re-anchors uniquely",
			initial: "Note: —café ready.",
			start:   6, end: 6 + len("—café"), quote: "—café",
			splice:    livedoc.Splice{At: 6, Del: len("—café"), Ins: "shifted —café"},
			wantQuote: "—café",
		},
		{
			name:    "duplicate quote stays orphaned",
			initial: "Keep retry here.",
			start:   5, end: 10, quote: "retry",
			splice:     livedoc.Splice{At: 5, Del: 5, Ins: "retry and retry"},
			wantOrphan: true,
		},
		{
			name:    "resolved thread skips re-anchor scan when damaged",
			initial: "Keep retry bounded here.",
			start:   5, end: 18, quote: "retry bounded",
			resolved:   true,
			splice:     livedoc.Splice{At: 5, Del: 13, Ins: "moved and retry bounded"},
			wantOrphan: true,
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			doc := livedoc.NewDocument(tc.initial)
			err := doc.OpenThread(livedoc.Thread{
				ID:       "t1",
				Start:    tc.start,
				End:      tc.end,
				Quote:    tc.quote,
				Kind:     livedoc.ThreadKindQuestion,
				Resolved: tc.resolved,
				Messages: []livedoc.ThreadMessage{{ID: "m1", Author: livedoc.Author{Kind: livedoc.AuthorUser}, Text: "Check?", CreatedAt: now}},
			})
			if err != nil {
				t.Fatalf("OpenThread: %v", err)
			}
			if err := doc.Apply(livedoc.Op{ID: "op1", Splices: []livedoc.Splice{tc.splice}}, livedoc.ByUser()); err != nil {
				t.Fatalf("Apply: %v", err)
			}
			got := doc.Threads[0]
			if got.Orphan != tc.wantOrphan {
				t.Fatalf("orphan = %v, want %v (thread=%+v text=%q)", got.Orphan, tc.wantOrphan, got, doc.Text)
			}
			if !tc.wantOrphan && doc.Text[got.Start:got.End] != tc.wantQuote {
				t.Fatalf("anchored slice = %q, want %q", doc.Text[got.Start:got.End], tc.wantQuote)
			}
		})
	}

	doc := livedoc.NewDocument("Keep retry bounded here.")
	if err := doc.OpenThread(livedoc.Thread{
		ID:       "t1",
		Start:    5,
		End:      18,
		Quote:    "retry bounded",
		Kind:     livedoc.ThreadKindComment,
		Messages: []livedoc.ThreadMessage{{ID: "m1", Author: livedoc.Author{Kind: livedoc.AuthorUser}, Text: "Note", CreatedAt: now}},
	}); err != nil {
		t.Fatal(err)
	}
	edit := livedoc.Edit{ID: "e1", Author: livedoc.Author{Kind: livedoc.AuthorAgent, SessionID: "s1", Name: "bot"}, At: now}
	if err := doc.Apply(livedoc.Op{ID: "op1", Splices: []livedoc.Splice{{At: 5, Del: 13, Ins: "removed"}}}, edit); err != nil {
		t.Fatal(err)
	}
	if !doc.Threads[0].Orphan {
		t.Fatalf("expected thread orphaned after agent deleted quote")
	}
	if _, err := doc.Revert("e1"); err != nil {
		t.Fatalf("Revert: %v", err)
	}
	if doc.Threads[0].Orphan || doc.Text[doc.Threads[0].Start:doc.Threads[0].End] != "retry bounded" {
		t.Fatalf("expected Revert to re-anchor quote, got %+v in %q", doc.Threads[0], doc.Text)
	}
}

func TestPublishThreadDraftsFiltersByThreadAndMessage(t *testing.T) {
	now := time.Date(2026, 12, 9, 12, 0, 0, 0, time.UTC)
	doc := livedoc.NewDocument("Body.")
	user := livedoc.Author{Kind: livedoc.AuthorUser}
	for _, id := range []string{"t1", "t2"} {
		if err := doc.OpenThread(livedoc.Thread{
			ID:       id,
			Messages: []livedoc.ThreadMessage{{ID: id + "-m1", Author: user, Text: "first", CreatedAt: now, Pending: true}},
		}); err != nil {
			t.Fatal(err)
		}
		if err := doc.ReplyThread(id, livedoc.ThreadMessage{ID: id + "-m2", Author: user, Text: "second", CreatedAt: now, Pending: true}, false); err != nil {
			t.Fatal(err)
		}
	}
	doc.PublishThreadDrafts([]string{"t1"}, []string{"t1-m2"})
	if !doc.Threads[0].Messages[0].Pending || doc.Threads[0].Messages[1].Pending {
		t.Fatalf("t1 pending = [%v, %v], want [true, false]", doc.Threads[0].Messages[0].Pending, doc.Threads[0].Messages[1].Pending)
	}
	if !doc.Threads[1].Messages[0].Pending || !doc.Threads[1].Messages[1].Pending {
		t.Fatalf("t2 drafts should stay pending: %+v", doc.Threads[1].Messages)
	}
	doc.PublishThreadDrafts([]string{"t1"}, nil)
	if doc.Threads[0].Messages[0].Pending || !doc.Threads[1].Messages[0].Pending {
		t.Fatalf("thread-scoped publish mismatched: t1=%+v t2=%+v", doc.Threads[0].Messages, doc.Threads[1].Messages)
	}
	if err := doc.ReplyThread("t1", livedoc.ThreadMessage{ID: "", Author: user, Text: "no id", CreatedAt: now}, false); err == nil {
		t.Fatalf("expected empty reply id to fail")
	}
	doc.PublishThreadDrafts(nil, nil)
	if doc.Threads[1].Messages[0].Pending || doc.Threads[1].Messages[1].Pending {
		t.Fatalf("unscoped publish should flush remaining drafts")
	}
}
