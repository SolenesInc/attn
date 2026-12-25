package command

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"sort"
	"strings"

	"github.com/victorarias/attn/internal/protocol"
)

type Principal uint8

const (
	PrincipalLocalUser Principal = iota
	PrincipalClient
)

type Caller struct {
	Session        protocol.SessionID
	Profile        string
	Terminal       protocol.TerminalID
	Directory      string
	GitEnvironment map[string]string
	ThroughTools   bool
	OnlyReads      bool
	Principal      Principal
	ClientID       string
	ClientName     string
}

func (c Caller) Sees(profile string) bool {
	if c.Principal == PrincipalClient {
		return c.Profile != "" && c.Profile == profile
	}
	return c.Profile == "" || c.Profile == profile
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
	external          bool
	caller            string
	sessionTarget     bool
	fixes             map[string]string
}

func CallerRole(name string) string {
	if role := specs()[name].caller; role != "" {
		return role
	}
	return "caller"
}

func SessionFlagNamesTarget(name string) bool {
	return specs()[name].sessionTarget
}

type Layer struct {
	handlers map[string]Handler
}

type Then struct {
	Result    any
	After     func()
	ShownOnce bool
}

func New(handlers map[string]Handler) (*Layer, error) {
	return newLayer(handlers, func(spec) bool { return true })
}

func WithoutDaemon(handlers map[string]Handler) (*Layer, error) {
	return newLayer(handlers, func(s spec) bool { return s.runsWithoutDaemon })
}

func newLayer(handlers map[string]Handler, serves func(spec) bool) (*Layer, error) {
	var problems []string
	for name := range handlers {
		if s, ok := specs()[name]; !ok || !serves(s) {
			problems = append(problems, fmt.Sprintf("handler for %q, which is not a catalog command this layer serves", name))
		}
	}
	for name, s := range specs() {
		if _, ok := handlers[name]; !ok && serves(s) {
			problems = append(problems, fmt.Sprintf("no handler for %q", name))
		}
	}
	if len(problems) > 0 {
		sort.Strings(problems)
		return nil, errors.New("command layer: " + strings.Join(problems, "; "))
	}
	return &Layer{handlers: handlers}, nil
}

func (l *Layer) Run(ctx context.Context, c Caller, name string, args json.RawMessage) (any, *Refusal) {
	handler, ok := l.handlers[name]
	if !ok {
		return nil, Usage("%q is not a command", name)
	}
	if c.Principal == PrincipalClient {
		if c.Profile == "" {
			return nil, Refuse("not_allowed", "external client caller has no bound profile")
		}
		if !specs()[name].external {
			return nil, Refuse("not_allowed", "%q is not available to external clients", name)
		}
	}
	if c.Terminal != "" && !specs()[name].anyone && (specs()[name].needsSession || c.Profile == "") {
		if !specs()[name].sessionFlag {
			return nil, Refuse("no_session", "terminal %s is not showing a session", c.Terminal)
		}
		return nil, Refuse("no_session", "terminal %s is not showing a session; pass {session} <id> to identify the caller; {profile} <name|id> selects a garden and does not identify a session", c.Terminal)
	}
	result, err := handler(ctx, c, args)
	if err != nil {
		refusal := AsRefusal(err)
		if refusal.Fix == "" {
			refusal.Fix = specs()[name].fixes[refusal.Code]
		}
		return nil, refusal
	}
	return result, nil
}

type Teaching string

func AsRefusal(err error) *Refusal {
	var refusal *Refusal
	if errors.As(err, &refusal) {
		return refusal
	}
	code := protocol.RefusalUnclassified
	if class := protocol.RefusalOf(err); class != nil {
		code = *class
	}
	return &Refusal{Code: string(code), Message: protocol.MentionedText(err)}
}

func Response(result any, refusal *Refusal) protocol.Response {
	if refusal == nil {
		return protocol.Response{Ok: true, CommandResult: result}
	}
	reply := protocol.Response{Ok: false, CommandRefusal: &protocol.CommandRefusal{Code: refusal.Code, Message: refusal.Message}}
	if refusal.Fix != "" {
		reply.CommandRefusal.Fix = protocol.Ptr(refusal.Fix)
	}
	if !refusal.Arguments {
		reply.Error = protocol.Ptr(protocol.CLIText(refusal.Message))
		reply.Refusal = protocol.Ptr(protocol.Refusal(refusal.Code))
	}
	return reply
}
