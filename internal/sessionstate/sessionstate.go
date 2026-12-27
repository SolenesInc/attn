package sessionstate

type Source string

const SourceClassifier Source = "classifier"

type Reason string

const (
	ReasonApprovalOpen      Reason = "approval_open"
	ReasonBackgroundParked  Reason = "background_parked"
	ReasonClassifierVerdict Reason = "classifier_verdict"
	ReasonTurnAborted       Reason = "turn_aborted"
)
