package stepclock

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"maps"
	"net"
	"os"
	"slices"
	"strings"
	"sync"
	"time"
)

const EnvSocket = "ATTN_STEP_CLOCK_SOCK"

// askSteps ends the greeting of a process that wants the steps so far. attn v0.18.0 and older do not ask, and panic on
// the answer.
const askSteps = " steps"

type Name string

type Timer interface {
	C() <-chan time.Time
	Reset(time.Duration) bool
	Stop() bool
}

type realTimer struct{ timer *time.Timer }

func (t realTimer) C() <-chan time.Time        { return t.timer.C }
func (t realTimer) Reset(d time.Duration) bool { return t.timer.Reset(d) }
func (t realTimer) Stop() bool                 { return t.timer.Stop() }

type step struct {
	At time.Time
	By time.Duration
}

type Clock struct {
	mu      sync.Mutex
	started time.Time
	// stands says that the clock stands still between its steps. Any other moves with the machine's.
	stands  bool
	now     time.Time
	steps   []step
	pending pending[*timer]
	holds   int
	idled   chan struct{}
	report  func(event string)
}

func New() *Clock {
	now := time.Now()
	return &Clock{started: now, now: now, pending: newPending[*timer](), idled: make(chan struct{})}
}

var process = sync.OnceValue(func() *Clock {
	socket := os.Getenv(EnvSocket)
	if socket == "" {
		return nil
	}
	c := New()
	c.serve(socket)
	return c
})

func Process() *Clock { return process() }

func NewTimer(name Name, d time.Duration) Timer { return Process().NewTimer(name, d) }

func AfterFunc(name Name, d time.Duration, f func()) Timer { return Process().AfterFunc(name, d, f) }

func (c *Clock) NewTimer(name Name, d time.Duration) Timer {
	if c == nil {
		return realTimer{time.NewTimer(d)}
	}
	return c.newTimer(name, nil, after(d))
}

// NewTimerAt ends at an instant of Wall.
func (c *Clock) NewTimerAt(name Name, at time.Time) Timer {
	if c == nil {
		return realTimer{time.NewTimer(time.Until(at))}
	}
	return c.newTimer(name, nil, c.instant(at))
}

func (c *Clock) AfterFunc(name Name, d time.Duration, f func()) Timer {
	if c == nil {
		return realTimer{time.AfterFunc(d, f)}
	}
	return c.newTimer(name, f, after(d))
}

// AfterFuncAt calls f at an instant of Wall.
func (c *Clock) AfterFuncAt(name Name, at time.Time, f func()) Timer {
	if c == nil {
		return realTimer{time.AfterFunc(time.Until(at), f)}
	}
	return c.newTimer(name, f, c.instant(at))
}

// WithTimeout is context.WithTimeout with its limit on the clock. Without a step clock it is context.WithTimeout.
func (c *Clock) WithTimeout(ctx context.Context, name Name, d time.Duration) (context.Context, context.CancelFunc) {
	if c == nil {
		return context.WithTimeout(ctx, d)
	}
	cancellable, cancel := context.WithCancelCause(ctx)
	limited := &steppedTimeout{Context: cancellable, deadline: time.Now().Add(d), done: make(chan struct{})}
	context.AfterFunc(cancellable, func() { close(limited.done) })
	limit := c.AfterFunc(name, d, func() { cancel(context.DeadlineExceeded) })
	return limited, func() {
		limit.Stop()
		cancel(context.Canceled)
	}
}

// steppedTimeout has its own Done channel, so a context made from it asks it for Err and reads DeadlineExceeded, as from
// a real deadline.
type steppedTimeout struct {
	context.Context
	deadline time.Time
	done     chan struct{}
}

func (c *steppedTimeout) Deadline() (time.Time, bool) { return c.deadline, true }
func (c *steppedTimeout) Done() <-chan struct{}       { return c.done }

func (c *steppedTimeout) Err() error {
	select {
	case <-c.done:
		if context.Cause(c.Context) == context.DeadlineExceeded {
			return context.DeadlineExceeded
		}
		return c.Context.Err()
	default:
		return nil
	}
}

func (c *Clock) Now() time.Time {
	if c == nil {
		return time.Now()
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.now
}

// Wall is real time moved by the steps so far. Stamps of events use it, so events within one step keep the order they
// happened in, across every process on the step clock.
func (c *Clock) Wall() time.Time {
	if c != nil && c.stands {
		return c.Now()
	}
	return time.Now().Add(c.Advanced())
}

// WallAt is what Wall read at the real time at. It dates what a process off the step clock stamped, such as a PTY host.
func (c *Clock) WallAt(at time.Time) time.Time {
	if c == nil {
		return at
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	wall := at
	if c.stands {
		wall = c.started
	}
	for _, s := range c.steps {
		if !s.At.After(at) {
			wall = wall.Add(s.By)
		}
	}
	return wall
}

func (c *Clock) Advanced() time.Duration {
	if c == nil {
		return 0
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.now.Sub(c.started)
}

// Receipt tells the test that the process has applied one thing the test sent it, tagged tag, so a test hold that waits
// on it can end. Without a step clock it does nothing.
func Receipt(tag string) { Process().Receipt(tag) }

// AppDropped tags the receipt a daemon sends once it has dropped the app connection that came from address.
func AppDropped(address string) string { return "app-dropped:" + address }

func (c *Clock) Receipt(tag string) {
	if c == nil || c.report == nil {
		return
	}
	c.report("receipt " + tag)
}

func (c *Clock) Hold() (release func()) {
	if c == nil {
		return func() {}
	}
	c.mu.Lock()
	c.holds++
	if c.holds == 1 {
		c.reportLocked("busy")
	}
	c.mu.Unlock()
	return func() {
		c.mu.Lock()
		defer c.mu.Unlock()
		c.holds--
		if c.holds == 0 {
			c.reportLocked("idle")
			close(c.idled)
			c.idled = make(chan struct{})
		}
	}
}

type contextHold struct {
	clock   *Clock
	release func()
}

type contextHoldKey struct{}

// HoldUnder holds the clock as Hold does, for work that runs under the context it returns. LetGo gives up that hold
// while the work waits for something outside the process.
func (c *Clock) HoldUnder(ctx context.Context) (held context.Context, release func()) {
	if c == nil {
		return ctx, func() {}
	}
	hold := &contextHold{clock: c, release: c.Hold()}
	return context.WithValue(ctx, contextHoldKey{}, hold), func() { hold.release() }
}

// LetGo releases the hold that ctx carries until resume is called. Without one it does nothing.
func LetGo(ctx context.Context) (resume func()) {
	hold, held := ctx.Value(contextHoldKey{}).(*contextHold)
	if !held {
		return func() {}
	}
	hold.release()
	return func() { hold.release = hold.clock.Hold() }
}

func (c *Clock) AwaitIdle(ctx context.Context) bool {
	for {
		c.mu.Lock()
		holds, idled := c.holds, c.idled
		c.mu.Unlock()
		if holds == 0 {
			return true
		}
		select {
		case <-idled:
		case <-ctx.Done():
			return false
		}
	}
}

type timer struct {
	clock    *Clock
	name     Name
	deadline time.Time
	channel  chan time.Time
	callback func()
}

type deadline func(now time.Time) time.Time

func after(d time.Duration) deadline { return func(now time.Time) time.Time { return now.Add(d) } }

func (c *Clock) instant(at time.Time) deadline {
	return func(time.Time) time.Time {
		if c.stands {
			return at
		}
		return at.Add(-time.Since(c.started))
	}
}

func (c *Clock) newTimer(name Name, f func(), due deadline) *timer {
	if name == "" || strings.ContainsAny(string(name), " \t\r\n") {
		panic(fmt.Sprintf("stepclock timer name %q is not one word", name))
	}
	t := &timer{clock: c, name: name, callback: f}
	if f == nil {
		t.channel = make(chan time.Time, 1)
	}
	t.arm(due)
	return t
}

func (t *timer) C() <-chan time.Time { return t.channel }

func (t *timer) Reset(d time.Duration) bool { return t.arm(after(d)) }

func (t *timer) arm(due deadline) bool {
	c := t.clock
	c.mu.Lock()
	active := t.stopLocked()
	t.deadline = due(c.now)
	d := t.deadline.Sub(c.now)
	if d > 0 {
		c.pending.arm(t, t.name, d)
		c.reportLocked("armed %p %s %s", t, t.name, d)
	} else if t.callback == nil {
		t.channel <- c.now
	}
	c.mu.Unlock()
	if d <= 0 && t.callback != nil {
		go t.callback()
	}
	return active
}

func (t *timer) Stop() bool {
	t.clock.mu.Lock()
	defer t.clock.mu.Unlock()
	return t.stopLocked()
}

func (t *timer) stopLocked() bool {
	active := t.clock.pending.disarm(t)
	if active {
		t.clock.reportLocked("disarmed %p", t)
	}
	select {
	case <-t.channel:
		active = true
	default:
	}
	return active
}

func (c *Clock) reportLocked(format string, args ...any) {
	if c.report != nil {
		c.report(fmt.Sprintf(format, args...))
	}
}

func (c *Clock) Advance(d time.Duration) {
	c.mu.Lock()
	c.pending.mark()
	c.now = c.now.Add(d)
	c.steps = append(c.steps, step{At: time.Now(), By: d})
	c.fireLocked(func(t *timer) bool { return !t.deadline.After(c.now) })
}

func (c *Clock) Fire(name Name) {
	c.mu.Lock()
	c.fireLocked(func(t *timer) bool { return t.name == name })
}

func (c *Clock) fireLocked(due func(*timer) bool) {
	var callbacks []func()
	for _, t := range c.pending.armed() {
		if !due(t) {
			continue
		}
		c.pending.disarm(t)
		c.reportLocked("disarmed %p", t)
		if t.callback != nil {
			callbacks = append(callbacks, t.callback)
		} else if t.deadline.After(c.now) {
			t.channel <- c.now
		} else {
			t.channel <- t.deadline
		}
	}
	c.mu.Unlock()
	var running sync.WaitGroup
	for _, f := range callbacks {
		running.Go(f)
	}
	running.Wait()
}

func (c *Clock) FireEach(ctx context.Context, name Name) {
	for c.pending.awaitArmed(ctx, &c.mu, name, 0) {
		c.Fire(name)
	}
}

func (c *Clock) AwaitTimer(ctx context.Context, name Name) ([]string, bool) {
	return c.pending.await(ctx, &c.mu, name)
}

func (c *Clock) AwaitArmed(ctx context.Context, name Name) bool {
	return c.pending.awaitArmed(ctx, &c.mu, name, 0)
}

func (c *Clock) AwaitDisarmed(ctx context.Context, name Name) bool {
	return c.pending.awaitDisarmed(ctx, &c.mu, name)
}

func (c *Clock) Armings() uint64 {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.pending.revision
}

func (c *Clock) AwaitArmedSince(ctx context.Context, name Name, armings uint64) bool {
	return c.pending.awaitArmed(ctx, &c.mu, name, armings)
}

type pending[K comparable] struct {
	timers   map[K]armedTimer
	revision uint64
	marked   uint64
	changed  chan struct{}
}

type armedTimer struct {
	name     Name
	duration time.Duration
	revision uint64
}

func newPending[K comparable]() pending[K] {
	return pending[K]{timers: make(map[K]armedTimer), changed: make(chan struct{})}
}

func (p *pending[K]) arm(key K, name Name, d time.Duration) {
	p.revision++
	p.timers[key] = armedTimer{name: name, duration: d, revision: p.revision}
	p.notify()
}

func (p *pending[K]) disarm(key K) bool {
	_, ok := p.timers[key]
	delete(p.timers, key)
	if ok {
		p.notify()
	}
	return ok
}

func (p *pending[K]) armed() []K {
	keys := make([]K, 0, len(p.timers))
	for key := range p.timers {
		keys = append(keys, key)
	}
	return keys
}

func (p *pending[K]) mark() { p.marked = p.revision }

func (p *pending[K]) notify() {
	close(p.changed)
	p.changed = make(chan struct{})
}

func (p *pending[K]) await(ctx context.Context, mu *sync.Mutex, name Name) ([]string, bool) {
	for {
		mu.Lock()
		var seen []string
		for _, t := range p.timers {
			if t.name == name && t.revision > p.marked {
				p.mark()
				mu.Unlock()
				return nil, true
			}
			seen = append(seen, fmt.Sprintf("%s %s", t.name, t.duration))
		}
		changed := p.changed
		mu.Unlock()
		select {
		case <-changed:
		case <-ctx.Done():
			slices.Sort(seen)
			return seen, false
		}
	}
}

func (p *pending[K]) awaitArmed(ctx context.Context, mu *sync.Mutex, name Name, after uint64) bool {
	for {
		mu.Lock()
		for _, t := range p.timers {
			if t.name == name && t.revision > after {
				mu.Unlock()
				return true
			}
		}
		changed := p.changed
		mu.Unlock()
		select {
		case <-changed:
		case <-ctx.Done():
			return false
		}
	}
}

func (p *pending[K]) awaitDisarmed(ctx context.Context, mu *sync.Mutex, name Name) bool {
	for {
		mu.Lock()
		armed := slices.ContainsFunc(slices.Collect(maps.Values(p.timers)), func(t armedTimer) bool { return t.name == name })
		changed := p.changed
		mu.Unlock()
		if !armed {
			return true
		}
		select {
		case <-changed:
		case <-ctx.Done():
			return false
		}
	}
}

func (c *Clock) serve(socket string) {
	conn, err := net.Dial("unix", socket)
	if err != nil {
		panic(fmt.Sprintf("stepclock connect %s: %v", socket, err))
	}
	var writing sync.Mutex
	send := func(line string) {
		writing.Lock()
		defer writing.Unlock()
		if _, err := fmt.Fprintln(conn, line); err != nil {
			panic(fmt.Sprintf("stepclock send %q: %v", line, err))
		}
	}
	send(fmt.Sprintf("ready %d%s", os.Getpid(), askSteps))
	reader := bufio.NewReader(conn)
	line, err := reader.ReadString('\n')
	if err != nil {
		panic(fmt.Sprintf("stepclock read the steps so far: %v", err))
	}
	steps, greeted := strings.CutPrefix(strings.TrimSpace(line), "stepped ")
	if stands, ok := strings.CutPrefix(strings.TrimSpace(line), "stands "); ok {
		from, rest, _ := strings.Cut(stands, " ")
		at, err := time.Parse(time.RFC3339Nano, from)
		steps, greeted = rest, err == nil
		c.stands, c.started, c.now = true, at, at
	}
	if err := json.Unmarshal([]byte(steps), &c.steps); !greeted || err != nil {
		panic(fmt.Sprintf("stepclock invalid greeting %q", strings.TrimSpace(line)))
	}
	for _, s := range c.steps {
		c.now = c.now.Add(s.By)
	}
	c.report = send
	go func() {
		for {
			line, err := reader.ReadString('\n')
			if err != nil {
				panic(fmt.Sprintf("stepclock read: %v", err))
			}
			command, value, _ := strings.Cut(strings.TrimSpace(line), " ")
			if command == "now" && value == "" {
				send("now " + c.Now().Format(time.RFC3339Nano))
				continue
			}
			if command == "fire" && value != "" {
				c.Fire(Name(value))
				send("fired " + value)
				continue
			}
			d, err := time.ParseDuration(value)
			if command != "advance" || err != nil || d < 0 {
				panic(fmt.Sprintf("stepclock invalid command %q", strings.TrimSpace(line)))
			}
			go func() {
				c.Advance(d)
				send("advanced " + d.String())
			}()
		}
	}()
}
