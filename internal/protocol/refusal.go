package protocol

import (
	"fmt"
	"regexp"
	"strings"
	"sync"
)

type RefusedError struct {
	reason Refusal
	err    error
}

func Refuse(reason Refusal, format string, args ...any) error {
	return &RefusedError{reason: reason, err: fmt.Errorf(format, args...)}
}

func (e *RefusedError) Error() string { return CLIText(e.err.Error()) }

var CommandMention = sync.OnceValue(func() *regexp.Regexp { return regexp.MustCompile("`?\\{(attn [^{}]*)\\}`?") })

func CLIText(text string) string {
	return CommandMention().ReplaceAllStringFunc(text, func(mention string) string {
		open := strings.Index(mention, "{")
		close := strings.LastIndex(mention, "}")
		return mention[:open] + mention[open+1:close] + mention[close+1:]
	})
}
