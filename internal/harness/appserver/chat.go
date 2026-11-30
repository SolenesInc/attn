package appserver

import (
	"context"
	"strings"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
)

// ChatStop stops the run of the session's conversation as the person, as closing the session stops it as attn; what
// it said stays. It answers the person's own words that waited for the run, which the stop took back, oldest first.
func (c *Client) ChatStop(ctx context.Context, session protocol.SessionID) ([]string, error) {
	l, conversation, err := c.timelineOf(session)
	if err != nil {
		return nil, err
	}
	interrupted, err := l.interrupt(ctx, conversation, harness.VoiceUser)
	if err != nil {
		return nil, err
	}
	person := l.Author(harness.VoiceUser).ID
	var words []string
	for _, withdrawn := range interrupted.Withdrawn {
		if withdrawn.Author.ID == person {
			words = append(words, withdrawn.Text)
		}
	}
	return words, nil
}

// ChatContinue runs the session's conversation again from where its last run ended without an answer.
func (c *Client) ChatContinue(ctx context.Context, session protocol.SessionID) error {
	return c.chatCall(ctx, session, "conversation/continue", nil, nil)
}

// ChatApprove answers the call of the session's conversation that waits for the person; accepted is false when
// another answer came first or the call no longer waits.
func (c *Client) ChatApprove(ctx context.Context, session protocol.SessionID, approval string, allow bool) (accepted bool, err error) {
	var answer struct {
		Accepted bool `json:"accepted"`
	}
	err = c.chatCall(ctx, session, "approval/resolve", map[string]any{"approval": approval, "allow": allow}, &answer)
	return answer.Accepted, err
}

// ChatModel switches the model and effort the session's conversation asks next. named is a model as the server's
// models list them, provider/model, or a provider alone for the provider's own choice; an empty effort is the model's
// default.
func (c *Client) ChatModel(ctx context.Context, session protocol.SessionID, named, effort string) error {
	provider, model, _ := strings.Cut(named, "/")
	selection := map[string]any{"provider": provider}
	if model != "" {
		selection["model"] = model
	}
	if effort != "" {
		selection["effort"] = effort
	}
	return c.chatCall(ctx, session, "conversation/select_model", map[string]any{"selection": selection}, nil)
}

func (c *Client) chatCall(ctx context.Context, session protocol.SessionID, method string, params map[string]any, answer any) error {
	l, conversation, err := c.timelineOf(session)
	if err != nil {
		return err
	}
	if params == nil {
		params = map[string]any{}
	}
	params["conversation"] = conversation
	params["author"] = l.Author(harness.VoiceUser)
	return l.Call(ctx, method, params, answer)
}
