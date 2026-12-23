package claudesdk

import (
	"cmp"
	"errors"
	"fmt"
)

type errorsState struct {
	ResultError          bool   `json:"result_error,omitzero"`
	StartupFailureReason string `json:"startup_failure_reason,omitzero"`
}

type ExitError struct {
	Code                 Opt[int]
	Signal               string
	Stderr               string
	FromResult           bool
	StartupFailureReason string
}

// Unanswered says err rejects a call the CLI ended without answering, and is no refusal: ErrClosed, or the error the
// query itself ended with.
func Unanswered(err error) bool {
	var exit *ExitError
	var aborted *AbortError
	return errors.Is(err, ErrClosed) || errors.As(err, &exit) || errors.As(err, &aborted)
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
	ended := s.endError(ev)
	unanswered := cmp.Or(ended, ErrClosed)
	s.spareEnded(unanswered, to)
	calls, asks := s.d.Calls, s.d.Asks
	s.d.Calls, s.d.Asks = nil, nil
	s.d.Ended = true
	s.touch()
	for _, c := range calls {
		to.Resolve(Resolve{Ref: c.Ref, Err: unanswered})
	}
	for _, a := range asks {
		to.Cancel(Cancel{ID: a.ID})
	}
	if s.d.Frames.Open {
		s.runEnded(RunEndExit, nil, to)
	}
	to.Ended(Ended{Err: ended})
}

func (s *State) endError(ev Exited) error {
	switch {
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
