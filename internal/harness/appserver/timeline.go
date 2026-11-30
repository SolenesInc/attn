package appserver

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"sync"

	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/effectrpc"
	"github.com/victorarias/attn/internal/protocol"
)

var errNoTimeline = errors.New("its harness keeps no timeline attn can watch")

var errSessionClosed = errors.New("the session closed")

type timeline struct {
	c            *Client
	l            *Link
	session      protocol.SessionID
	conversation string

	mu      sync.Mutex
	pending []timelineChunk
	arrived chan struct{}
	ack     func()
}

type timelineChunk struct {
	items json.RawMessage
	fresh bool
	ack   func()
	err   error
}

// Timeline is the session's timeline as a courier carries it: each chunk of the server's timeline/watch, its
// TimelineItem array as the server sent it. A chunk is acknowledged to the server when the courier asks for the next,
// so a courier over its send-ahead budget leaves the server to fold what follows into one change. The first chunk of
// each server watch is fresh; the source watches again when the server's connection closes, and ends with ctx.
func (c *Client) Timeline(ctx context.Context, session protocol.SessionID) (courier.Source, error) {
	l, conversation, err := c.timelineOf(session)
	if err != nil {
		return nil, err
	}
	t := &timeline{c: c, l: l, session: session, conversation: conversation, arrived: make(chan struct{}, 1)}
	c.timelineMu.Lock()
	if c.timelines == nil {
		c.timelines = make(map[*timeline]struct{})
	}
	c.timelines[t] = struct{}{}
	c.timelineMu.Unlock()
	if !c.host.Life().Go("timeline", func() { t.watch(ctx) }) {
		t.forget()
		return nil, errors.New("attn is stopping")
	}
	return t.next, nil
}

// ChatRows answers the server's timeline/rows for the session's conversation, as the server sent it.
func (c *Client) ChatRows(ctx context.Context, session protocol.SessionID, from, to, limit *int, work *string) (json.RawMessage, error) {
	l, conversation, err := c.timelineOf(session)
	if err != nil {
		return nil, err
	}
	params := map[string]any{"conversation": conversation}
	for key, value := range map[string]*int{"from": from, "to": to, "limit": limit} {
		if value != nil {
			params[key] = *value
		}
	}
	if work != nil {
		params["work"] = *work
	}
	var answer json.RawMessage
	err = l.Call(ctx, "timeline/rows", params, &answer)
	return answer, err
}

func (c *Client) timelineOf(session protocol.SessionID) (*Link, string, error) {
	l := c.serverHolding(session)
	if l == nil || !l.Can(AbilityTimeline) {
		return nil, "", fmt.Errorf("session %s has no chat: %w", session, errNoTimeline)
	}
	conversation := c.host.Sessions().Conversation(session)
	if conversation == "" {
		return nil, "", fmt.Errorf("session %s has no conversation yet", session)
	}
	return l, conversation, nil
}

func (c *Client) endTimelines(session protocol.SessionID) {
	c.timelineMu.Lock()
	defer c.timelineMu.Unlock()
	for t := range c.timelines {
		if t.session == session {
			t.put(timelineChunk{err: errSessionClosed})
		}
	}
}

func (t *timeline) forget() {
	t.c.timelineMu.Lock()
	delete(t.c.timelines, t)
	t.c.timelineMu.Unlock()
}

func (t *timeline) next(ctx context.Context) (json.RawMessage, bool, error) {
	if t.ack != nil {
		t.ack()
		t.ack = nil
	}
	for {
		t.mu.Lock()
		if len(t.pending) > 0 {
			chunk := t.pending[0]
			t.pending = t.pending[1:]
			t.mu.Unlock()
			t.ack = chunk.ack
			return chunk.items, chunk.fresh, chunk.err
		}
		t.mu.Unlock()
		select {
		case <-t.arrived:
		case <-ctx.Done():
			return nil, false, ctx.Err()
		}
	}
}

func (t *timeline) put(chunk timelineChunk) {
	t.mu.Lock()
	if chunk.fresh {
		t.pending = nil
	}
	t.pending = append(t.pending, chunk)
	t.mu.Unlock()
	select {
	case t.arrived <- struct{}{}:
	default:
	}
}

func (t *timeline) watch(ctx context.Context) {
	defer t.forget()
	for {
		err := t.watchOnce(ctx)
		if ctx.Err() != nil {
			return
		}
		if !errors.Is(err, effectrpc.ErrClosed) {
			t.put(timelineChunk{err: fmt.Errorf("the chat's timeline ended: %w", err)})
			return
		}
	}
}

func (t *timeline) watchOnce(ctx context.Context) error {
	p, err := t.l.connection()
	if err != nil {
		return err
	}
	client, release, err := p.borrow(ctx, t.l, true)
	if err != nil {
		return err
	}
	defer release()
	fresh := true
	return client.Watch(ctx, "timeline/watch", map[string]any{"conversation": t.conversation}, func(items json.RawMessage, ack func()) {
		t.put(timelineChunk{items: items, fresh: fresh, ack: ack})
		fresh = false
	})
}
