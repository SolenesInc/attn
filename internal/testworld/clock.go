package testworld

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/claudemod"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/stepclock"
)

func listenForClock(t testing.TB, dir string) *stepclock.Hub {
	t.Helper()
	hub, err := stepclock.Listen(filepath.Join(dir, "clock.sock"))
	if err != nil {
		t.Fatalf("listen for stepped clock: %v", err)
	}
	t.Cleanup(func() {
		if held := hub.Held(); len(held) > 0 {
			t.Errorf("the stepped clock was still held when the test ended: %v", held)
		}
		hub.Close()
	})
	return hub
}

// EndEachSessionCostWindow ends each session cost window as soon as the daemon opens it, until the test ends. A stepped
// clock never lets the window pass on its own, and only the throttle's own tests wait on it.
func EndEachSessionCostWindow(t testing.TB, clock interface {
	FireEach(context.Context, stepclock.Name)
}) (stop func()) {
	ctx, cancel := context.WithCancel(context.Background())
	done := make(chan struct{})
	go func() {
		defer close(done)
		clock.FireEach(ctx, sessionmonitor.CostFactTimer)
	}()
	stop = func() {
		cancel()
		<-done
	}
	t.Cleanup(stop)
	return stop
}

// KeepSessionCostWindows leaves the session cost windows open until the test's own clock steps end them.
func (s *Stack) KeepSessionCostWindows() { s.costWindowsKept() }

// Advance moves the stepped clock of the daemon and every process it started.
func (s *Stack) Advance(d time.Duration) {
	s.T.Helper()
	advanceHub(s.T, s.clock, d)
}

// DaemonClock is the stack's stepped clock, shaped as a stepclock.Clock whose time is the daemon's.
type DaemonClock struct {
	*stepclock.Hub
	stack *Stack
}

func (s *Stack) Clock() DaemonClock { return DaemonClock{Hub: s.clock, stack: s} }

func (c DaemonClock) Advance(d time.Duration) { c.stack.Advance(d) }

func (c DaemonClock) Fire(name stepclock.Name) { c.stack.FirePending(name) }

func (c DaemonClock) Now() time.Time { return c.stack.Now() }

func (c DaemonClock) AwaitIdle(ctx context.Context) bool {
	_, idle := c.Hub.AwaitIdle(ctx)
	return idle
}

// Now is the daemon's clock reading: the time it started, moved by every Advance since.
func (s *Stack) Now() time.Time {
	s.T.Helper()
	if s.daemon == nil {
		s.T.Fatal("Now: the stack's daemon is not running")
	}
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	now, err := s.clock.Now(ctx, s.daemon.Pid)
	if err != nil {
		s.T.Fatalf("Now: %v within %s", err, fakeagent.HangGuard)
	}
	return now
}

// AwaitJobsSettled waits until the job runners of the daemon and every process it started have no work in hand, such as
// a cron run that the last Advance made due.
func (s *Stack) AwaitJobsSettled() {
	s.T.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	if busy, ok := s.clock.AwaitIdle(ctx); !ok {
		s.T.Fatalf("AwaitJobsSettled: still busy after %s: %v", fakeagent.HangGuard, busy)
	}
}

// readTranscripts fires every pending transcript poll of the daemon without moving the clock and returns when their
// callbacks return. A poll another fire already took reads later, so tests assert what the read shows, not that it
// finished.
func (s *Stack) readTranscripts() {
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	if err := s.clock.Fire(ctx, sessionmonitor.TranscriptPoll); err != nil {
		s.T.Errorf("read transcripts: %v within %s", err, fakeagent.HangGuard)
	}
}

// AwaitTimer waits until the daemon or a process it started has a timer named name pending, armed after the last Advance or AwaitTimer.
func (s *Stack) AwaitTimer(name stepclock.Name) {
	s.T.Helper()
	awaitHubTimer(s.T, s.clock, name)
}

// LaunchClaudesPolling makes Launched return a Claude that runs attn's mod only once the daemon holds a poll opened
// after that Claude launched. The daemon hands a Claude input only through its connected mod and refuses the user's
// words before that, while the session already shows idle. clock is the stepped clock the daemon arms its timers on.
func (w *World) LaunchClaudesPolling(clock interface {
	Armings() uint64
	AwaitArmedSince(context.Context, stepclock.Name, uint64) bool
}) {
	if w.kit == nil {
		return
	}
	w.kit.OnModLaunch(func() func() {
		launched := clock.Armings()
		return func() {
			w.T.Helper()
			ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
			defer cancel()
			if !clock.AwaitArmedSince(ctx, claudemod.PollHoldTimer, launched) {
				w.T.Fatalf("a Claude launched with attn's mod opened no poll within %s", fakeagent.HangGuard)
			}
		}
	})
}

// AwaitArmed waits until the daemon or a process it started has a timer named name armed now, however long ago it was
// armed. It neither waits for nor moves the AwaitTimer mark.
func (s *Stack) AwaitArmed(name stepclock.Name) {
	s.T.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	if !s.clock.AwaitArmed(ctx, name) {
		s.T.Fatalf("AwaitArmed(%s): no such timer armed within %s", name, fakeagent.HangGuard)
	}
}

// FirePending fires the timers named name that are armed now, without moving the clock.
func (s *Stack) FirePending(name stepclock.Name) {
	s.T.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	if err := s.clock.Fire(ctx, name); err != nil {
		s.T.Fatalf("fire %s: %v within %s", name, err, fakeagent.HangGuard)
	}
}

func (s *Stack) FireTimers(name stepclock.Name) (stop func()) {
	ctx, cancel := context.WithCancel(context.Background())
	done := make(chan struct{})
	go func() {
		defer close(done)
		for {
			if _, ok := s.clock.AwaitTimer(ctx, name); !ok {
				return
			}
			if err := s.clock.Fire(ctx, name); err != nil {
				return
			}
		}
	}()
	stop = sync.OnceFunc(func() {
		cancel()
		<-done
	})
	s.T.Cleanup(stop)
	return stop
}

// CloseWatchWindows closes each of the daemon's folder-watch windows as soon as it opens, until stop is called.
// Every window it closes moves the whole stepped clock, so keep it to the wait for a watched change.
func (s *Stack) CloseWatchWindows() (stop func()) {
	ctx, cancel := context.WithCancel(context.Background())
	done := make(chan struct{})
	go func() {
		defer close(done)
		for {
			if _, ok := s.clock.AwaitTimer(ctx, notebook.WatchDebounceTimer); !ok {
				return
			}
			guard, cancelGuard := context.WithTimeout(ctx, fakeagent.HangGuard)
			err := s.clock.Advance(guard, notebook.WatchDebounce)
			cancelGuard()
			if err != nil {
				return
			}
		}
	}()
	return func() {
		cancel()
		<-done
	}
}

// ChildClock is the stepped clock of the processes a test starts itself, such as PTY workers.
// The test process keeps real time.
type ChildClock struct {
	t   testing.TB
	hub *stepclock.Hub
}

func StepChildren(t *testing.T) *ChildClock {
	t.Helper()
	dir, err := os.MkdirTemp("/tmp", "attn-clock-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(dir) })
	hub := listenForClock(t, dir)
	key, value, _ := strings.Cut(hub.Env(), "=")
	t.Setenv(key, value)
	return &ChildClock{t: t, hub: hub}
}

func (c *ChildClock) Advance(d time.Duration) {
	c.t.Helper()
	advanceHub(c.t, c.hub, d)
}

func (c *ChildClock) AwaitTimer(name stepclock.Name) {
	c.t.Helper()
	awaitHubTimer(c.t, c.hub, name)
}

func advanceHub(t testing.TB, hub *stepclock.Hub, d time.Duration) {
	t.Helper()
	if d < 0 {
		t.Fatalf("Advance duration %s is negative", d)
	}
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	if err := hub.Advance(ctx, d); err != nil {
		t.Fatalf("Advance(%s): %v within %s", d, err, fakeagent.HangGuard)
	}
}

func awaitHubTimer(t testing.TB, hub *stepclock.Hub, name stepclock.Name) {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	if pending, ok := hub.AwaitTimer(ctx, name); !ok {
		t.Fatalf("AwaitTimer(%s): no such timer armed within %s; timers pending: %v", name, fakeagent.HangGuard, pending)
	}
}
