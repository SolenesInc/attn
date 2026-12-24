package daemon

import (
	"context"
	"sync"
	"sync/atomic"

	"github.com/victorarias/attn/internal/bridge"
)

type bridgeSession struct {
	life            *lifetime
	conn            *bridge.Conn
	host            string
	parent          context.Context
	ctx             context.Context
	cancel          context.CancelFunc
	stopParentWatch func() bool

	mu        sync.Mutex
	closed    bool
	wg        sync.WaitGroup
	recovered atomic.Bool
}

func newBridgeSession(life *lifetime, parent context.Context, conn *bridge.Conn, host string) *bridgeSession {
	ctx, cancel := context.WithCancel(conn.Context())
	stopParentWatch := func() bool { return false }
	if parent.Err() != nil {
		cancel()
	} else if ctx.Err() == nil {
		stopParentWatch = context.AfterFunc(parent, cancel)
		context.AfterFunc(ctx, func() { stopParentWatch() })
	}
	return &bridgeSession{
		life:            life,
		conn:            conn,
		host:            host,
		parent:          parent,
		ctx:             ctx,
		cancel:          cancel,
		stopParentWatch: stopParentWatch,
	}
}

func (s *bridgeSession) Context() context.Context { return s.ctx }

func (s *bridgeSession) Conn() *bridge.Conn { return s.conn }

func (s *bridgeSession) Host() string {
	if s == nil {
		return ""
	}
	return s.host
}

func (s *bridgeSession) Active() bool {
	return s != nil && s.ctx.Err() == nil && s.parent.Err() == nil
}

func (s *bridgeSession) MarkRecovered() {
	if s != nil {
		s.recovered.Store(true)
	}
}

func (s *bridgeSession) Recovered() bool {
	return s != nil && s.recovered.Load()
}

func (s *bridgeSession) Cancel() {
	if s == nil {
		return
	}
	s.mu.Lock()
	s.closed = true
	s.mu.Unlock()
	s.stopParentWatch()
	s.cancel()
}

func (s *bridgeSession) Close() {
	if s == nil {
		return
	}
	s.Cancel()
	_ = s.conn.Close()
	s.wg.Wait()
}

func (s *bridgeSession) Start(name string, fn func(context.Context)) bool {
	s.mu.Lock()
	if s.closed || s.ctx.Err() != nil || s.parent.Err() != nil {
		s.mu.Unlock()
		return false
	}
	s.wg.Add(1)
	s.mu.Unlock()
	if !s.life.Go(name, func() {
		defer s.wg.Done()
		fn(s.ctx)
	}) {
		s.wg.Done()
		return false
	}
	return true
}

func (s *bridgeSession) Serve(name string, fn func(context.Context)) (admitted, stopping bool) {
	if s == nil {
		return false, false
	}
	s.mu.Lock()
	if s.closed || s.ctx.Err() != nil || s.parent.Err() != nil {
		s.mu.Unlock()
		return false, s.life.Ended()
	}
	s.mu.Unlock()
	if !s.life.Go(name, func() { fn(s.ctx) }) {
		return false, true
	}
	return true, false
}

func rejectBridgeChannel(incoming bridge.NewChannel, stopping bool) {
	if stopping {
		_ = incoming.Reject(bridge.ResourceShortage, "daemon is stopping")
		return
	}
	_ = incoming.Reject(bridge.ConnectionFailed, "bridge session ended")
}

type bridgeSessionSlot struct {
	session atomic.Pointer[bridgeSession]
}

func (s *bridgeSessionSlot) Set(session *bridgeSession) {
	s.session.Store(session)
}

func (s *bridgeSessionSlot) Get() *bridgeSession {
	if s == nil {
		return nil
	}
	return s.session.Load()
}
