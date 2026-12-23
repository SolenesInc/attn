package modules

import (
	"testing"
	"unicode/utf8"
)

const (
	// Measured 2026-12-22, with pull, push and open in the overview:
	// Guide = 5,027 chars, ProgramsGuide = 4,897 chars.
	// Measured 2026-12-23, with a screen's action and the crew, bot, desktop and snooze parts in
	// luau: LuauGuide = 15,162 chars.
	maxOverviewGuideChars = 5400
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
