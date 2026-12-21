package surface

import (
	"testing"
	"unicode/utf8"
)

// Measured 2026-12-21 after cutting dead plain-form lines across 16 node kinds:
// Reference() = 5,123 chars. Tripwire catches unactionable accretion.
const maxSurfaceReferenceChars = 6000

func TestSurfaceGuideStaysConciseAndActionable(t *testing.T) {
	text := Reference()
	if n := utf8.RuneCountInString(text); n > maxSurfaceReferenceChars {
		t.Errorf("surface.Reference() is %d chars, over tripwire %d; cut dead narration before bumping", n, maxSurfaceReferenceChars)
	}
}
