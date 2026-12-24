package daemon

import (
	"maps"
	"slices"
	"sync"
)

type phoneWatches struct {
	mu      sync.Mutex
	open    map[string]struct{}
	changed map[string]struct{}
	pending chan struct{}
}

func newPhoneWatches() *phoneWatches {
	return &phoneWatches{open: map[string]struct{}{}, changed: map[string]struct{}{}, pending: make(chan struct{}, 1)}
}

func (w *phoneWatches) hold(id string) {
	w.mu.Lock()
	defer w.mu.Unlock()
	w.open[id] = struct{}{}
}

func (w *phoneWatches) release(id string) {
	w.mu.Lock()
	defer w.mu.Unlock()
	delete(w.open, id)
	delete(w.changed, id)
}

func (w *phoneWatches) noteChanged(id string) {
	w.mu.Lock()
	defer w.mu.Unlock()
	if _, open := w.open[id]; !open {
		return
	}
	w.changed[id] = struct{}{}
	select {
	case w.pending <- struct{}{}:
	default:
	}
}

func (w *phoneWatches) noteEveryChanged() {
	w.mu.Lock()
	open := slices.Collect(maps.Keys(w.open))
	w.mu.Unlock()
	for _, id := range open {
		w.noteChanged(id)
	}
}

func (w *phoneWatches) takeChanged() []string {
	w.mu.Lock()
	defer w.mu.Unlock()
	ids := slices.Sorted(maps.Keys(w.changed))
	clear(w.changed)
	return ids
}

func (g *homeGatewayConns) noteChanged(watches func(*homeGatewayConn) *phoneWatches, id string) {
	g.mu.Lock()
	defer g.mu.Unlock()
	for conn := range g.conns {
		watches(conn).noteChanged(id)
	}
}

func artifactWatches(conn *homeGatewayConn) *phoneWatches { return conn.artifacts }

func surfaceWatches(conn *homeGatewayConn) *phoneWatches { return conn.surfaces }
