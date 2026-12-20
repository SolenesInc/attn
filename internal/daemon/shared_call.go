package daemon

import (
	"context"
	"sync"

	"github.com/victorarias/attn/internal/pausepoint"
)

type sharedCall[V any] struct {
	ctx     context.Context
	cancel  context.CancelFunc
	done    chan struct{}
	waiters int
	value   V
	err     error
}

type sharedCalls[K comparable, V any] struct {
	mu       sync.Mutex
	name     string
	life     *lifetime
	detached bool
	active   map[K]*sharedCall[V]
}

func newSharedCalls[K comparable, V any](life *lifetime, name string) *sharedCalls[K, V] {
	return &sharedCalls[K, V]{name: name, life: life, active: make(map[K]*sharedCall[V])}
}

func newDetachedSharedCalls[K comparable, V any](life *lifetime, name string) *sharedCalls[K, V] {
	calls := newSharedCalls[K, V](life, name)
	calls.detached = true
	return calls
}

func (s *sharedCalls[K, V]) Do(ctx context.Context, key K, run func(context.Context) (V, error)) (V, error) {
	s.mu.Lock()
	call, ok := s.active[key]
	if ok {
		call.waiters++
		s.mu.Unlock()
		pausepoint.At(pausepoint.SharedCallJoined + ":" + s.name)
	} else {
		callCtx, cancel := context.WithCancel(context.Background())
		call = &sharedCall[V]{ctx: callCtx, cancel: cancel, done: make(chan struct{}), waiters: 1}
		s.active[key] = call
		s.mu.Unlock()
		if !s.life.Go(s.name, func() { s.run(key, call, run) }) {
			s.run(key, call, func(context.Context) (V, error) {
				var zero V
				return zero, errDaemonStopping
			})
		}
	}

	select {
	case <-call.done:
		return call.value, call.err
	case <-ctx.Done():
		s.leave(key, call)
		var zero V
		return zero, context.Cause(ctx)
	}
}

func (s *sharedCalls[K, V]) run(key K, call *sharedCall[V], run func(context.Context) (V, error)) {
	call.value, call.err = run(call.ctx)
	s.mu.Lock()
	if s.active[key] == call {
		delete(s.active, key)
	}
	close(call.done)
	s.mu.Unlock()
	call.cancel()
}

func (s *sharedCalls[K, V]) leave(key K, call *sharedCall[V]) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.active[key] != call {
		return
	}
	call.waiters--
	if call.waiters == 0 && !s.detached {
		delete(s.active, key)
		call.cancel()
	}
}
