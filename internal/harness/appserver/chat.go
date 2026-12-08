package appserver

import (
	"context"
	"errors"

	"github.com/victorarias/attn/internal/effectrpc"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
)

// Chats is the part of the client that answers harness.Chat and harness.ServerChat for the chats on its servers.
type Chats struct{ c *Client }

// Chats answers for the chats on c's servers.
func (c *Client) Chats() Chats { return Chats{c: c} }

// Interrupt stops the run of the session's conversation as the person, as closing the session stops it as attn; what
// it said stays. The conversation's interrupted row names the stop by request, with the inputs it took back. attn's
// rings among them go back to the inbox, and attn's input waits for the person's next words or harness.StopHold.
func (ch Chats) Interrupt(ctx context.Context, session protocol.SessionID, request string) error {
	c := ch.c
	l, conversation, err := c.timelineOf(session)
	if err != nil {
		return err
	}
	l.b.stops.stop(session, c.host.Clock().Now())
	if err := c.interruptAsThePerson(ctx, l, session, conversation, request); err != nil {
		l.b.stops.resume(session)
		return err
	}
	return nil
}

func (c *Client) interruptAsThePerson(ctx context.Context, l *Link, session protocol.SessionID, conversation, request string) error {
	interrupted, err := l.interrupt(ctx, conversation, harness.VoiceUser, request)
	if err != nil {
		return err
	}
	for _, back := range l.b.stops.withdrew(session, interrupted) {
		c.host.Events().Settled(back.id, back.ring, false, nil, nil)
	}
	return nil
}

// Continue runs the session's conversation again from where its last run ended without an answer.
func (ch Chats) Continue(ctx context.Context, session protocol.SessionID) error {
	c := ch.c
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

// Approve answers the call of the session's conversation that waits for the person; accepted is false when
// another answer came first or the call no longer waits.
func (ch Chats) Approve(ctx context.Context, session protocol.SessionID, approval string, allow bool) (accepted bool, err error) {
	var answer struct {
		Accepted bool `json:"accepted"`
	}
	err = ch.c.chatCall(ctx, session, "approval/resolve", map[string]any{"approval": approval, "allow": allow}, &answer)
	return answer.Accepted, err
}

// Background moves what holds the run of the session's conversation to the background as the person: each call
// that holds it and can be moved goes on as a job, and the run goes on. It answers the calls that moved, each with its
// job, and the calls that stayed, each with the server's reason.
func (ch Chats) Background(ctx context.Context, session protocol.SessionID) (moved []protocol.ChatMovedCall, held []protocol.ChatHeldCall, err error) {
	var answer struct {
		Moved []protocol.ChatMovedCall `json:"moved"`
		Held  []protocol.ChatHeldCall  `json:"held"`
	}
	err = ch.c.chatCall(ctx, session, "conversation/background", nil, &answer)
	return answer.Moved, answer.Held, inServersWords(err)
}

// JobStop stops job of the session's conversation as the person, or with no job every job of the conversation
// while it is idle, which the interrupt of an idle conversation does: the conversation's interrupted row then names
// the stop by request. Unlike Interrupt it holds none of attn's input, since it stops no run the person watched. A stop
// the server refuses answers with the server's own words for the person.
func (ch Chats) JobStop(ctx context.Context, session protocol.SessionID, job, request string) error {
	c := ch.c
	if job != "" {
		return inServersWords(c.chatCall(ctx, session, "job/stop", map[string]any{"job": job}, nil))
	}
	l, conversation, err := c.timelineOf(session)
	if err != nil {
		return err
	}
	return inServersWords(c.interruptAsThePerson(ctx, l, session, conversation, request))
}

func inServersWords(err error) error {
	var refused *effectrpc.Error
	if errors.As(err, &refused) && refused.Tag != "" && refused.Message != "" {
		return errors.New(refused.Message)
	}
	return err
}

// Model switches the model and effort the session's conversation asks next: model as the catalog names it, listed
// or not, or empty to keep the model it runs, and an empty effort for the model's default. It answers the model it
// chose, as the catalog names it.
func (ch Chats) Model(ctx context.Context, session protocol.SessionID, model, effort string) (chosen string, err error) {
	c := ch.c
	l, conversation, err := c.timelineOf(session)
	if err != nil {
		return "", err
	}
	selection, err := l.selection(ctx, conversation, model)
	if err != nil {
		return "", err
	}
	selection.Effort = effort
	if selection.Model != "" {
		chosen = catalogID(selection.Provider, selection.Model)
	}
	return chosen, c.chatCall(ctx, session, "conversation/select_model", map[string]any{"selection": selection}, nil)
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
