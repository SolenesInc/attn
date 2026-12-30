package modules

import (
	"testing"
	"unicode/utf8"
)

const (
	// Measured 2026-12-26, with controls in a list's rows and what a chat card does
	// on a phone in the overview, and a screen's action, ui.ask, ui.form, ui.choice, ui.steps, ui.media, key hints, a spinner and
	// the crew, bot and desktop parts in luau: LuauGuide = 17,405 chars.
	// Measured 2026-12-30, with install, update, reload, fork, and offline Git restore in guide.md
	// and file/folder types, where placement, and stamping in programs.md:
	// Guide = 6,122 chars (6,918 before), ProgramsGuide = 8,606 chars.
	maxOverviewGuideChars = 7000
	maxLuauGuideChars     = 17800
	maxProgramsGuideChars = 9000
	maxBoardGuideChars    = 2900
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
		{"board", BoardGuide(), maxBoardGuideChars},
	} {
		if n := utf8.RuneCountInString(tc.text); n > tc.limit {
			t.Errorf("module guide %s is %d chars, over tripwire %d; cut dead narration or split before bumping", tc.name, n, tc.limit)
		}
	}
}
