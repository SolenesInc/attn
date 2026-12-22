package modules

import (
	"testing"
	"unicode/utf8"
)

const (
	// Measured 2026-12-23, with the overview's steps around pull, push and open:
	// Guide = 6,379 chars, LuauGuide = 13,779 chars, ProgramsGuide = 5,540 chars.
	maxOverviewGuideChars = 7800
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
