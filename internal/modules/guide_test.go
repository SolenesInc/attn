package modules

import (
	"testing"
	"unicode/utf8"
)

const (
	// Measured 2026-12-26, with controls in a list's rows, the steps around pull, push and open and what a chat card does
	// on a phone in the overview, and a screen's action, ui.ask, ui.form, ui.choice, ui.steps, ui.media, key hints, a spinner and
	// the crew, bot and desktop parts in luau: Guide = 6,346 chars, LuauGuide = 17,405 chars.
	// Measured 2026-12-27, with programs on outposts, which live through a dropped connection and are not restarted there:
	// ProgramsGuide = 6,851 chars.
	maxOverviewGuideChars = 6400
	maxLuauGuideChars     = 17800
	maxProgramsGuideChars = 6900
)

func TestModuleGuidesStayConcise(t *testing.T) {
	for _, tc := range []struct {
		name  string
		text  string
		limit int
	}{
		{"overview", Guide(), maxOverviewGuideChars},
		{"luau", LuauGuide(), maxLuauGuideChars},
		{"programs", ProgramsGuide(), maxProgramsGuideChars},
	} {
		if n := utf8.RuneCountInString(tc.text); n > tc.limit {
			t.Errorf("module guide %s is %d chars, over tripwire %d; cut dead narration or split before bumping", tc.name, n, tc.limit)
		}
	}
}
