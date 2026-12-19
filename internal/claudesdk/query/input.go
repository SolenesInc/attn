package query

import (
	"iter"

	"github.com/victorarias/attn/internal/claudesdk"
)

// Prompt is what a query sends the CLI: one string, or a stream of user messages.
type Prompt struct {
	text   *string
	stream iter.Seq2[claudesdk.UserMessage, error]
}

func Text(s string) Prompt { return Prompt{text: &s} }

// Messages is a prompt stream that ends when ch closes; a nil ch never yields.
func Messages(ch <-chan claudesdk.UserMessage) Prompt {
	return Stream(func(yield func(claudesdk.UserMessage, error) bool) {
		for m := range ch {
			if !yield(m, nil) {
				return
			}
		}
	})
}

// Stream is a prompt stream that ends when seq ends, or aborts the query when seq yields an error, as an input
// stream that throws does.
func Stream(seq iter.Seq2[claudesdk.UserMessage, error]) Prompt { return Prompt{stream: seq} }

func (q *Query) feed(p Prompt) {
	if p.text != nil {
		q.step(claudesdk.Send{At: now(), Message: claudesdk.StringPrompt(*p.text)})
		q.step(claudesdk.EndInput{At: now()})
		return
	}
	for m, err := range p.stream {
		if err != nil {
			q.abort()
			return
		}
		q.step(claudesdk.Send{At: now(), Message: m})
	}
	q.step(claudesdk.EndInput{At: now()})
}
