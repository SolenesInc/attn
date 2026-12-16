package harness

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"

	"github.com/victorarias/attn/internal/courier"
)

type ChatAdapter interface {
	Adapter
	ChatPart
}

type ChatPart interface {
	Timeline(ctx context.Context, s SessionID) (courier.Source, error)
	Rows(ctx context.Context, s SessionID, q RowsQuery) (json.RawMessage, error)
	Interrupt(ctx context.Context, s SessionID, request string) error
	Continue(ctx context.Context, s SessionID) error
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
