package livedoc

import (
	"slices"
	"strings"
	"time"
)

type ThreadMessage struct {
	ID        string    `json:"id"`
	Author    Author    `json:"author"`
	Text      string    `json:"text"`
	CreatedAt time.Time `json:"created_at"`
	Pending   bool      `json:"pending,omitempty"`
}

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

type Collab struct {
	Active        bool     `json:"active"`
	ProfileID     string   `json:"profile_id,omitempty"`
	Collaborators []Author `json:"collaborators,omitempty"`
	Policy        string   `json:"policy,omitempty"`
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
