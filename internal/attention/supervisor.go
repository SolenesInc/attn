package attention

type Failure string

const (
	FailureUnusableAnswer Failure = "unusable_answer"
	FailureUnavailable    Failure = "unavailable"
	FailureRejected       Failure = "rejected"
)
