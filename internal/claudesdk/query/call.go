package query

import (
	"encoding/json"
	"fmt"
	"strconv"

	"github.com/victorarias/attn/internal/claudesdk"
)

// Call runs the Query method the SDK names method, such as "setModel", with each argument as its JSON: it starts the
// method's row of claudesdk.Method on the core and returns what the row's Result makes of the CLI's answer. Each typed
// Query method is a Call that decodes its result. The core answers every call, at the latest once the CLI exits:
// with claudesdk.ErrClosed at a close, else with the error the query ends with or claudesdk.ErrClosed when it ends with
// none, so Call returns by the time the query ends. A Call after the end fails with claudesdk.ErrClosed.
func (q *Query) Call(method string, args ...any) (json.RawMessage, error) {
	m, ok := claudesdk.Method(method)
	if !ok {
		return nil, fmt.Errorf("claudesdk: Query has no method %s", method)
	}
	raw := make([]json.RawMessage, len(args))
	for i, a := range args {
		var err error
		if raw[i], err = json.Marshal(a); err != nil {
			return nil, fmt.Errorf("claudesdk: argument %d of %s: %w", i, method, err)
		}
	}
	answer := make(chan claudesdk.Resolve, 1)
	q.mu.Lock()
	if q.ended {
		q.mu.Unlock()
		return nil, claudesdk.ErrClosed
	}
	q.refs++
	ref := strconv.FormatUint(q.refs, 10)
	q.waiting[ref] = answer
	state, err := claudesdk.CallMethod(q.state, m, ref, raw, effects{q})
	if err != nil {
		delete(q.waiting, ref)
		q.mu.Unlock()
		return nil, err
	}
	q.state = state
	q.scheduleTick(q.state.Due())
	q.issuedCall()
	q.mu.Unlock()
	r := <-answer
	if r.Err != nil {
		return nil, r.Err
	}
	return m.Result(r.Value)
}

func (q *Query) issuedCall() {
	close(q.issued)
	q.issued = make(chan struct{})
}

func (q *Query) NextCall() <-chan struct{} {
	q.mu.Lock()
	defer q.mu.Unlock()
	return q.issued
}

// resolve hands the core's answer to the Call waiting on its Ref; the initialize answer has no Call waiting.
func (q *Query) resolve(r claudesdk.Resolve) {
	if answer, ok := q.waiting[r.Ref]; ok {
		delete(q.waiting, r.Ref)
		answer <- r
	}
}
