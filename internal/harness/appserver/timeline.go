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
	ctx          context.Context

	mu      sync.Mutex
	pending []timelineChunk
	closed  error
	done    chan struct{}
	arrived chan struct{}
	ack     func()
}

type timelineChunk struct {
	items json.RawMessage
	fresh bool
	ack   func()
	ended *timelineEnd
}

type timelineEnd struct {
	client    *effectrpc.Client
	delivered bool
	err       error
}

// Timeline is the session's timeline as a courier carries it: each chunk of the server's timeline/watch, its
// TimelineItem array as the server sent it. A chunk is acknowledged to the server when the courier asks for the next,
// so a courier over its send-ahead budget leaves the server to fold what follows into one change. The first chunk of
// each server watch is fresh. When a watch ends, the courier's next ask watches again: after the server's connection
// closed, once attn holds a newer one; after the server ended the watch, only if it sent something.
func (c *Client) Timeline(ctx context.Context, session protocol.SessionID) (courier.Source, error) {
	l, conversation, err := c.timelineOf(session)
	if err != nil {
		return nil, err
	}
	t := &timeline{c: c, l: l, session: session, conversation: conversation, ctx: ctx, done: make(chan struct{}), arrived: make(chan struct{}, 1)}
	c.timelineMu.Lock()
	if c.timelines == nil {
		c.timelines = make(map[*timeline]struct{})
	}
	c.timelines[t] = struct{}{}
	c.timelineMu.Unlock()
	context.AfterFunc(ctx, t.forget)
	if err := t.start(); err != nil {
		t.forget()
		return nil, err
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

// NoChat is the answer for a session with no chat attn can watch.
func NoChat(session protocol.SessionID) error {
	return fmt.Errorf("session %s has no chat: %w", session, errNoTimeline)
}

func (c *Client) timelineOf(session protocol.SessionID) (*Link, string, error) {
	l := c.serverHolding(session)
	if l == nil || !l.Can(AbilityTimeline) {
		return nil, "", NoChat(session)
	}
	conversation := c.host.Sessions().Conversation(session)
	if conversation == "" {
		return nil, "", fmt.Errorf("session %s has no conversation yet", session)
	}
	return l, conversation, nil
}

func (c *Client) endTimelines(session protocol.SessionID, reason error) {
	c.timelineMu.Lock()
	defer c.timelineMu.Unlock()
	for t := range c.timelines {
		if t.session == session {
			t.close(reason)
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
		chunk, err := t.take(ctx)
		if err != nil {
			return nil, false, err
		}
		if chunk.ended == nil {
			t.ack = chunk.ack
			return chunk.items, chunk.fresh, nil
		}
		if err := t.again(ctx, *chunk.ended); err != nil {
			return nil, false, err
		}
	}
}

func (t *timeline) again(ctx context.Context, end timelineEnd) error {
	switch {
	case errors.Is(end.err, effectrpc.ErrClosed):
		p, err := t.l.connection()
		if err != nil {
			return err
		}
		if err := p.heldAfter(ctx, end.client, t.done); err != nil {
			return err
		}
		if err := t.closedReason(); err != nil {
			return err
		}
	case end.err != nil:
		return fmt.Errorf("the chat's timeline ended: %w", end.err)
	case !end.delivered:
		return errors.New("the chat's timeline ended as soon as it was watched")
	}
	return t.start()
}

func (t *timeline) take(ctx context.Context) (timelineChunk, error) {
	for {
		t.mu.Lock()
		if t.closed != nil {
			err := t.closed
			t.mu.Unlock()
			return timelineChunk{}, err
		}
		if len(t.pending) > 0 {
			chunk := t.pending[0]
			t.pending = t.pending[1:]
			t.mu.Unlock()
			return chunk, nil
		}
		t.mu.Unlock()
		select {
		case <-t.arrived:
		case <-ctx.Done():
			return timelineChunk{}, ctx.Err()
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
	t.signal()
}

func (t *timeline) close(err error) {
	t.mu.Lock()
	if t.closed == nil {
		t.closed = err
		close(t.done)
	}
	t.mu.Unlock()
	t.signal()
}

func (t *timeline) closedReason() error {
	t.mu.Lock()
	defer t.mu.Unlock()
	return t.closed
}

func (t *timeline) signal() {
	select {
	case t.arrived <- struct{}{}:
	default:
	}
}

func (t *timeline) start() error {
	if !t.c.host.Life().Go("timeline", func() { t.watch(t.ctx) }) {
		return errors.New("attn is stopping")
	}
	return nil
}

func (t *timeline) watch(ctx context.Context) {
	end := t.watchOnce(ctx)
	if ctx.Err() == nil {
		t.put(timelineChunk{ended: &end})
	}
}

func (t *timeline) watchOnce(ctx context.Context) timelineEnd {
	p, err := t.l.connection()
	if err != nil {
		return timelineEnd{err: err}
	}
	client, release, err := p.borrow(ctx, t.l, true)
	if err != nil {
		return timelineEnd{err: err}
	}
	defer release()
	fresh, delivered := true, false
	err = client.Watch(ctx, "timeline/watch", map[string]any{"conversation": t.conversation}, func(items json.RawMessage, ack func()) {
		t.put(timelineChunk{items: items, fresh: fresh, ack: ack})
		fresh, delivered = false, true
	})
	return timelineEnd{client: client, delivered: delivered, err: err}
}
