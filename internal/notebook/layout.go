package notebook

import (
	"path/filepath"
	"strings"
)

func DefaultRoot(home, instance string) string {
	base := filepath.Join(home, "attn-notebook")
	p := strings.ToLower(strings.TrimSpace(instance))
	if p == "" || p == "default" {
		return base
	}
	return base + "-" + p
}

func CopyName(homePath string) string {
	return strings.Map(func(r rune) rune {
		if r >= 'a' && r <= 'z' || r >= '0' && r <= '9' || r == '.' || r == '_' || r == '-' {
			return r
		}
		return '-'
	}, strings.ToLower(filepath.Base(homePath)))
}
