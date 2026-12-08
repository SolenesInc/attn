package harness

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"

	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/protocol"
)

// Chat is the optional part of a harness whose sessions are chats: it carries a chat's timeline to a screen and takes
// what the person does to the chat.
type Chat interface {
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

// ServerChat is the optional part of a chat harness whose server also answers approvals and runs calls as jobs.
type ServerChat interface {
	// Approve answers the call that waits for the person; accepted is false when another answer came first.
	Approve(ctx context.Context, s SessionID, approval string, allow bool) (accepted bool, err error)
	// Background moves the calls that hold the chat's run to the background as jobs, and answers those that stayed.
	Background(ctx context.Context, s SessionID) (moved []protocol.ChatMovedCall, held []protocol.ChatHeldCall, err error)
	// JobStop stops one job of the chat, or with no job every job of an idle chat.
	JobStop(ctx context.Context, s SessionID, job, request string) error
}

var errNoTimeline = errors.New("its harness keeps no timeline attn can watch")

// NoChat is the answer for a session with no chat attn can watch.
func NoChat(s SessionID) error {
	return fmt.Errorf("session %s has no chat: %w", s, errNoTimeline)
}
