// Package query drives the contract core over a CLI process it starts, the way the SDK's query() does.
package query

import (
	"context"
	"encoding/json"
	"iter"
	"maps"
	"math/rand/v2"
	"os"
	"sync"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/claudesdk"
)

type Params struct {
	Prompt  Prompt
	Options claudesdk.Options
	// HostEnv is the environment the CLI inherits when Options.Env is nil; nil is this process's own.
	HostEnv []string
	// Spawn starts the CLI when Options.SpawnClaudeCodeProcess is nil; nil starts it with os/exec.
	Spawn claudesdk.SpawnClaudeCodeProcess
}

type StartupParams struct {
	Options           claudesdk.Options
	InitializeTimeout time.Duration
	HostEnv           []string
	Spawn             claudesdk.SpawnClaudeCodeProcess
}

// Query is one running query. It keeps reading the CLI and answering its requests while its caller is not reading
// Messages.
type Query struct {
	ctx     context.Context
	options claudesdk.Options
	proc    claudesdk.SpawnedProcess
	stdin   *lineWriter

	mu        sync.Mutex
	state     claudesdk.State
	out       []claudesdk.Message
	changed   chan struct{}
	ending    sync.Once
	refs      uint64
	waiting   map[string]chan<- claudesdk.Resolve
	asks      map[string]context.CancelFunc
	instances map[string]claudesdk.McpServerInstance
	issued    chan struct{}
	asked     int
	yielded   int
	taken     int
	reading   bool
	endSignal context.CancelFunc
	aborted   bool
	exited    bool
	due       int64
	tick      *time.Timer
	callbacks sync.WaitGroup
	gone      chan struct{}
	settled   chan struct{}
	parking   string
	ended     bool
	err       error
	done      chan struct{}
}

// Start starts the CLI and sends it the prompt. Cancelling ctx aborts the query, as the SDK's abortController does.
func Start(ctx context.Context, p Params) (*Query, error) {
	if ctx.Err() != nil {
		if p.Prompt.text != nil {
			return nil, &claudesdk.AbortError{}
		}
		return abortedBeforeStart(ctx, p.Prompt), nil
	}
	q, err := launch(ctx, p.Options, p.HostEnv, p.Spawn, claudesdk.Beginning{StringPrompt: p.Prompt.text != nil}, entryQuery, nil)
	if err != nil {
		return nil, err
	}
	q.send(p.Prompt)
	q.run()
	return q, nil
}

func Startup(ctx context.Context, p StartupParams) (*Warm, error) {
	initialized := make(chan claudesdk.Resolve, 1)
	b := claudesdk.Beginning{Startup: true}
	if p.InitializeTimeout != 0 {
		b.InitializeTimeout = claudesdk.Value(int64(p.InitializeTimeout))
	}
	q, err := launch(ctx, p.Options, p.HostEnv, p.Spawn, b, entryStartup, map[string]chan<- claudesdk.Resolve{claudesdk.InitializeRef: initialized})
	if err != nil {
		return nil, err
	}
	q.run()
	if err := q.awaitInitialize(initialized); err != nil {
		return nil, err
	}
	return &Warm{q: q}, nil
}

// awaitInitialize waits for the initialize answer of a startup() or prewarm() process; on an error the process is
// closed or already gone, as startup() leaves it.
func (q *Query) awaitInitialize(initialized <-chan claudesdk.Resolve) error {
	r := <-initialized
	if r.Err == nil {
		return nil
	}
	if !claudesdk.Unanswered(r.Err) {
		_ = q.Close()
		return r.Err
	}
	<-q.done
	if err := q.Err(); err != nil {
		return err
	}
	return r.Err
}

type Warm struct {
	q    *Query
	once sync.Once
}

func (w *Warm) Query(p Prompt) *Query {
	w.once.Do(func() { w.q.send(p) })
	return w.q
}

func (w *Warm) Close() { _ = w.q.Close() }

type entry int

const (
	entryQuery entry = iota
	entryStartup
	entryPrewarm
)

// launch starts the CLI and queues the initialize request. No line of the CLI is read before run.
func launch(ctx context.Context, o claudesdk.Options, host []string, start claudesdk.SpawnClaudeCodeProcess, b claudesdk.Beginning, e entry, waits map[string]chan<- claudesdk.Resolve) (*Query, error) {
	if host == nil {
		host = os.Environ()
	}
	prepare := map[entry]func(claudesdk.Options, []string) (claudesdk.Launch, error){
		entryQuery: claudesdk.Prepare, entryStartup: claudesdk.PrepareStartup, entryPrewarm: claudesdk.PreparePrewarm,
	}[e]
	l, err := prepare(o, host)
	if err != nil {
		return nil, err
	}
	var parking string
	if e == entryPrewarm && l.Dir == "" {
		if parking, err = makeParkingFolder(l.Env); err != nil {
			return nil, err
		}
		l.Dir = parking
	}
	signal, endSignal := context.WithCancel(context.Background())
	proc, err := spawn(l, o, start, signal)
	if err != nil {
		endSignal()
		removeParkingFolder(parking)
		return nil, err
	}
	q := newQuery(ctx, o)
	servers, _ := o.McpServers.Get()
	q.addInstances(servers)
	q.endSignal = endSignal
	q.proc, q.stdin = proc, newLineWriter(proc.Stdin())
	maps.Copy(q.waiting, waits)
	q.parking = parking
	b.At, b.Seed = now(), rand.Uint64()
	q.mu.Lock()
	q.state = claudesdk.Begin(l, b, effects{q})
	q.scheduleTick(q.state.Due())
	q.mu.Unlock()
	return q, nil
}

func (q *Query) run() {
	go q.stdin.run()
	go q.read()
	stop := context.AfterFunc(q.ctx, q.abort)
	go func() {
		<-q.done
		stop()
	}()
}

func newQuery(ctx context.Context, o claudesdk.Options) *Query {
	return &Query{
		ctx: ctx, options: o, changed: make(chan struct{}), done: make(chan struct{}), settled: make(chan struct{}), gone: make(chan struct{}),
		waiting: map[string]chan<- claudesdk.Resolve{}, issued: make(chan struct{}), asks: map[string]context.CancelFunc{},
		instances: map[string]claudesdk.McpServerInstance{},
	}
}

func abortedBeforeStart(ctx context.Context, p Prompt) *Query {
	q := newQuery(ctx, claudesdk.Options{})
	close(q.gone)
	q.end(&claudesdk.AbortError{})
	go func() {
		for range p.stream {
		}
	}()
	return q
}

// Messages yields each message the CLI writes for the caller, then the error that ended the query, if any. Breaking
// out of the loop closes the query, as returning from the SDK's message loop does.
func (q *Query) Messages() iter.Seq2[claudesdk.Message, error] {
	return func(yield func(claudesdk.Message, error) bool) {
		for {
			q.mu.Lock()
			if len(q.out) > 0 {
				m := q.out[0]
				q.out = q.out[1:]
				q.taken++
				q.broadcast()
				q.mu.Unlock()
				if !yield(m, nil) {
					q.Close()
					return
				}
				continue
			}
			if q.ended {
				err := q.err
				q.mu.Unlock()
				if err != nil {
					yield(claudesdk.Message{}, err)
				}
				return
			}
			changed := q.changed
			q.reading = true
			q.mu.Unlock()
			<-changed
			q.mu.Lock()
			q.reading = false
			q.mu.Unlock()
		}
	}
}

func (q *Query) Done() <-chan struct{} { return q.settled }

// Err is the error that ended the query, nil before it ended and after a clean end.
func (q *Query) Err() error {
	q.mu.Lock()
	defer q.mu.Unlock()
	return q.err
}

// step steps evs with no line of the CLI between them.
func (q *Query) step(evs ...claudesdk.Event) {
	q.mu.Lock()
	defer q.mu.Unlock()
	for _, ev := range evs {
		q.state = claudesdk.Step(q.state, ev, effects{q})
	}
	q.scheduleTick(q.state.Due())
}

func (q *Query) scheduleTick(due int64) {
	if due == q.due || q.ended {
		return
	}
	q.due = due
	if q.tick != nil {
		q.tick.Stop()
	}
	if due == 0 {
		return
	}
	q.tick = time.AfterFunc(time.Duration(due-now()), func() { q.step(claudesdk.Tick{At: now()}) })
}

func (q *Query) broadcast() {
	close(q.changed)
	q.changed = make(chan struct{})
}

func now() int64 { return time.Now().UnixNano() }

type callback func(ctx context.Context, input json.RawMessage) (json.RawMessage, error)

// effects carries out what Step decides. Step calls it with q.mu held.
type effects struct{ q *Query }

func (fx effects) Write(w claudesdk.Write) { fx.q.stdin.write(w.Line) }

func (fx effects) Yield(y claudesdk.Yield) {
	fx.q.out = append(fx.q.out, y.Message)
	fx.q.yielded++
	fx.q.broadcast()
}

func (fx effects) Ask(a claudesdk.Ask) {
	answer := fx.q.callback(a.Request.Callback())
	if answer == nil {
		go fx.q.step(claudesdk.Answer{At: now(), ID: a.ID})
		return
	}
	ctx := fx.q.ctx
	if a.Request.Callback() != "mcpMessage" {
		fx.q.asked++
		ctx = context.WithValue(ctx, askOrderKey{}, Asked{Order: fx.q.asked, YieldedBefore: fx.q.yielded})
	}
	ctx, cancel := context.WithCancel(ctx)
	fx.q.asks[a.ID] = cancel
	before := fx.q.yielded
	fx.q.callbacks.Go(func() {
		fx.q.waitUntilReaderTook(before)
		result, err := answer(ctx, a.Request.Input())
		ev := claudesdk.Answer{At: now(), ID: a.ID, Result: result}
		if err != nil {
			ev.Err = err.Error()
		}
		fx.q.answered(ev)
	})
}

func (q *Query) waitUntilReaderTook(n int) {
	q.mu.Lock()
	defer q.mu.Unlock()
	for q.reading && q.taken < n {
		changed := q.changed
		q.mu.Unlock()
		<-changed
		q.mu.Lock()
	}
}

type askOrderKey struct{}

type Asked struct{ Order, YieldedBefore int }

func AskOrder(ctx context.Context) (Asked, bool) {
	a, ok := ctx.Value(askOrderKey{}).(Asked)
	return a, ok
}

func (q *Query) answered(ev claudesdk.Answer) {
	q.mu.Lock()
	defer q.mu.Unlock()
	if cancel, ok := q.asks[ev.ID]; ok {
		cancel()
		delete(q.asks, ev.ID)
	}
	q.state = claudesdk.Step(q.state, ev, effects{q})
	q.scheduleTick(q.state.Due())
}

func (q *Query) callback(name string) callback {
	switch name {
	case "canUseTool":
		return q.canUseTool()
	case "hooks":
		return q.hookCallback()
	case "onElicitation":
		return q.onElicitation()
	case "onUserDialog":
		return q.onUserDialog()
	case "mcpMessage":
		return q.mcpMessage()
	}
	return nil
}

func (fx effects) Cancel(c claudesdk.Cancel) {
	if cancel, ok := fx.q.asks[c.ID]; ok {
		cancel()
	}
}

func (fx effects) Resolve(r claudesdk.Resolve) { fx.q.resolve(r) }

func (fx effects) RunOpened(claudesdk.RunOpened) {}

func (fx effects) RunEnded(claudesdk.RunEnded) {}

func (fx effects) CloseInput() { fx.q.stdin.close() }

func (fx effects) Refused(r claudesdk.Refused) { fx.q.end(r.Err) }

func (fx effects) Ended(e claudesdk.Ended) {
	stop := fx.q.finish
	if e.NoGrace {
		stop = fx.q.stopAfterStdinEnds
	}
	fx.q.ending.Do(func() { go stop() })
	fx.q.end(e.Err)
}

func (q *Query) stopAfterStdinEnds() {
	<-q.stdin.closed
	if q.endSignal != nil {
		q.endSignal()
	}
	_ = q.proc.Signal(syscall.SIGTERM)
	timer := time.NewTimer(claudesdk.KillAfter)
	defer timer.Stop()
	select {
	case <-q.gone:
	case <-timer.C:
		_ = q.proc.Signal(syscall.SIGKILL)
	}
}

func (q *Query) end(err error) {
	if q.ended {
		return
	}
	q.ended, q.err = true, err
	if q.tick != nil {
		q.tick.Stop()
	}
	q.broadcast()
	close(q.done)
	go func() {
		q.callbacks.Wait()
		<-q.gone
		close(q.settled)
	}()
}
