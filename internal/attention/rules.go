package attention

type Kind string

const (
	Open  Kind = "open"
	Quiet Kind = "quiet"
)

type Label string

const (
	LabelAsksYou   Label = "asks you"
	LabelStuckWait Label = "stuck wait"
)
