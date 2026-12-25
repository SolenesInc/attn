package chatlog

import (
	"context"
	"slices"
	"strings"
)

const lastSaidPage = 64

// CardEntry starts the id of a card's entry. The card's key follows, when it has one.
const CardEntry = "card/"

// HandedEntry starts the id of the entry of an input that an agent took. The input's id follows.
const HandedEntry = "u/"

// Speech is what a run has said so far to the person.
type Speech struct {
	begun     bool
	continued bool
	byAttn    bool
	held      bool
	hidden    bool
	wrote     bool
	words     bool
}

func (s *Speech) Hear(d Data) {
	if n, ok := d.(Notice); ok && n.Event == NoticeContinued && !s.begun {
		s.continued, s.byAttn = true, n.ByAttn
	}
	if n, ok := d.(Notice); ok && n.Event == NoticeHidden {
		s.hidden = true
	}
	if !InRun(d) {
		return
	}
	if !s.begun {
		handed, attns := d.(Attn)
		s.begun, s.held, s.byAttn = true, handed.Held, attns && (s.byAttn || !s.continued)
	}
	switch d := d.(type) {
	case User:
		s.wrote = true
	case Assistant:
		s.words = s.words || strings.TrimSpace(d.Text) != ""
	}
}

// ByAttn holds for a run that attn's input started, and for one that continues such a run.
func (s Speech) ByAttn() bool { return s.begun && s.byAttn }

// HoldsWords holds while the person may still never read what the open run said.
func (s Speech) HoldsWords() bool { return s.ByAttn() && !s.wrote && (s.held || !s.words) }

// Waits holds while the open run shows nothing. A run that the person continued shows from its start.
func (s Speech) Waits() bool { return s.HoldsWords() && !s.continued }

// Unseen holds while the open run has said nothing and a screen does not show that it works. A held run shows that it
// works.
func (s Speech) Unseen() bool { return s.Waits() && !s.held }

func (s Speech) silent() bool { return s.ByAttn() && !s.wrote && (s.hidden || !s.words) }

// LastSaid is the newest entry with words for the person: a text that is a message, or a card whose key speaks. A run
// that showed nothing has neither.
func (c *Chat) LastSaid(ctx context.Context, speaks func(key string) bool) (Entry, bool, error) {
	speech, err := c.Speech(ctx)
	if err != nil {
		return Entry{}, false, err
	}
	texts, err := c.OpenTexts(ctx)
	if err != nil {
		return Entry{}, false, err
	}
	held := speech.HoldsWords()
	for before := int64(0); ; {
		read, err := c.Page(ctx, before, lastSaidPage)
		if err != nil || len(read.Entries) == 0 {
			return Entry{}, false, err
		}
		for _, entry := range slices.Backward(read.Entries) {
			switch d := entry.Data.(type) {
			case End:
				held = false
				if texts, err = c.TextsUntil(ctx, entry); err != nil {
					return Entry{}, false, err
				}
			case Card:
				if speaks(strings.TrimPrefix(entry.ID, CardEntry)) {
					return entry, true, nil
				}
			case Assistant:
				if !held && HasWords(d.Text) && texts.Message(entry) {
					return entry, true, nil
				}
			}
		}
		before = read.Entries[0].Seq
	}
}

// Shown is a run's entries that a person sees while the run shows nothing: cards, notices, and calls that wait for an
// answer with the calls that started their subagents.
func Shown(run []Entry) []Entry {
	asked := map[string]bool{}
	var shown []Entry
	for _, e := range slices.Backward(run) {
		switch d := e.Data.(type) {
		case Card:
			d.Run = ""
			e.Data = d
		case Notice:
		case Call:
			waits := d.Approval != nil && d.Approval.State == ApprovalWaiting
			if !waits && !asked[e.ID] {
				continue
			}
			asked[d.Parent] = true
		default:
			continue
		}
		shown = append(shown, e)
	}
	slices.Reverse(shown)
	return shown
}

// WithoutSilentRuns leaves of each run that ended with no reply only what Shown keeps. The entries may start inside a
// run, and fromStart tells whether one that did was silent.
func WithoutSilentRuns(entries []Entry) (kept []Entry, firstWasSilent bool) {
	run := 0
	first := true
	for i, e := range entries {
		end, ok := e.Data.(End)
		if !ok {
			continue
		}
		if end.Outcome == NoReply {
			kept = append(kept, Shown(entries[run:i+1])...)
			firstWasSilent = firstWasSilent || first
		} else {
			kept = append(kept, entries[run:i+1]...)
		}
		run, first = i+1, false
	}
	return append(kept, entries[run:]...), firstWasSilent
}
