package claudesdk

import "encoding/json"

// Effects receives what a step decides, one call at a time in the order the lines that caused them arrived. Each
// driver implements every method, so an effect a pin bump adds fails the build of every driver.
type Effects interface {
	Write(Write)
	Yield(Yield)
	Ask(Ask)
	Cancel(Cancel)
	Resolve(Resolve)
	RunOpened(RunOpened)
	RunEnded(RunEnded)
	CloseInput()
	Refused(Refused)
	Ended(Ended)
}

// Write is a line for the CLI's stdin, without its newline.
type Write struct{ Line []byte }

// Yield is a message for the caller.
type Yield struct{ Message Message }

// Ask is a request from the CLI that a caller's callback answers with an Answer event naming ID.
type Ask struct {
	ID      string
	Request InboundRequest
}

// Cancel withdraws an open Ask: the CLI no longer waits for its answer.
type Cancel struct{ ID string }

// Resolve answers the Call whose Ref it names: Value is the CLI's response, Err a refusal or ErrClosed.
type Resolve struct {
	Ref   string
	Value json.RawMessage
	Err   error
}

// RunOpened says the CLI started a run; Self when it started it without a prompt from the caller.
type RunOpened struct {
	Self  bool
	UUIDs []string
}

// RunEnded says the open run ended, by what, with the result that closed it when there was one.
type RunEnded struct {
	By     RunEnd
	Result *Message
}

// Refused says an event reached a State that cannot take it, such as the zero State.
type Refused struct{ Err error }

// Ended says the query is over: nil after a clean end, else the error the caller sees. Stop says the CLI still runs
// and the driver stops it at once: SIGTERM now and SIGKILL KillAfter later.
type Ended struct {
	Err  error
	Stop bool
}
