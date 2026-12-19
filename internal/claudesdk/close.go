package claudesdk

import "encoding/json"

type lifecycleState struct {
	Closing bool `json:"closing,omitzero"`
	Aborted bool `json:"aborted,omitzero"`
}

// AbortController is the SDK's abort controller option. A Go caller aborts by cancelling the context it gives the
// query driver.
type AbortController struct{}

// ErrClosed is the error of a call still waiting for its answer when the query closed.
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

// InitializeTimeoutError fails a startup whose CLI did not answer initialize within its budget. The port reads no
// startup marks and no startup hooks, so it reports none open and no mark.
type InitializeTimeoutError struct{}

func (*InitializeTimeoutError) Error() string {
	return "claudesdk: Claude Code did not answer initialize within the startup budget"
}

func (*InitializeTimeoutError) Kind() ErrorKind {
	return ErrorKind{Name: "Error", Fields: Record[any]{
		{Key: "errorClass", Value: "initialize_timeout"},
		{Key: "startupHooksOpen", Value: 0},
		{Key: "startupMark", Value: "none"},
	}}
}

func (s *State) close(to Effects) {
	s.d.Lifecycle.Closing = true
	s.touch()
	s.closeInput(to)
}

func (s *State) abort(to Effects) {
	s.d.Lifecycle.Aborted = true
	s.touch()
	s.closeInput(to)
}

func callClose(s *State, ref string, args []json.RawMessage, to Effects) error { return ErrNotPorted }

func resultClose(response json.RawMessage) (json.RawMessage, error) { return nil, ErrNotPorted }
