package command

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"

	"github.com/victorarias/attn/internal/protocol"
)

type Caller struct {
	Session        protocol.SessionID
	Profile        string
	Terminal       protocol.TerminalID
	Directory      string
	GitEnvironment map[string]string
	ThroughTools   bool
	OnlyReads      bool
}

const CodeUsage = "usage"

type Refusal struct {
	Code      string
	Message   string
	Fix       string
	Arguments bool
}

func (r *Refusal) Error() string { return r.Message }

func Usage(format string, args ...any) *Refusal {
	return &Refusal{Code: CodeUsage, Message: fmt.Sprintf(format, args...), Arguments: true}
}

func Refuse(code, format string, args ...any) *Refusal {
	return &Refusal{Code: code, Message: fmt.Sprintf(format, args...), Arguments: true}
}

type Handler func(ctx context.Context, c Caller, args json.RawMessage) (any, error)

func Typed[A any](run func(ctx context.Context, c Caller, args A) (any, error)) Handler {
	return func(ctx context.Context, c Caller, raw json.RawMessage) (any, error) {
		var args A
		if len(bytes.TrimSpace(raw)) > 0 && string(raw) != "null" {
			decoder := json.NewDecoder(bytes.NewReader(raw))
			decoder.DisallowUnknownFields()
			if err := decoder.Decode(&args); err != nil {
				return nil, Usage("arguments: %v", err)
			}
		}
		return run(ctx, c, args)
	}
}

type spec struct {
	needsSession      bool
	anyone            bool
	sessionFlag       bool
	runsWithoutDaemon bool
	caller            string
	sessionTarget     bool
	fixes             map[string]string
}
