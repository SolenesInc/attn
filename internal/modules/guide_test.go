package modules

import (
	"testing"
	"unicode/utf8"
)

const (
	// Measured 2026-12-26, with controls in a list's rows, the steps around pull, push and open, what a push does to a
	// started program (here and in programs) and what a chat card does on a phone in the overview, and a screen's action,
	// ui.ask, ui.form, ui.choice, ui.steps, ui.media, key hints, a spinner and the crew, bot and desktop parts in luau:
	// Guide = 6,585 chars, LuauGuide = 17,418 chars, ProgramsGuide = 6,490 chars.
	maxOverviewGuideChars = 6650
	maxLuauGuideChars     = 17800
	maxProgramsGuideChars = 6600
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
