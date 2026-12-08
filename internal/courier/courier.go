package courier

import (
	"bytes"
	"context"
	"errors"
	"sync"
	"time"

	"github.com/klauspost/compress/flate"
	"github.com/victorarias/attn/internal/stepclock"
)

const (
	// Deflated load a courier sends ahead of its screen's acknowledgements. On the three recorded Claude Code runs of
	// seed s-b7122f (link-lab-data.json, 2026-11-30) a chat's screen 2 s away holds at most 0.8 KB of plain load
	// unacknowledged and one 5 s away 1.7 KB, after opening at 1.8 to 4.5 KB (6 KB on a scripted 301-run conversation).
	// A real Sigma's tool call with 3,000 lines of output changes the timeline by 5 to 15 KB at once (s-9afkpb,
	// live-5.txt). Deflated, those runs send 18 to 40% of their plain bytes (s-sww7cy), so the budget is further past them.
	SendAhead = 16 << 10
	// MessagesAhead is how many messages a chat's courier sends ahead of its screen's acknowledgements, so a screen that
	// falls behind gets fewer, larger changes before its 256-slot control lane can fill. A streaming change deflates to
	// about 23 bytes, so SendAhead alone let a screen that acknowledged nothing through 60 s of the spike's fastest Claude
	// stream (46 lines a second) hold 706 messages; one that acknowledges at once holds 1, and 8 chats streaming into a
	// stalled socket stay within the lane's command backlog of 128 (timeline C9 receipt, seed s-4z5wca, 2026-12-08).
	MessagesAhead = 16
	// How long a courier whose screen went away stays kept. A screen notices a dead link and comes back within the
	// bridge's loss (bridge.LostAfter, 60 s), the daemon's ping deadline (30 s and 10 s) and the app's last retry (5 s,
	// attn-client link.rs): 105 s.
	Grace = 2 * time.Minute
)

const GraceTimer stepclock.Name = "courier-grace"

const (
	// Levels 1 to 6 find almost no matches across messages of a few hundred bytes: the recorded essay run's 94 messages
	// stay 9.7 KB. Level 7 packs them to 3.9 KB at about 20 µs a message (s-sww7cy).
	deflateLevel = 7
	// How much of a courier's own earlier loads a message refers back to. 32 KB packs the three recorded runs within
	// 1.5% of 8 KB and costs up to twice the time a message (s-sww7cy).
	deflateWindow = 8 << 10
)

var deflaters = sync.Pool{New: func() any {
	w, _ := flate.NewWriter(nil, deflateLevel)
	return w
}}

// Deflate packs p whole, as one deflate stream with its final block, the way a courier packs its messages.
func Deflate(p []byte) []byte { return deflate(nil, p, true) }

// deflate packs p referring back into dict. A pooled writer's Reset would refer back into the dictionary its last
// user gave it, so every use names its own.
func deflate(dict, p []byte, whole bool) []byte {
	var out bytes.Buffer
	w := deflaters.Get().(*flate.Writer)
	defer deflaters.Put(w)
	w.ResetDict(&out, dict)
	_, _ = w.Write(p)
	if whole {
		_ = w.Close()
	} else {
		_ = w.Flush()
	}
	return out.Bytes()
}

var errStopping = errors.New("attn is stopping")

// Source hands a courier what it carries. It blocks until it has something newer than what it last returned, and
// fresh marks a load that replaces everything before it. The courier calls it again only while less than SendAhead is
// unacknowledged, and cancels ctx when it closes. An error ends the courier, with the error as its reason.
type Source func(ctx context.Context) (load []byte, fresh bool, err error)

// Message is one load of a courier, numbered from 1. Deflated is the load as the next part of the courier's deflate
// stream, ending in a sync flush; a fresh message starts a new stream, so a screen inflates each message with what it
// inflated since the last fresh one.
type Message struct {
	N        int
	Fresh    bool
	Deflated []byte
}

// Screen is where a courier's messages go, in order. No call may block. Lost is for a hop between the owner and
// the screen: the way to the owner closed, and the owner may keep the courier for its grace time.
type Screen struct {
	Send func(Message)
	End  func(reason string)
	Lost func(reason string)
}

type Life interface {
	Go(name string, fn func()) bool
	Context() context.Context
}

type Clock interface {
	AfterFunc(name stepclock.Name, d time.Duration, f func()) stepclock.Timer
}

// Couriers holds the couriers an owner runs, by the id each screen chose, kept through a screen's absence for Grace.
type Couriers struct {
	life  Life
	clock Clock

	mu   sync.Mutex
	byID map[string]*courier
}

func New(life Life, clock Clock) *Couriers {
	return &Couriers{life: life, clock: clock, byID: make(map[string]*courier)}
}

// Channel is one screen's hold on a courier, until it leaves, closes or a newer channel resumes the courier.
type Channel struct {
	c      *courier
	screen Screen
}

type courier struct {
	cs *Couriers
	id string

	mu      sync.Mutex
	pull    *sync.Cond
	channel *Channel
	sent    []Message
	unacked int
	next    int
	cancel  context.CancelFunc
	grace   stepclock.Timer
	leaves  int
	closed  bool

	window        []byte
	messagesAhead int
}

// Carry gives screen what courier id carries. With resume, the number of the last message the screen applied, a kept
// courier of that id sends only what the screen missed. Otherwise open's source starts the courier over, with a fresh
// message numbered 1, sending at most messagesAhead messages ahead of the screen's acknowledgements, or with 0 as many
// as SendAhead allows.
func (cs *Couriers) Carry(id string, resume *int, screen Screen, messagesAhead int, open func(context.Context) (Source, error)) (*Channel, error) {
	ch := &Channel{screen: screen}
	cs.mu.Lock()
	defer cs.mu.Unlock()
	if c := cs.byID[id]; c != nil {
		if resume != nil && c.resume(ch, *resume) {
			return ch, nil
		}
		delete(cs.byID, id)
		c.mu.Lock()
		c.closeLocked()
		c.mu.Unlock()
	}
	ctx, cancel := context.WithCancel(cs.life.Context())
	source, err := open(ctx)
	if err != nil {
		cancel()
		return nil, err
	}
	c := &courier{cs: cs, id: id, channel: ch, cancel: cancel, messagesAhead: messagesAhead}
	c.pull = sync.NewCond(&c.mu)
	ch.c = c
	if !cs.life.Go("courier", func() { c.run(ctx, source) }) {
		cancel()
		return nil, errStopping
	}
	cs.byID[id] = c
	return ch, nil
}

// Ack forgets the messages through applied, which lets the courier pull again once it is under SendAhead.
func (ch *Channel) Ack(applied int) {
	c := ch.c
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.channel != ch {
		return
	}
	c.forgetThroughLocked(applied)
}

// Leave keeps the courier for Grace after its screen's link went away, so the screen can resume it.
func (ch *Channel) Leave() {
	c := ch.c
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.channel != ch || c.closed {
		return
	}
	c.channel = nil
	c.leaves++
	leave := c.leaves
	c.grace = c.cs.clock.AfterFunc(GraceTimer, Grace, func() { c.cs.expire(c, leave) })
}

// Close ends the courier now: its screen no longer shows what it carries.
func (ch *Channel) Close() { ch.c.cs.close(ch.c, ch) }

func (cs *Couriers) close(c *courier, holder *Channel) {
	cs.mu.Lock()
	defer cs.mu.Unlock()
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.channel == holder {
		cs.removeLocked(c)
	}
}

func (cs *Couriers) expire(c *courier, leave int) {
	cs.mu.Lock()
	defer cs.mu.Unlock()
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.channel == nil && c.leaves == leave {
		cs.removeLocked(c)
	}
}

func (cs *Couriers) end(c *courier, reason string) {
	cs.mu.Lock()
	defer cs.mu.Unlock()
	c.mu.Lock()
	defer c.mu.Unlock()
	holder := c.channel
	if cs.removeLocked(c) && holder != nil {
		holder.screen.End(reason)
	}
}

func (cs *Couriers) removeLocked(c *courier) bool {
	if c.closed {
		return false
	}
	if cs.byID[c.id] == c {
		delete(cs.byID, c.id)
	}
	c.closeLocked()
	return true
}

func (c *courier) resume(ch *Channel, applied int) bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.closed || applied > c.next {
		return false
	}
	if len(c.sent) == 0 && applied != c.next || len(c.sent) > 0 && !c.sent[0].Fresh && applied < c.sent[0].N-1 {
		return false
	}
	if c.grace != nil {
		c.grace.Stop()
		c.grace = nil
	}
	c.channel = ch
	ch.c = c
	c.forgetThroughLocked(applied)
	for _, m := range c.sent {
		ch.screen.Send(m)
	}
	return true
}

func (c *courier) forgetThroughLocked(applied int) {
	kept := 0
	for kept < len(c.sent) && c.sent[kept].N <= applied {
		c.unacked -= len(c.sent[kept].Deflated)
		kept++
	}
	c.sent = c.sent[kept:]
	c.pull.Broadcast()
}

func (c *courier) run(ctx context.Context, source Source) {
	defer context.AfterFunc(ctx, func() {
		c.mu.Lock()
		c.pull.Broadcast()
		c.mu.Unlock()
	})()
	for {
		c.mu.Lock()
		for !c.closed && ctx.Err() == nil && (c.unacked >= SendAhead || c.messagesAhead > 0 && len(c.sent) >= c.messagesAhead) {
			c.pull.Wait()
		}
		c.mu.Unlock()
		if ctx.Err() != nil {
			return
		}
		load, fresh, err := source(ctx)
		if ctx.Err() != nil {
			return
		}
		if err != nil {
			c.cs.end(c, err.Error())
			return
		}
		c.deliver(c.deflate(load, fresh), fresh)
	}
}

func (c *courier) deflate(load []byte, fresh bool) []byte {
	if fresh {
		c.window = c.window[:0]
	}
	deflated := deflate(c.window, load, false)
	c.window = append(c.window, load...)
	if over := len(c.window) - deflateWindow; over > 0 {
		c.window = append(c.window[:0], c.window[over:]...)
	}
	return deflated
}

func (c *courier) deliver(deflated []byte, fresh bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.closed {
		return
	}
	c.next++
	m := Message{N: c.next, Fresh: fresh, Deflated: deflated}
	if fresh {
		c.sent, c.unacked = nil, 0
	}
	c.sent = append(c.sent, m)
	c.unacked += len(deflated)
	if c.channel != nil {
		c.channel.screen.Send(m)
	}
}

func (c *courier) closeLocked() {
	c.closed = true
	c.channel = nil
	c.sent = nil
	c.cancel()
	if c.grace != nil {
		c.grace.Stop()
	}
	c.pull.Broadcast()
}
