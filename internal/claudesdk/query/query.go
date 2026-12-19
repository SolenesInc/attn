// Package query drives the contract core over a CLI process it starts, the way the SDK's query() does.
package query

import (
	"context"
	"encoding/json"
	"iter"
	"math/rand/v2"
	"os"
	"sync"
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
	ended   bool
	err     error
	done    chan struct{}
}

// Start starts the CLI and sends it the prompt. Cancelling ctx aborts the query, as the SDK's abortController does.
func Start(ctx context.Context, p Params) (*Query, error) {
	if ctx.Err() != nil {
		return nil, &claudesdk.AbortError{}
	}
	host := p.HostEnv
	if host == nil {
		host = os.Environ()
	}
	l, err := claudesdk.Prepare(p.Options, host)
	if err != nil {
		return nil, err
	}
	proc, err := spawn(l, p.Options, p.Spawn)
	if err != nil {
		return nil, err
	}
	q := &Query{
		ctx: ctx, options: p.Options, proc: proc, stdin: newLineWriter(proc.Stdin()),
		changed: make(chan struct{}), done: make(chan struct{}), waiting: map[string]chan<- claudesdk.Resolve{},
	}
	q.mu.Lock()
	q.state = claudesdk.Begin(l, claudesdk.Beginning{At: now(), Seed: rand.Uint64(), StringPrompt: p.Prompt.text != nil}, effects{q})
	q.mu.Unlock()
	go q.stdin.run()
	go q.read()
	go q.feed(p.Prompt)
	stop := context.AfterFunc(ctx, q.abort)
	go func() {
		<-q.done
		stop()
	}()
	return q, nil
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
			q.mu.Unlock()
			<-changed
		}
	}
}

// Done is closed once the CLI exited and the query ended.
func (q *Query) Done() <-chan struct{} { return q.done }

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
	fx.q.broadcast()
}

func (fx effects) Ask(a claudesdk.Ask) {
	answer := fx.q.callback(a.Request.Callback())
	if answer == nil {
		go fx.q.step(claudesdk.Answer{At: now(), ID: a.ID, Silent: true})
		return
	}
	go func() {
		result, err := answer(fx.q.ctx, a.Request.Input())
		ev := claudesdk.Answer{At: now(), ID: a.ID, Result: result}
		if err != nil {
			ev.Err = err.Error()
		}
		fx.q.step(ev)
	}()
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
	}
	return nil
}

func (fx effects) Cancel(claudesdk.Cancel) {}

func (fx effects) Resolve(r claudesdk.Resolve) { fx.q.resolve(r) }

func (fx effects) RunOpened(claudesdk.RunOpened) {}

func (fx effects) RunEnded(claudesdk.RunEnded) {}

func (fx effects) CloseInput() { fx.q.stdin.close() }

func (fx effects) Refused(r claudesdk.Refused) { fx.q.end(r.Err) }

func (fx effects) Ended(e claudesdk.Ended) { fx.q.end(e.Err) }

func (q *Query) end(err error) {
	if q.ended {
		return
	}
	q.ended, q.err = true, err
	q.broadcast()
	close(q.done)
}
