package harness

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"

	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
)

// ChatRetryTimer names the wait before a chat opens its connection again after it failed with an error other than
// its agent's end.
const ChatRetryTimer stepclock.Name = "chat-retry"

// ChatIdleTimer names the wait after which a chat's agent that has nothing to do stops.
const ChatIdleTimer stepclock.Name = "chat-idle"

// ChatWakeTimer names the wait until the time a chat's mapper asked to step again with nothing new to read.
const ChatWakeTimer stepclock.Name = "chat-wake"

// ChatCompactTimer names the wait until an idle chat compacts before its prompt cache expires.
const ChatCompactTimer stepclock.Name = "chat-compact"

type ChatAdapter interface {
	Adapter
	ChatPart
}

type ChatPart interface {
	Timeline(ctx context.Context, s SessionID) (courier.Source, error)
	Rows(ctx context.Context, s SessionID, q RowsQuery) (json.RawMessage, error)
	Interrupt(ctx context.Context, s SessionID, request string, target *protocol.ChatStopTarget) error
	Continue(ctx context.Context, s SessionID) error
	// UserActed ends what waits for the user's next act: the hold of their Stop, and a refused start.
	UserActed(ctx context.Context, s SessionID) error
	Model(ctx context.Context, s SessionID, model, effort string) (chosen string, err error)
	PermissionMode(ctx context.Context, s SessionID, mode protocol.ChatPermissionMode) error
	Leave(ctx context.Context, s SessionID, to Choice) error
	Approve(ctx context.Context, s SessionID, call string, a Approval) error
	Sync(ctx context.Context, s SessionID) error
	Place(ctx context.Context, s SessionID, card Card) (id string, err error)
}

type Card struct {
	Key     string
	Module  string
	Screen  string
	Subject json.RawMessage
	Text    string
}

type ApprovalChoice string

const (
	ApproveNow     ApprovalChoice = "now"
	ApproveSession ApprovalChoice = "session"
	ApproveAlways  ApprovalChoice = "always"
	ApproveRefuse  ApprovalChoice = "refuse"
)

type Approval struct {
	Choice   ApprovalChoice
	Patterns []string
	Words    string
}

type Choice struct {
	Harness ID     `json:"harness"`
	Model   string `json:"model,omitempty"`
	Effort  string `json:"effort,omitempty"`
}

type RowsQuery struct {
	From, To, Limit *int
	Work            *string
	Waiting         bool
}

var ErrStopTargetOver = errors.New("what this Stop was for already ended; nothing was stopped")

var errNoTimeline = errors.New("its harness keeps no timeline attn can watch")

func NoChat(s SessionID) error {
	return fmt.Errorf("session %s has no chat: %w", s, errNoTimeline)
}
