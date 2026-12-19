// Package query drives the contract core over a CLI process it starts, the way the SDK's query() does.
package query

import (
	"context"
	"encoding/json"
	"errors"
	"iter"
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

// StartupParams are Startup's: no prompt yet, and the budget for the initialize answer, which zero leaves at
// claudesdk.InitializeBudget. HostEnv and Spawn are as in Params.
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

	mu      sync.Mutex
	state   claudesdk.State
	out     []claudesdk.Message
	changed chan struct{}
	ending  sync.Once
	refs    uint64
	waiting map[string]chan<- claudesdk.Resolve
	asks    map[string]context.CancelFunc
	// instances are the in-process MCP servers by name, from Options.McpServers and setMcpServers.
	instances map[string]claudesdk.McpServerInstance
	issued    chan struct{}
	asked     int
	// yielded and taken count the messages the core yielded and the caller took; reading says the caller waits in
	// Messages for the next.
	yielded int
	taken   int
	reading bool
	// endSignal ends the spawn hook's SpawnOptions.Signal; aborted says the query is shutting down for an abort.
	endSignal context.CancelFunc
	aborted   bool
	exited    bool
	due       int64
	tick      *time.Timer
	// callbacks counts the caller's callbacks still running; settled closes once the query ended, they returned and
	// the CLI is gone, which gone says.
	callbacks sync.WaitGroup
	gone      chan struct{}
	settled   chan struct{}
	ended     bool
	err       error
	done      chan struct{}
}

// Start starts the CLI and sends it the prompt. Cancelling ctx aborts the query, as the SDK's abortController does.
// A ctx already cancelled starts no CLI: with a string prompt Start fails with an AbortError, and with a prompt stream
// the query's first read does, as query() throws or fails its first read.
func Start(ctx context.Context, p Params) (*Query, error) {
	if ctx.Err() != nil {
		if p.Prompt.text != nil {
			return nil, &claudesdk.AbortError{}
		}
		return abortedBeforeStart(ctx, p.Prompt), nil
	}
	q, err := launch(ctx, p.Options, p.HostEnv, p.Spawn, claudesdk.Beginning{StringPrompt: p.Prompt.text != nil}, nil)
	if err != nil {
		return nil, err
	}
	go q.feed(p.Prompt)
	return q, nil
}

// Startup starts the CLI and returns once it answered initialize, as the SDK's startup() does, so the prompt the Warm
// sends goes out only after the answer. It fails with the query's error when the CLI exits first, and with an
// InitializeTimeoutError when no answer came within the budget; then it closes the CLI as Close does and returns once
// the CLI is gone.
func Startup(ctx context.Context, p StartupParams) (*Warm, error) {
	initialized := make(chan claudesdk.Resolve, 1)
	b := claudesdk.Beginning{Startup: true}
	if p.InitializeTimeout != 0 {
		b.InitializeTimeout = claudesdk.Value(int64(p.InitializeTimeout))
	}
	q, err := launch(ctx, p.Options, p.HostEnv, p.Spawn, b, initialized)
	if err != nil {
		return nil, err
	}
	r := <-initialized
	if r.Err == nil {
		return &Warm{q: q}, nil
	}
	if !errors.Is(r.Err, claudesdk.ErrClosed) {
		_ = q.Close()
		return nil, r.Err
	}
	<-q.done
	if err := q.Err(); err != nil {
		return nil, err
	}
	return nil, r.Err
}

// Warm is a CLI that answered initialize and waits for its prompt, as the SDK's WarmQuery.
type Warm struct {
	q    *Query
	once sync.Once
}

// Query sends the prompt and returns the running query. Only the first call sends a prompt.
func (w *Warm) Query(p Prompt) *Query {
	w.once.Do(func() { go w.q.feed(p) })
	return w.q
}

// Close ends the CLI without sending a prompt.
func (w *Warm) Close() { _ = w.q.Close() }

func launch(ctx context.Context, o claudesdk.Options, host []string, start claudesdk.SpawnClaudeCodeProcess, b claudesdk.Beginning, initialized chan<- claudesdk.Resolve) (*Query, error) {
	if host == nil {
		host = os.Environ()
	}
	prepare := claudesdk.Prepare
	if b.Startup {
		prepare = claudesdk.PrepareStartup
	}
	l, err := prepare(o, host)
	if err != nil {
		return nil, err
	}
	signal, endSignal := context.WithCancel(context.Background())
	proc, err := spawn(l, o, start, signal)
	if err != nil {
		endSignal()
		return nil, err
	}
	q := newQuery(ctx, o)
	servers, _ := o.McpServers.Get()
	q.addInstances(servers)
	q.endSignal = endSignal
	q.proc, q.stdin = proc, newLineWriter(proc.Stdin())
	if initialized != nil {
		q.waiting[claudesdk.InitializeRef] = initialized
	}
	b.At, b.Seed = now(), rand.Uint64()
	q.mu.Lock()
	q.state = claudesdk.Begin(l, b, effects{q})
	q.tickAt(q.state.Due())
	q.mu.Unlock()
	go q.stdin.run()
	go q.read()
	stop := context.AfterFunc(ctx, q.abort)
	go func() {
		<-q.done
		stop()
	}()
	return q, nil
}

func newQuery(ctx context.Context, o claudesdk.Options) *Query {
	return &Query{
		ctx: ctx, options: o, changed: make(chan struct{}), done: make(chan struct{}), settled: make(chan struct{}), gone: make(chan struct{}),
		waiting: map[string]chan<- claudesdk.Resolve{}, issued: make(chan struct{}), asks: map[string]context.CancelFunc{},
		instances: map[string]claudesdk.McpServerInstance{},
	}
}

// abortedBeforeStart is the query of a prompt stream whose ctx was cancelled before Start: no CLI, a first read that
// fails with an AbortError, and the stream read to its end and dropped, as a running query reads it.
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

// Done is closed once the query ended, every callback it ran returned and the CLI is gone.
func (q *Query) Done() <-chan struct{} { return q.settled }

// Err is the error that ended the query, nil before it ended and after a clean end.
func (q *Query) Err() error {
	q.mu.Lock()
	defer q.mu.Unlock()
	return q.err
}

func (q *Query) step(ev claudesdk.Event) {
	q.mu.Lock()
	defer q.mu.Unlock()
	q.state = claudesdk.Step(q.state, ev, effects{q})
	q.tickAt(q.state.Due())
}

// tickAt steps a Tick when the core's next deadline comes, such as the run ceiling, and only once for each deadline.
func (q *Query) tickAt(due int64) {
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
		go fx.q.step(claudesdk.Answer{At: now(), ID: a.ID, Silent: true})
		return
	}
	ctx := fx.q.ctx
	if a.Request.Callback() != "mcpMessage" {
		fx.q.asked++
		ctx = context.WithValue(ctx, askOrderKey{}, fx.q.asked)
	}
	ctx, cancel := context.WithCancel(ctx)
	fx.q.asks[a.ID] = cancel
	before := fx.q.yielded
	fx.q.callbacks.Go(func() {
		fx.q.handedOver(before)
		result, err := answer(ctx, a.Request.Input())
		ev := claudesdk.Answer{At: now(), ID: a.ID, Result: result, Silent: err == nil && (result == nil || string(result) == "null")}
		if err != nil {
			ev.Err = err.Error()
		}
		fx.q.answered(ev)
	})
}

// handedOver waits until a caller waiting in Messages took the first n messages, so the messages the CLI wrote
// before an ask reach a waiting loop before the ask's callback runs, as they reach the SDK's waiting iterator. A caller
// that is not waiting holds nothing up.
func (q *Query) handedOver(n int) {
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

// AskOrder is where the ask a callback answers comes among the query's asks that reached one of the caller's
// callbacks, from 1, in the order the CLI sent them. Callbacks run concurrently, so one that must act in the CLI's order reads it.
func AskOrder(ctx context.Context) (int, bool) {
	n, ok := ctx.Value(askOrderKey{}).(int)
	return n, ok
}

// answered steps a callback's answer and releases the context its callback ran with.
func (q *Query) answered(ev claudesdk.Answer) {
	q.mu.Lock()
	defer q.mu.Unlock()
	if cancel, ok := q.asks[ev.ID]; ok {
		cancel()
		delete(q.asks, ev.ID)
	}
	q.state = claudesdk.Step(q.state, ev, effects{q})
	q.tickAt(q.state.Due())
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

// Cancel stops the callback answering the ask, as the SDK aborts its signal; what it still answers is written.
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
	if e.Stop {
		go fx.q.stopRefused()
	}
	fx.q.end(e.Err)
}

// stopRefused sends SIGTERM once stdin ended and SIGKILL claudesdk.KillAfter later if the CLI still runs, as the SDK
// stops a CLI it refused (lifecycle/mcp-servers-unconfirmed-stubborn-cli).
func (q *Query) stopRefused() {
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
