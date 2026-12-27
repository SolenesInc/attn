package harness

func As[T any](a Adapter) (T, bool) {
	part, ok := a.(T)
	return part, ok
}

type Ending struct {
	Session  SessionID
	Profile  string
	Released string
}
