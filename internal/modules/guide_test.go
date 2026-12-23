package modules

import (
	"testing"
	"unicode/utf8"
)

const (
	// Measured 2026-12-23, with the steps around pull, push and open in the overview, and a
	// screen's action, ui.ask and the crew, bot, desktop and snooze parts in luau:
	// Guide = 5,836 chars, LuauGuide = 15,720 chars, ProgramsGuide = 5,599 chars.
	maxOverviewGuideChars = 6000
	maxLuauGuideChars     = 15800
	maxProgramsGuideChars = 5600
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
