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

func (p Prompt) messages() iter.Seq2[claudesdk.UserMessage, error] {
	if p.text != nil {
		return func(yield func(claudesdk.UserMessage, error) bool) { yield(claudesdk.StringPrompt(*p.text), nil) }
	}
	return p.stream
}

// send feeds p. The core has a string prompt before send returns, so ahead of any call its caller makes next
// (lifecycle/call-right-after-prompt, startup-call-right-after-prompt, spare-call-right-after-claim). It steps before
// and a string prompt with no line of the CLI between them, as the SDK sends both in one turn of its event loop.
func (q *Query) send(p Prompt, before ...claudesdk.Event) {
	if p.text != nil {
		q.step(append(before,
			claudesdk.Send{At: now(), Message: claudesdk.StringPrompt(*p.text)},
			claudesdk.EndInput{At: now(), StringPrompt: true})...)
		return
	}
	q.step(before...)
	go q.feed(p)
}

func (q *Query) feed(p Prompt) {
	for m, err := range p.messages() {
		if err != nil {
			q.abort()
			return
		}
		q.step(claudesdk.Send{At: now(), Message: m})
	}
	q.step(claudesdk.EndInput{At: now()})
}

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
