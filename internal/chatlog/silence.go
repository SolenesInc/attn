package chatlog

import (
	"context"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/statemarker"
)

const lastSaidPage = 64

// CardEntry starts the id of a card's entry. The card's key follows, when it has one.
const CardEntry = "card/"

// HandedEntry starts the id of the entry of an input that an agent took. The input's id follows.
const HandedEntry = "u/"

// NoReplyText is what an agent writes, and nothing else, when attn's input needs nothing from the person.
const NoReplyText = "NO_REPLY"

// Speech is what a run has said so far to the person.
type Speech struct {
	begun     bool
	continued bool
	byAttn    bool
	shows     bool
	words     bool
}

func (s *Speech) Hear(d Data) {
	if n, ok := d.(Notice); ok && n.Event == NoticeContinued && !s.begun {
		s.continued, s.byAttn = true, n.ByAttn
	}
	if !InRun(d) {
		return
	}
	if !s.begun {
		_, attns := d.(Attn)
		s.begun, s.byAttn = true, attns && (s.byAttn || !s.continued)
	}
	switch d := d.(type) {
	case User:
		s.shows = true
	case Assistant:
		said := strings.TrimSpace(d.Text)
		if !strings.HasPrefix(NoReplyText, said) {
			s.shows = true
		}
		if said != "" && said != NoReplyText {
			s.words = true
		}
	}
}

// ByAttn holds for a run that attn's input started, and for one that continues such a run.
func (s Speech) ByAttn() bool { return s.begun && s.byAttn }

// HoldsWords holds while all the open run said could still become NoReplyText.
func (s Speech) HoldsWords() bool { return s.ByAttn() && !s.shows }

// Waits holds while the open run shows nothing. A run that the person continued shows from its start.
func (s Speech) Waits() bool { return s.HoldsWords() && !s.continued }

func (s Speech) silent() bool { return s.HoldsWords() && !s.words }

// LastSaid is the newest entry with words for the person: a reply, or a card whose key starts with cards. A run that
// showed nothing has no reply.
func (c *Chat) LastSaid(ctx context.Context, cards string) (Entry, bool, error) {
	speech, err := c.Speech(ctx)
	if err != nil {
		return Entry{}, false, err
	}
	silent := speech.HoldsWords()
	for before := int64(0); ; {
		read, err := c.Page(ctx, before, lastSaidPage)
		if err != nil || len(read.Entries) == 0 {
			return Entry{}, false, err
		}
		for _, entry := range slices.Backward(read.Entries) {
			switch d := entry.Data.(type) {
			case End:
				silent = d.Outcome == NoReply
			case Card:
				if cards != "" && strings.HasPrefix(entry.ID, CardEntry+cards) {
					return entry, true, nil
				}
			case Assistant:
				if !silent && strings.TrimSpace(statemarker.Strip(d.Text)) != "" {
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
