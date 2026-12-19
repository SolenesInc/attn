package query

import (
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/claudesdk"
)

// Close ends the query as the SDK's close() does: it ends stdin, sends SIGTERM if the CLI still runs
// claudesdk.CloseGrace later and SIGKILL claudesdk.KillAfter after that, and returns once the CLI is gone.
func (q *Query) Close() error {
	q.shutdown(claudesdk.Close{At: now()})
	<-q.done
	return nil
}

func (q *Query) abort() {
	q.mu.Lock()
	q.aborted = true
	q.mu.Unlock()
	q.shutdown(claudesdk.Abort{At: now()})
}

// shutdown steps a close or an abort and starts the signal timers from it, whether stdin is still open, already
// ended, or blocked on a CLI that stopped reading.
func (q *Query) shutdown(ev claudesdk.Event) {
	if q.proc == nil {
		return
	}
	q.step(ev)
	q.stopCallbacks()
	q.ending.Do(func() { go q.finish() })
}

// stopCallbacks tells every callback still answering to stop, as close() and an abort abort their signals; the core
// writes nothing they answer afterwards.
func (q *Query) stopCallbacks() {
	q.mu.Lock()
	defer q.mu.Unlock()
	for _, cancel := range q.asks {
		cancel()
	}
}

// endSignalAfterAbort ends the spawn hook's signal once an abort's graceful close has run.
func (q *Query) endSignalAfterAbort() {
	q.mu.Lock()
	aborted := q.aborted
	q.mu.Unlock()
	if aborted && q.endSignal != nil {
		q.endSignal()
	}
}

func (q *Query) finish() {
	for _, step := range []struct {
		wait time.Duration
		sig  syscall.Signal
	}{{claudesdk.CloseGrace, syscall.SIGTERM}, {claudesdk.KillAfter, syscall.SIGKILL}} {
		timer := time.NewTimer(step.wait)
		select {
		case <-q.done:
			timer.Stop()
			return
		case <-timer.C:
			if step.sig == syscall.SIGTERM {
				q.endSignalAfterAbort()
			}
			_ = q.proc.Signal(step.sig)
		}
	}
}
