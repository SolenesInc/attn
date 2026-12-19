package harness

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"

	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/stepclock"
)

// ChatRetryTimer names the wait before a chat opens its connection again after it failed with an error other than
// its agent's end.
const ChatRetryTimer stepclock.Name = "chat-retry"

// ChatIdleTimer names the wait after which a chat's agent that has nothing to do stops.
const ChatIdleTimer stepclock.Name = "chat-idle"

// ChatWakeTimer names the wait until the time a chat's mapper asked to step again with nothing new to read.
const ChatWakeTimer stepclock.Name = "chat-wake"

type ChatAdapter interface {
	Adapter
	ChatPart
}

type ChatPart interface {
	Timeline(ctx context.Context, s SessionID) (courier.Source, error)
	Rows(ctx context.Context, s SessionID, q RowsQuery) (json.RawMessage, error)
	Interrupt(ctx context.Context, s SessionID, request string) error
	Continue(ctx context.Context, s SessionID) error
	Post(ctx context.Context, s SessionID, request, text string) error
	Model(ctx context.Context, s SessionID, model, effort string) (chosen string, err error)
	Leave(ctx context.Context, s SessionID, to Choice) error
}

type Choice struct {
	Harness ID     `json:"harness"`
	Model   string `json:"model,omitempty"`
	Effort  string `json:"effort,omitempty"`
}

type RowsQuery struct {
	From, To, Limit *int
	Work            *string
}

var errNoTimeline = errors.New("its harness keeps no timeline attn can watch")

func NoChat(s SessionID) error {
	return fmt.Errorf("session %s has no chat: %w", s, errNoTimeline)
}
