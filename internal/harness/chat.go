package harness

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"

	"github.com/victorarias/attn/internal/courier"
)

// ChatAdapter runs its harness in chats.
type ChatAdapter interface {
	Adapter
	ChatPart
}

// ChatPart is what a chat adapter adds to an adapter: it carries a chat's timeline to a screen and takes what the
// person does to the chat.
type ChatPart interface {
	// Timeline is the session's timeline as a courier carries it.
	Timeline(ctx context.Context, s SessionID) (courier.Source, error)
	// Rows reads the rows of the session's timeline that q names.
	Rows(ctx context.Context, s SessionID, q RowsQuery) (json.RawMessage, error)
	// Interrupt stops the chat's run as the person; the chat's interrupted row names the stop by request.
	Interrupt(ctx context.Context, s SessionID, request string) error
	// Continue runs the chat again from where its last run ended without an answer.
	Continue(ctx context.Context, s SessionID) error
	// Model switches the model and effort the chat asks next, and answers the model it chose as the catalog names it.
	Model(ctx context.Context, s SessionID, model, effort string) (chosen string, err error)
}

// RowsQuery names rows of a timeline: a page, a range, or one work row.
type RowsQuery struct {
	From, To, Limit *int
	Work            *string
}

var errNoTimeline = errors.New("its harness keeps no timeline attn can watch")

// NoChat is the answer for a session with no chat attn can watch.
func NoChat(s SessionID) error {
	return fmt.Errorf("session %s has no chat: %w", s, errNoTimeline)
}
