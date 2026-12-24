package textdiff

import (
	"slices"
	"testing"
)

func TestStandingNamesOnlyWhatOthersChangedAndStillHolds(t *testing.T) {
	own := func(text string) Version { return Version{Text: text, Own: true} }
	other := func(text string) Version { return Version{Text: text} }
	for name, test := range map[string]struct {
		versions       []Version
		removed, added []string
	}{
		"others reword a line":                                  {[]Version{own("a\nX"), other("a\nX2")}, []string{"X"}, []string{"X2"}},
		"others remove a line and restore it":                   {[]Version{own("X"), other(""), other("X")}, nil, nil},
		"a line that others only had in passing":                {[]Version{own("a"), other("b"), other("c")}, []string{"a"}, []string{"c"}},
		"the reader changes another line after others":          {[]Version{own("a\nX"), other("a"), own("a\nY")}, []string{"X"}, nil},
		"the reader restores what others removed":               {[]Version{own("X"), other(""), own("X")}, nil, nil},
		"others remove again what the reader restored":          {[]Version{own("a\nX"), other("a"), own("a\nX"), other("a")}, []string{"X"}, nil},
		"others remove their own line after the reader kept it": {[]Version{own("a"), other("a\nX"), own("b\nX"), other("b")}, []string{"X"}, nil},
		"only the reader changes the text":                      {[]Version{own("a"), own("b")}, nil, nil},
		"a line moves and a blank line comes":                   {[]Version{own("a\nb\nc"), other("b\n\na\nc")}, nil, nil},
		"one of two equal lines goes":                           {[]Version{own("a\nb\na"), other("a\nb")}, nil, nil},
		"others remove two equal lines":                         {[]Version{own("a\nb\na"), other("b")}, []string{"a"}, nil},
		"the whole text comes back":                             {[]Version{own(""), other("a\nb")}, nil, []string{"a", "b"}},
		"nothing was changed":                                   {[]Version{own("a")}, nil, nil},
		"there is no text":                                      {nil, nil, nil},
	} {
		t.Run(name, func(t *testing.T) {
			removed, added := Standing(test.versions)
			if !slices.Equal(removed, test.removed) || !slices.Equal(added, test.added) {
				t.Errorf("removed %q and added %q, want %q and %q", removed, added, test.removed, test.added)
			}
		})
	}
}
