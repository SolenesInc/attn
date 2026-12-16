package crew

import (
	"os"
	"regexp"
	"slices"
	"testing"
)

func TestBuiltinIconsAreTheIconsTheMacAppDrawsByName(t *testing.T) {
	source, err := os.ReadFile("../../native/crates/attn-app/src/desktop/role_icon.rs")
	if err != nil {
		t.Fatal(err)
	}
	var drawn []string
	for _, match := range regexp.MustCompile(`\(\s*"([a-z]+)",\s*stroked!`).FindAllSubmatch(source, -1) {
		drawn = append(drawn, string(match[1]))
	}
	if !slices.Equal(drawn, BuiltinIcons) {
		t.Errorf("role_icon.rs draws %q, BuiltinIcons names %q", drawn, BuiltinIcons)
	}
}

func TestParseIconTakesANamedIconOrOneEmoji(t *testing.T) {
	for raw, want := range map[string]string{"": "", "  ": "", "Bug": "bug", "🦉": "🦉", "❤️": "❤️", "🇵🇹": "🇵🇹", "👨‍👩‍👧‍👦": "👨‍👩‍👧‍👦"} {
		if got, err := ParseIcon(raw); err != nil || got != want {
			t.Errorf("ParseIcon(%q) = %q, %v, want %q", raw, got, err, want)
		}
	}
	for _, raw := range []string{"owl", "A", "🦉 owl", "日本"} {
		if got, err := ParseIcon(raw); err == nil {
			t.Errorf("ParseIcon(%q) = %q, want a refusal", raw, got)
		}
	}
}
