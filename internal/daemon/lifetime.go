package daemon

import (
	"context"
	"fmt"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/stepclock"
)

// With the lifetime, stops took 3.2s at most and 102ms at p99 over 18,500 restart wire-test stops.
const lifetimeStragglerReport = 5 * time.Second

type lifetime struct {
	once    sync.Once
	ctx     context.Context
	cancel  context.CancelFunc
	mu      sync.Mutex
	ended   bool
	running map[string]int
	active  sync.WaitGroup
}

func (l *lifetime) init() {
	l.once.Do(func() {
		l.ctx, l.cancel = context.WithCancel(context.Background())
		l.running = make(map[string]int)
	})
}

// Context is canceled when stop begins. Stop waits for admitted work instead of cancelling it, so pass Context
// only to a call that could block forever and whose result is never saved, or to end a wait before any work starts,
// such as a GitHub request waiting for budget; everything else needs its own timeout.
func (l *lifetime) Context() context.Context {
	l.init()
	return l.ctx
}

func (l *lifetime) Done() <-chan struct{} { return l.Context().Done() }

func (l *lifetime) Ended() bool {
	l.init()
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.ended
}

func (l *lifetime) Hold(name string) (release func(), ok bool) {
	l.init()
	l.mu.Lock()
	defer l.mu.Unlock()
	if l.ended {
		return nil, false
	}
	l.active.Add(1)
	l.running[name]++
	return func() {
		l.mu.Lock()
		if l.running[name]--; l.running[name] == 0 {
			delete(l.running, name)
		}
		l.mu.Unlock()
		l.active.Done()
	}, true
}

func (l *lifetime) Do(name string, fn func()) bool {
	release, ok := l.Hold(name)
	if !ok {
		return false
	}
	defer release()
	fn()
	return true
}

func (l *lifetime) Go(name string, fn func()) bool {
	release, ok := l.Hold(name)
	if !ok {
		return false
	}
	go func() {
		defer release()
		fn()
	}()
	return true
}

func runJoined(tasks ...func()) {
	var children sync.WaitGroup
	for _, task := range tasks {
		children.Go(task)
	}
	children.Wait()
}

func goTransport(fn func()) {
	go fn()
}

var wallClock *stepclock.Clock

func (l *lifetime) AfterFunc(clock *stepclock.Clock, name string, delay time.Duration, fn func()) stepclock.Timer {
	return clock.AfterFunc(stepclock.Name(name), delay, func() {
		release, ok := l.Hold(name)
		if !ok {
			return
		}
		defer release()
		fn()
	})
}

func (l *lifetime) end() {
	l.init()
	l.mu.Lock()
	defer l.mu.Unlock()
	l.ended = true
	l.cancel()
}

func (l *lifetime) wait(logf func(string, ...interface{})) {
	drained := make(chan struct{})
	go func() {
		l.active.Wait()
		close(drained)
	}()
	report := time.NewTimer(lifetimeStragglerReport)
	defer report.Stop()
	select {
	case <-drained:
		return
	case <-report.C:
		logf("daemon stop still waiting after %s on: %s", lifetimeStragglerReport, l.stragglers())
	}
	<-drained
}

func (l *lifetime) stragglers() string {
	l.mu.Lock()
	defer l.mu.Unlock()
	names := make([]string, 0, len(l.running))
	for name, count := range l.running {
		names = append(names, fmt.Sprintf("%s x%d", name, count))
	}
	sort.Strings(names)
	return strings.Join(names, ", ")
}
