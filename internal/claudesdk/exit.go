package claudesdk

import "fmt"

type errorsState struct {
	Failed               string `json:"failed,omitzero"`
	ResultError          bool   `json:"result_error,omitzero"`
	StartupFailureReason string `json:"startup_failure_reason,omitzero"`
}

// ExitError ends a query whose CLI exited with an error: FromResult when an error result came before the exit, and
// StartupFailureReason the startup_failure_reason of that result, as frames/error-result-without-idle records it.
type ExitError struct {
	Code                 Opt[int]
	Signal               string
	Stderr               string
	FromResult           bool
	StartupFailureReason string
}

func (e *ExitError) Error() string {
	if code, ok := e.Code.Get(); ok {
		return fmt.Sprintf("claudesdk: Claude Code exited with code %d", code)
	}
	return "claudesdk: Claude Code was ended by " + e.Signal
}

func (e *ExitError) Kind() ErrorKind {
	if e.FromResult {
		fields := Record[any]{{Key: "errorClass", Value: "error_result"}}
		if e.StartupFailureReason != "" {
			fields = append(fields, Field[any]{Key: "startupFailureReason", Value: e.StartupFailureReason})
		}
		return ErrorKind{Name: "Error", Fields: fields}
	}
	fields := Record[any]{{Key: "errorClass", Value: "process_exited_nonzero"}}
	if code, ok := e.Code.Get(); ok {
		fields = append(fields, Field[any]{Key: "exitCode", Value: code})
	}
	return ErrorKind{Name: "Error", Fields: fields}
}

func (s *State) exited(ev Exited, to Effects) {
	calls := s.d.Calls
	s.d.Calls = nil
	s.d.Ended = true
	s.touch()
	for _, c := range calls {
		to.Resolve(Resolve{Ref: c.Ref, Err: ErrClosed})
	}
	if s.d.Frames.Open {
		s.runEnded(RunEndExit, nil, to)
	}
	to.Ended(Ended{Err: s.endError(ev)})
}

func (s *State) endError(ev Exited) error {
	switch {
	case s.d.Errors.Failed == typeErrorName:
		return &TypeError{}
	case s.d.Lifecycle.Aborted:
		return &AbortError{}
	case s.d.Lifecycle.Closing:
		return nil
	}
	if code, ok := ev.Code.Get(); ok && code == 0 {
		return nil
	}
	if s.d.Errors.ResultError {
		return &ExitError{Code: ev.Code, Signal: ev.Signal, Stderr: ev.Stderr, FromResult: true, StartupFailureReason: s.d.Errors.StartupFailureReason}
	}
	return &ExitError{Code: ev.Code, Signal: ev.Signal, Stderr: ev.Stderr}
}
