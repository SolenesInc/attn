package appserver

import (
	"context"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
)

// ChatStop stops the run of the session's conversation as the person, as closing the session stops it as attn; what
// it said stays. It answers the person's own words that waited for the run, which the stop took back, oldest first;
// the conversation's interrupted row names the stop by request with the same inputs, on a server that records them.
// attn's rings among them go back to the inbox, and attn's input waits for the person's next words.
func (c *Client) ChatStop(ctx context.Context, session protocol.SessionID, request string) ([]string, error) {
	l, conversation, err := c.timelineOf(session)
	if err != nil {
		return nil, err
	}
	l.b.stops.stop(session)
	interrupted, err := l.interrupt(ctx, conversation, harness.VoiceUser, request)
	if err != nil {
		l.b.stops.resume(session)
		return nil, err
	}
	for _, back := range l.b.stops.withdrew(session, interrupted) {
		c.host.Events().Settled(back.id, back.ring, false, nil, nil)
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
	l, _, err := c.timelineOf(session)
	if err != nil {
		return err
	}
	if err := c.chatCall(ctx, session, "conversation/continue", nil, nil); err != nil {
		return err
	}
	l.b.stops.resume(session)
	return nil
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

// ChatModel switches the model and effort the session's conversation asks next: model as the catalog names it, listed
// or not, or empty to keep the model it runs, and an empty effort for the model's default. It answers the model it
// chose, as the catalog names it, and its provider.
func (c *Client) ChatModel(ctx context.Context, session protocol.SessionID, model, effort string) (chosen, provider string, err error) {
	l, conversation, err := c.timelineOf(session)
	if err != nil {
		return "", "", err
	}
	selection, err := l.selection(ctx, conversation, model)
	if err != nil {
		return "", "", err
	}
	selection.Effort = effort
	if selection.Model != "" {
		chosen = catalogID(selection.Provider, selection.Model)
	}
	return chosen, selection.Provider, c.chatCall(ctx, session, "conversation/select_model", map[string]any{"selection": selection}, nil)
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
