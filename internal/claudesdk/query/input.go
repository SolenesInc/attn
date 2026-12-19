package query

import (
	"encoding/json"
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

// UnmarshalJSON reads a JSON array of user messages as a stream that yields each in turn.
func (p *Prompt) UnmarshalJSON(b []byte) error {
	var messages []json.RawMessage
	if err := json.Unmarshal(b, &messages); err != nil {
		return err
	}
	*p = Stream(func(yield func(claudesdk.UserMessage, error) bool) {
		for _, m := range messages {
			if !yield(claudesdk.UserMessage{Raw: m}, nil) {
				return
			}
		}
	})
	return nil
}

// messages is the prompt as the user lines it sends: a string prompt is one.
func (p Prompt) messages() iter.Seq2[claudesdk.UserMessage, error] {
	if p.text != nil {
		return func(yield func(claudesdk.UserMessage, error) bool) { yield(claudesdk.StringPrompt(*p.text), nil) }
	}
	return p.stream
}

func (q *Query) feed(p Prompt) {
	for m, err := range p.messages() {
		if err != nil {
			q.abort()
			return
		}
		q.step(claudesdk.Send{At: now(), Message: m})
	}
	q.step(claudesdk.EndInput{At: now(), StringPrompt: p.text != nil})
}

// StreamInput writes each message of p to the CLI as it comes, then ends the CLI's input, as streamInput does once
// its iterable ends, even while the query's own prompt stream is still open. It returns the error p yields, if any,
// without ending the input.
func (q *Query) StreamInput(p Prompt) error {
	for m, err := range p.messages() {
		if err != nil {
			return err
		}
		write, err := claudesdk.CheckStreamItem(m)
		if err != nil {
			return err
		}
		if write {
			q.step(claudesdk.Send{At: now(), Message: m})
		}
	}
	_, err := q.Call("streamInput")
	return err
}
