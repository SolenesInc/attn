package textdiff

import (
	"slices"
	"testing"
)

func TestStandingNamesOnlyWhatOthersChangedAndStillHolds(t *testing.T) {
	own := func(text string) Version { return Version{Text: text, Own: true} }
	other := func(text string) Version { return Version{Text: text} }
	for name, test := range map[string]struct {
		versions        []Version
		takenOut, putIn []string
	}{
		"others reword a line":                                    {[]Version{own("a\nX"), other("a\nX2")}, []string{"X"}, []string{"X2"}},
		"others take a line out and put it back":                  {[]Version{own("X"), other(""), other("X")}, nil, nil},
		"a line that others only had in passing":                  {[]Version{own("a"), other("b"), other("c")}, []string{"a"}, []string{"c"}},
		"the reader changes another line after others":            {[]Version{own("a\nX"), other("a"), own("a\nY")}, []string{"X"}, nil},
		"the reader puts back what others took out":               {[]Version{own("X"), other(""), own("X")}, nil, nil},
		"others take out again what the reader put back":          {[]Version{own("a\nX"), other("a"), own("a\nX"), other("a")}, []string{"X"}, nil},
		"others take out their own line after the reader kept it": {[]Version{own("a"), other("a\nX"), own("b\nX"), other("b")}, []string{"X"}, nil},
		"only the reader changes the text":                        {[]Version{own("a"), own("b")}, nil, nil},
		"a line moves and a blank line comes":                     {[]Version{own("a\nb\nc"), other("b\n\na\nc")}, nil, nil},
		"one of two equal lines goes":                             {[]Version{own("a\nb\na"), other("a\nb")}, nil, nil},
		"others take out two equal lines":                         {[]Version{own("a\nb\na"), other("b")}, []string{"a"}, nil},
		"the whole text comes back":                               {[]Version{own(""), other("a\nb")}, nil, []string{"a", "b"}},
		"nothing was changed":                                     {[]Version{own("a")}, nil, nil},
		"there is no text":                                        {nil, nil, nil},
	} {
		t.Run(name, func(t *testing.T) {
			takenOut, putIn := Standing(test.versions)
			if !slices.Equal(takenOut, test.takenOut) || !slices.Equal(putIn, test.putIn) {
				t.Errorf("taken out %q and put in %q, want %q and %q", takenOut, putIn, test.takenOut, test.putIn)
			}
		})
	}
}
