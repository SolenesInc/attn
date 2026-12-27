package bridge

type openRejected struct {
	Code    RejectReason
	Message string
}

func (e *openRejected) Error() string {
	return "bridge channel open rejected: " + e.Message
}
