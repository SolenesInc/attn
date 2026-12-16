package crew

import (
	"fmt"
	"slices"
	"strings"
	"unicode"
	"unicode/utf8"
)

// BuiltinIcons are the icons the app draws by name, as role_icon.rs in the Mac app names them.
var BuiltinIcons = []string{"search", "diamond", "code", "arrow", "list", "bug", "spark", "circle", "layers"}

// maxEmojiRunes fits the longest emoji ZWJ sequences, such as a family of four with skin tones.
const maxEmojiRunes = 16

// ParseIcon reads a member's icon: one of BuiltinIcons, one emoji, or empty for the default crew mark.
func ParseIcon(raw string) (string, error) {
	icon := strings.TrimSpace(raw)
	if icon == "" || slices.Contains(BuiltinIcons, strings.ToLower(icon)) {
		return strings.ToLower(icon), nil
	}
	if utf8.RuneCountInString(icon) <= maxEmojiRunes && !strings.ContainsFunc(icon, notEmojiPart) {
		return icon, nil
	}
	return "", fmt.Errorf("%q is not an icon: pass one emoji, one of %s, or empty for the crew sun; an SVG goes in --icon-svg", raw, strings.Join(BuiltinIcons, ", "))
}

func notEmojiPart(r rune) bool {
	return r < utf8.RuneSelf || !unicode.In(r, unicode.So, unicode.Sk, unicode.Mn, unicode.Me, unicode.Cf)
}
