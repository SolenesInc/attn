package stepclock

import (
	"bufio"
	"context"
	"fmt"
	"net"
	"os"
	"slices"
	"strings"
	"sync"
	"time"
)

const EnvSocket = "ATTN_STEP_CLOCK_SOCK"

// Name identifies the operation a timer belongs to, so a test can wait for that timer and no other.
// It is one word: the line protocol splits on spaces.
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

// A nil *Clock reads real time.
type Clock struct {
	mu      sync.Mutex
	started time.Time
	now     time.Time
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

// Process is the clock ATTN_STEP_CLOCK_SOCK selects: stepped by the hub listening there, or real time when unset.
func Process() *Clock { return process() }

func NewTimer(name Name, d time.Duration) Timer { return Process().NewTimer(name, d) }

func AfterFunc(name Name, d time.Duration, f func()) Timer { return Process().AfterFunc(name, d, f) }

func (c *Clock) NewTimer(name Name, d time.Duration) Timer {
	if c == nil {
		return realTimer{time.NewTimer(d)}
	}
	return c.newTimer(name, nil, after(d))
}

// NewTimerAt fires at an instant. Arming NewTimer with at.Sub(Now()) reads the clock twice, so a step between the reads moves the deadline.
func (c *Clock) NewTimerAt(name Name, at time.Time) Timer {
	if c == nil {
		return realTimer{time.NewTimer(time.Until(at))}
	}
	return c.newTimer(name, nil, instant(at))
}

func (c *Clock) AfterFunc(name Name, d time.Duration, f func()) Timer {
	if c == nil {
		return realTimer{time.AfterFunc(d, f)}
	}
	return c.newTimer(name, f, after(d))
}

func (c *Clock) AfterFuncAt(name Name, at time.Time, f func()) Timer {
	if c == nil {
		return realTimer{time.AfterFunc(time.Until(at), f)}
	}
	return c.newTimer(name, f, instant(at))
}

func (c *Clock) Now() time.Time {
	if c == nil {
		return time.Now()
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.now
}

// Advanced is how far the clock has been stepped; zero for real time.
func (c *Clock) Advanced() time.Duration {
	if c == nil {
		return 0
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.now.Sub(c.started)
}

// Hold marks the clock's process busy until release is called, so a test can step it only once that work has settled.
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

// AwaitIdle waits until nothing holds the clock. When ctx ends first it returns false.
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

func instant(at time.Time) deadline { return func(time.Time) time.Time { return at } }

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

// Advance fires every timer due by now+d and returns once their callbacks have run.
func (c *Clock) Advance(d time.Duration) {
	c.mu.Lock()
	c.pending.mark()
	c.now = c.now.Add(d)
	c.fireLocked(func(t *timer) bool { return !t.deadline.After(c.now) })
}

// Fire fires every pending timer named name now, without moving the clock, and returns once their callbacks have run.
// It is for a timer whose moment is no promise, such as a poll for changes the test has just made.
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

// FireEach fires each timer named name as soon as it is armed, until ctx ends. Like Fire, it is for a timer whose moment is
// no promise, and it neither waits for nor moves the AwaitTimer mark.
func (c *Clock) FireEach(ctx context.Context, name Name) {
	for c.pending.awaitArmed(ctx, &c.mu, name, 0) {
		c.Fire(name)
	}
}

// AwaitTimer waits until a timer named name, armed or reset after the last Advance or AwaitTimer, is pending.
// When ctx ends first it returns false with the timers pending then, as "name duration".
func (c *Clock) AwaitTimer(ctx context.Context, name Name) ([]string, bool) {
	return c.pending.await(ctx, &c.mu, name)
}

// AwaitArmed waits until a timer named name is armed now, however long ago it was armed. Unlike AwaitTimer, it neither
// waits for nor moves the AwaitTimer mark. It returns false when ctx ends first.
func (c *Clock) AwaitArmed(ctx context.Context, name Name) bool {
	return c.pending.awaitArmed(ctx, &c.mu, name, 0)
}

// Armings counts the timers armed or reset so far, for AwaitArmedSince.
func (c *Clock) Armings() uint64 {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.pending.revision
}

// AwaitArmedSince waits until a timer named name, armed or reset after Armings answered armings, is armed now. Like
// AwaitArmed, it neither waits for nor moves the AwaitTimer mark. It returns false when ctx ends first.
func (c *Clock) AwaitArmedSince(ctx context.Context, name Name, armings uint64) bool {
	return c.pending.awaitArmed(ctx, &c.mu, name, armings)
}

// pending tracks armed timers by key, so a waiter can tell a timer armed after its mark from an older one.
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
	send(fmt.Sprintf("ready %d", os.Getpid()))
	c.report = send
	go func() {
		reader := bufio.NewReader(conn)
		for {
			line, err := reader.ReadString('\n')
			if err != nil {
				panic(fmt.Sprintf("stepclock read: %v", err))
			}
			command, value, _ := strings.Cut(strings.TrimSpace(line), " ")
			if command == "fire" && value != "" {
				c.Fire(Name(value))
				send("fired " + value)
				continue
			}
			d, err := time.ParseDuration(value)
			if command != "advance" || err != nil || d < 0 {
				panic(fmt.Sprintf("stepclock invalid command %q", strings.TrimSpace(line)))
			}
			c.Advance(d)
			send("advanced " + d.String())
		}
	}()
}
