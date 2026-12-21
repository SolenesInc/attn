package modules

import (
	"testing"
	"unicode/utf8"
)

const (
	// Measured 2026-12-21 after splitting guide.md by task and cutting UI narration:
	// Guide = 3,240 chars, LuauGuide = 9,582 chars, ProgramsGuide = 3,204 chars.
	maxOverviewGuideChars = 4200
	maxLuauGuideChars     = 11500
	maxProgramsGuideChars = 4200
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
