package modules

import (
	"testing"
	"unicode/utf8"
)

const (
	// Measured 2026-12-22, with saves that run, surface shot, and window and machine data in the overview:
	// Guide = 4,259 chars, LuauGuide = 11,499 chars.
	// With the arguments and results of commands: ProgramsGuide = 4,870 chars.
	maxOverviewGuideChars = 5400
	maxLuauGuideChars     = 13800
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
