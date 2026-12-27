package sessionstate

type Reason string

const (
	ReasonApprovalOpen     Reason = "approval_open"
	ReasonBackgroundParked Reason = "background_parked"
)
