package livedoc

import (
	"fmt"
	"slices"
	"strings"
	"time"
)

const (
	ThreadKindComment  = "comment"
	ThreadKindQuestion = "question"
)

// ThreadMessage is one message inside an anchored two-way document thread.
// Pending marks user-authored collab messages queued locally on the daemon until flushed in a batch.
type ThreadMessage struct {
	ID        string    `json:"id"`
	Author    Author    `json:"author"`
	Text      string    `json:"text"`
	CreatedAt time.Time `json:"created_at"`
	Pending   bool      `json:"pending,omitempty"`
}

// Thread is a two-way discussion anchored to byte range [Start, End) of Document.Text.
// An empty Quote with Start == 0 and End == 0 denotes an overall document thread.
type Thread struct {
	ID       string          `json:"id"`
	Start    int             `json:"start"`
	End      int             `json:"end"`
	Quote    string          `json:"quote"`
	Kind     string          `json:"kind"`
	Resolved bool            `json:"resolved,omitempty"`
	Orphan   bool            `json:"orphan,omitempty"`
	Messages []ThreadMessage `json:"messages"`
}

// Collab describes the active collaboration roster and agent edit policy on a live document.
type Collab struct {
	Active        bool     `json:"active"`
	ProfileID     string   `json:"profile_id,omitempty"`
	Collaborators []Author `json:"collaborators,omitempty"`
	Policy        string   `json:"policy,omitempty"`
}

// OpenThread adds t, or replaces an existing thread with the same id.
func (d *Document) OpenThread(t Thread) error {
	if t.ID == "" {
		return fmt.Errorf("a thread needs an id")
	}
	if len(t.Messages) == 0 {
		return fmt.Errorf("thread %s needs an opening message", t.ID)
	}
	if t.Kind != ThreadKindQuestion {
		t.Kind = ThreadKindComment
	}
	if t.Start < 0 || t.Start > t.End || t.End > len(d.Text) || !runeStart(d.Text, t.Start) || !runeStart(d.Text, t.End) {
		return fmt.Errorf("thread %s: range %d..%d does not fit a text of %d bytes", t.ID, t.Start, t.End, len(d.Text))
	}
	t.Messages = slices.Clone(t.Messages)
	if i := slices.IndexFunc(d.Threads, func(o Thread) bool { return o.ID == t.ID }); i >= 0 {
		d.Threads = slices.Clone(d.Threads)
		d.Threads[i] = t
		return nil
	}
	d.Threads = append(slices.Clone(d.Threads), t)
	return nil
}

// ReplyThread appends msg to threadID (idempotent on msg.ID) and resolves the thread when resolve is true.
func (d *Document) ReplyThread(threadID string, msg ThreadMessage, resolve bool) error {
	i := slices.IndexFunc(d.Threads, func(t Thread) bool { return t.ID == threadID })
	if i < 0 {
		return fmt.Errorf("no thread %s", threadID)
	}
	if msg.ID == "" {
		return fmt.Errorf("a reply needs an id")
	}
	next := slices.Clone(d.Threads)
	t := next[i]
	if !slices.ContainsFunc(t.Messages, func(m ThreadMessage) bool { return m.ID == msg.ID }) {
		t.Messages = append(slices.Clone(t.Messages), msg)
	}
	if resolve {
		t.Resolved = true
	}
	next[i] = t
	d.Threads = next
	return nil
}

// ResolveThread sets threadID's resolved status.
func (d *Document) ResolveThread(threadID string, resolved bool) error {
	i := slices.IndexFunc(d.Threads, func(t Thread) bool { return t.ID == threadID })
	if i < 0 {
		return fmt.Errorf("no thread %s", threadID)
	}
	next := slices.Clone(d.Threads)
	next[i].Resolved = resolved
	d.Threads = next
	return nil
}

// PublishThreadDrafts clears Pending on pending messages matching messageIDs when provided, or
// matching threadIDs when provided, or across every thread when both are empty.
func (d *Document) PublishThreadDrafts(threadIDs, messageIDs []string) {
	if len(d.Threads) == 0 {
		return
	}
	next := slices.Clone(d.Threads)
	changed := false
	for i := range next {
		if len(threadIDs) > 0 && !slices.Contains(threadIDs, next[i].ID) {
			continue
		}
		msgs := next[i].Messages
		copied := false
		for j := range msgs {
			if !msgs[j].Pending {
				continue
			}
			if len(messageIDs) > 0 && !slices.Contains(messageIDs, msgs[j].ID) {
				continue
			}
			if !copied {
				msgs = slices.Clone(msgs)
				copied = true
			}
			msgs[j].Pending = false
			changed = true
		}
		if copied {
			next[i].Messages = msgs
		}
	}
	if changed {
		d.Threads = next
	}
}

func threadsThroughSplices(threads []Thread, text string, splices []Splice) []Thread {
	if len(threads) == 0 || len(splices) == 0 {
		return threads
	}
	out := slices.Clone(threads)
	for i := range out {
		out[i] = out[i].Through(text, splices)
	}
	return out
}

// Through shifts t's anchor over splices that yielded text, re-anchoring unresolved threads to a
// unique occurrence of Quote when damaged or already orphaned.
func (t Thread) Through(text string, splices []Splice) Thread {
	if t.Quote == "" {
		t.Start, t.End, t.Orphan = 0, 0, false
		return t
	}
	if !t.Orphan {
		damaged := false
		for _, sp := range splices {
			if sp.Del > 0 {
				if sp.At < t.End && sp.At+sp.Del > t.Start {
					damaged = true
				}
				t.Start, t.End = throughDelete(t.Start, sp), throughDelete(t.End, sp)
			}
			if n := len(sp.Ins); n > 0 {
				if sp.At > t.Start && sp.At < t.End {
					damaged = true
				}
				if t.Start >= sp.At {
					t.Start += n
				}
				if t.End > sp.At {
					t.End += n
				}
				t.End = max(t.End, t.Start)
			}
		}
		if !damaged && t.Start < t.End && t.End <= len(text) {
			return t
		}
	}
	if t.Resolved {
		t.Orphan = true
		return t
	}
	if at := uniqueIndex(text, t.Quote); at >= 0 {
		t.Start, t.End, t.Orphan = at, at+len(t.Quote), false
		return t
	}
	t.Orphan = true
	return t
}

// FitAnchor ensures t fits within text at rune boundaries and matches Quote when anchored,
// re-anchoring to a unique match or marking the thread orphaned if the span drifted.
func (t Thread) FitAnchor(text string) Thread {
	if t.Quote == "" {
		t.Start, t.End, t.Orphan = 0, 0, false
		return t
	}
	if t.Start >= 0 && t.Start < t.End && t.End <= len(text) &&
		runeStart(text, t.Start) && runeStart(text, t.End) &&
		text[t.Start:t.End] == t.Quote {
		t.Orphan = false
		return t
	}
	if at := uniqueIndex(text, t.Quote); at >= 0 {
		t.Start, t.End, t.Orphan = at, at+len(t.Quote), false
		return t
	}
	t.Start, t.End, t.Orphan = 0, 0, true
	return t
}

func uniqueIndex(text, needle string) int {
	if needle == "" {
		return -1
	}
	first := strings.Index(text, needle)
	if first < 0 || strings.Contains(text[first+1:], needle) {
		return -1
	}
	return first
}
