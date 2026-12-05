package livedoc

import "slices"

type SuggestionState string

const (
	SuggestionPending SuggestionState = "pending"
	SuggestionReady   SuggestionState = "ready"
	SuggestionFailed  SuggestionState = "failed"
	SuggestionStale   SuggestionState = "stale"
)

type SuggestionMode string

const (
	SuggestionReplace     SuggestionMode = "replace"
	SuggestionInsertAfter SuggestionMode = "insert-after"
)

// Suggestion proposes text for the range [Start, End), which held Asked when it was asked for.
// Edit names the edit it becomes on accept.
type Suggestion struct {
	ID           string          `json:"id"`
	Edit         string          `json:"edit"`
	Start        int             `json:"start"`
	End          int             `json:"end"`
	Asked        string          `json:"asked"`
	State        SuggestionState `json:"state"`
	Alternatives []string        `json:"alternatives,omitempty"`
	Chosen       int             `json:"chosen"`
	Mode         SuggestionMode  `json:"mode"`
}

func throughSplices(suggestions []Suggestion, splices []Splice) []Suggestion {
	if len(suggestions) == 0 {
		return suggestions
	}
	out := slices.Clone(suggestions)
	for _, s := range splices {
		for i := range out {
			out[i] = out[i].through(s)
		}
	}
	return out
}

func (s Suggestion) through(sp Splice) Suggestion {
	if sp.Del > 0 {
		if sp.At < s.End && sp.At+sp.Del > s.Start {
			s = s.stale()
		}
		s.Start, s.End = throughDelete(s.Start, sp), throughDelete(s.End, sp)
	}
	if n := len(sp.Ins); n > 0 {
		if sp.At > s.Start && sp.At < s.End {
			s = s.stale()
		}
		if s.Start >= sp.At {
			s.Start += n
		}
		if s.End > sp.At {
			s.End += n
		}
		s.End = max(s.End, s.Start)
	}
	return s
}

func (s Suggestion) stale() Suggestion {
	if s.State == SuggestionPending || s.State == SuggestionReady {
		s.State = SuggestionStale
	}
	return s
}
