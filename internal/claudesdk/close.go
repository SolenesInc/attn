package claudesdk

import (
	"encoding/json"
	"slices"
	"time"
)

type lifecycleState struct {
	Closing bool         `json:"closing,omitzero"`
	Aborted bool         `json:"aborted,omitzero"`
	Startup startupClock `json:"startup,omitzero"`
	Spare   spareState   `json:"spare,omitzero"`
}

// newLifecycle starts the startup clock, and parks a prewarmed spare. A spare's budget counts throughout, hook time
// included (sdk.d.ts 0.3.353, prewarm's initializeTimeoutMs).
func newLifecycle(l Launch, b Beginning) lifecycleState {
	c := newStartupClock(b)
	if l.options.awaitClaim && c.Due != 0 {
		c.HookTime = true
	}
	return lifecycleState{Startup: c, Spare: spareState{Parked: l.options.awaitClaim}}
}

type startupClock struct {
	Due      int64    `json:"due,omitzero"`
	Left     int64    `json:"left,omitzero"`
	HookTime bool     `json:"hook_time,omitzero"`
	Hooks    []string `json:"hooks,omitzero"`
	Mark     string   `json:"mark,omitzero"`
	MarkAt   int64    `json:"mark_at,omitzero"`
}

func newStartupClock(b Beginning) startupClock {
	if !b.Startup {
		return startupClock{}
	}
	if budget, ok := b.InitializeTimeout.Get(); ok {
		return startupClock{Due: b.At + budget, HookTime: true}
	}
	return startupClock{Due: b.At + int64(InitializeBudget)}
}

func (c startupClock) waiting() bool { return c.Due != 0 || c.Left != 0 }

// startupHookEvents are the hook events that hold the startup budget and count as startupHooksOpen, each hook_id once
// (lifecycle/startup-hooks-open-by-event).
var startupHookEvents = []string{"SessionStart", "Setup"}

func (s *State) observeStartup(m Message, at int64) {
	c := &s.d.Lifecycle.Startup
	if !c.waiting() {
		return
	}
	var f struct {
		StartupMark string `json:"startup_mark"`
		HookEvent   string `json:"hook_event"`
		HookID      string `json:"hook_id"`
	}
	_ = json.Unmarshal(m.Raw, &f)
	switch m.Kind() {
	case "keep_alive":
		if f.StartupMark == "" {
			return
		}
		c.Mark, c.MarkAt = f.StartupMark, at
	case "system/hook_started":
		if !slices.Contains(startupHookEvents, f.HookEvent) || slices.Contains(c.Hooks, f.HookID) {
			return
		}
		if len(c.Hooks) == 0 && !c.HookTime {
			c.Left, c.Due = c.Due-at, 0
		}
		c.Hooks = append(c.Hooks, f.HookID)
	case "system/hook_response":
		i := slices.Index(c.Hooks, f.HookID)
		if i < 0 {
			return
		}
		c.Hooks = slices.Delete(c.Hooks, i, i+1)
		if len(c.Hooks) == 0 && !c.HookTime {
			c.Due, c.Left = at+c.Left, 0
		}
	default:
		return
	}
	s.touch()
}

func (s *State) expireStartup(at int64, to Effects) {
	c := s.d.Lifecycle.Startup
	if c.Due == 0 || at < c.Due {
		return
	}
	err := &InitializeTimeoutError{HooksOpen: len(c.Hooks), Mark: c.Mark}
	if c.Mark != "" {
		err.MarkAge = Value((c.Due - c.MarkAt) / int64(time.Millisecond))
	}
	s.stopStartupClock()
	s.d.Calls = slices.DeleteFunc(s.d.Calls, func(p pendingCall) bool { return p.Ref == InitializeRef })
	to.Resolve(Resolve{Ref: InitializeRef, Err: err})
}

func (s *State) stopStartupClock() {
	if s.d.Lifecycle.Startup.waiting() {
		s.d.Lifecycle.Startup = startupClock{}
		s.touch()
	}
}

// AbortController is the SDK's abort controller option. A Go caller aborts by cancelling the context it gives the
// query driver.
type AbortController struct{}

// ErrClosed is the error of a call still waiting for its answer when the query ended with no error of its own, which
// would be the call's too.
var ErrClosed error = closedError{}

type closedError struct{}

func (closedError) Error() string { return "claudesdk: query closed before its answer arrived" }

func (closedError) Kind() ErrorKind {
	return ErrorKind{Name: "Error", Fields: Record[any]{{Key: "transportError", Value: "query_closed"}}}
}

// AbortError ends a query its caller aborted, or whose prompt stream threw.
type AbortError struct{}

func (*AbortError) Error() string { return "claudesdk: the query was aborted" }

func (*AbortError) Kind() ErrorKind {
	return ErrorKind{Name: "Error", InstanceOf: "AbortError", Fields: Record[any]{{Key: "errorClass", Value: "aborted"}}}
}

type InitializeTimeoutError struct {
	HooksOpen int
	Mark      string
	MarkAge   Opt[int64]
}

func (*InitializeTimeoutError) Error() string {
	return "claudesdk: Claude Code did not answer initialize within the startup budget"
}

func (e *InitializeTimeoutError) Kind() ErrorKind {
	mark := e.Mark
	if mark == "" {
		mark = "none"
	}
	fields := Record[any]{
		{Key: "errorClass", Value: "initialize_timeout"},
		{Key: "startupHooksOpen", Value: e.HooksOpen},
		{Key: "startupMark", Value: mark},
	}
	if age, ok := e.MarkAge.Get(); ok {
		fields = append(fields, Field[any]{Key: "startupMarkAgeMs", Value: age})
	}
	return ErrorKind{Name: "Error", Fields: fields}
}

func (s *State) close(to Effects) {
	s.d.Lifecycle.Closing = true
	s.touch()
	s.spareClosed(to)
	s.spareEnded(ErrClosed, to)
	s.closeCalls(to)
	s.closeInput(to)
}

// closeCalls rejects each waiting call at the close, so an answer the CLI still writes reaches no one
// (lifecycle/close-with-open-call).
func (s *State) closeCalls(to Effects) {
	s.stopStartupClock()
	calls := s.d.Calls
	s.d.Calls = nil
	for _, c := range calls {
		to.Resolve(Resolve{Ref: c.Ref, Err: ErrClosed})
	}
}

// rejectAfterClose rejects at once a call that began after the close (lifecycle/call-after-close).
func (s *State) rejectAfterClose(to Effects) {
	if s.d.Lifecycle.Closing {
		s.closeCalls(to)
	}
}

func (s *State) abort(to Effects) {
	s.d.Lifecycle.Aborted = true
	s.touch()
	s.closeInput(to)
}

func callClose(s *State, ref string, args []json.RawMessage, to Effects) error { return ErrNotPorted }

func resultClose(response json.RawMessage) (json.RawMessage, error) { return nil, ErrNotPorted }
