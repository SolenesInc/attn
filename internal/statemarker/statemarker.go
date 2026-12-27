package statemarker

import (
	"regexp"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/protocol"
)

var markerRegex = sync.OnceValue(func() *regexp.Regexp {
	return regexp.MustCompile(`<!--\s*attn:state=([A-Za-z_]+)\s*-->`)
})

func States() []string {
	return []string{protocol.StateWaitingInput, protocol.StateIdle}
}

func Strip(text string) string {
	if !markerRegex().MatchString(text) {
		return text
	}
	return strings.TrimRight(markerRegex().ReplaceAllString(text, ""), " \t\r\n")
}
