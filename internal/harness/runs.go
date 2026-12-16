package harness

func As[T any](a Adapter) (T, bool) {
	part, ok := a.(T)
	return part, ok
}

type Runs interface {
	RunEnded(e RunEnd)
	Route(s SessionFacts) (route string, ok bool)
}

type RunEnd struct {
	Session    SessionID
	Terminal   TerminalID
	Owner, Run string
	Reason     RunEndReason
	ExitCode   *int
	Signal     string
}

type RunEndReason string

const (
	RunKilled       RunEndReason = "killed"
	RunExited       RunEndReason = "exited"
	RunReloaded     RunEndReason = "reloaded"
	RunLaunchFailed RunEndReason = "launch_failed"
	RunReloadFailed RunEndReason = "reload_failed"
)

type Ending struct {
	Session  SessionID
	Profile  string
	Released string
}
