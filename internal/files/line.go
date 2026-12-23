package files

import (
	"regexp"
	"sync"
)

var atLine = sync.OnceValue(func() *regexp.Regexp {
	return regexp.MustCompile(`^(.+?):[0-9]{1,7}(?:[:.][0-9]{1,7})?:?$`)
})

// WithoutLine is path without the line and column a link names after it, as split_line_col in attn-term reads them.
func WithoutLine(path string) string {
	if named := atLine().FindStringSubmatch(path); named != nil {
		return named[1]
	}
	return path
}
