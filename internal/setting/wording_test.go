package setting_test

import (
	"regexp"
	"testing"

	"github.com/victorarias/attn/internal/setting"
)

var (
	experimentalWord = regexp.MustCompile(`(?i)\bexperimental\b`)
	offByDefaultWord = regexp.MustCompile(`(?i)\boff by default\b`)
)

func TestFeatureWordingMatchesStage(t *testing.T) {
	for _, f := range setting.Features() {
		if f.Stage != setting.Experimental {
			if experimentalWord.MatchString(f.Description) || experimentalWord.MatchString(f.Summary) {
				t.Errorf("feature %s has Stage=%s but its wording still says experimental", f.Key, f.Stage)
			}
		}
		if f.Stage == setting.OnByDefault {
			if offByDefaultWord.MatchString(f.Description) || offByDefaultWord.MatchString(f.Summary) {
				t.Errorf("feature %s has Stage=OnByDefault but its wording still says off by default", f.Key)
			}
		}
	}
}
