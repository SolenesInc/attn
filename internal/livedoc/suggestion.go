package livedoc

import (
	"fmt"
	"slices"
)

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
// Edit names the edit it becomes on accept, written by Author; Action and Ask are what was asked
// for, and Error why a failed suggestion has no alternatives.
type Suggestion struct {
	ID           string          `json:"id"`
	Edit         string          `json:"edit"`
	Author       Author          `json:"author"`
	Action       string          `json:"action,omitempty"`
	Ask          string          `json:"ask,omitempty"`
	Note         string          `json:"note,omitempty"`
	Start        int             `json:"start"`
	End          int             `json:"end"`
	Asked        string          `json:"asked"`
	State        SuggestionState `json:"state"`
	Alternatives []string        `json:"alternatives,omitempty"`
	Error        string          `json:"error,omitempty"`
	Mode         SuggestionMode  `json:"mode"`
}

// Suggest adds s, or replaces the suggestion with its id. Its range must fit the text.
func (d *Document) Suggest(s Suggestion) error {
	if s.ID == "" || s.Edit == "" {
		return fmt.Errorf("a suggestion needs an id and an edit")
	}
	if s.Start < 0 || s.Start > s.End || s.End > len(d.Text) || !runeStart(d.Text, s.Start) || !runeStart(d.Text, s.End) {
		return fmt.Errorf("suggestion %s: range %d..%d does not fit a text of %d bytes", s.ID, s.Start, s.End, len(d.Text))
	}
	if i := slices.IndexFunc(d.Suggestions, func(o Suggestion) bool { return o.ID == s.ID }); i >= 0 {
		d.Suggestions = slices.Clone(d.Suggestions)
		d.Suggestions[i] = s
		return nil
	}
	d.Suggestions = append(slices.Clone(d.Suggestions), s)
	return nil
}

// Dismiss drops the suggestion with id, if there is one.
func (d *Document) Dismiss(id string) {
	d.Suggestions = slices.DeleteFunc(slices.Clone(d.Suggestions), func(s Suggestion) bool { return s.ID == id })
	if len(d.Suggestions) == 0 {
		d.Suggestions = nil
	}
}

// Suggestion answers the suggestion with id.
func (d *Document) Suggestion(id string) (Suggestion, bool) {
	i := slices.IndexFunc(d.Suggestions, func(s Suggestion) bool { return s.ID == id })
	if i < 0 {
		return Suggestion{}, false
	}
	return d.Suggestions[i], true
}

// Through moves s through splices made after it was asked, as the document moves its suggestions.
func (s Suggestion) Through(splices []Splice) Suggestion {
	for _, sp := range splices {
		s = s.through(sp)
	}
	return s
}

func throughSplices(suggestions []Suggestion, splices []Splice) []Suggestion {
	if len(suggestions) == 0 {
		return suggestions
	}
	out := slices.Clone(suggestions)
	for i := range out {
		out[i] = out[i].Through(splices)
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
