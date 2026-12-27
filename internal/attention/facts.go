package attention

type Checkpoint string

const (
	CheckpointStop       Checkpoint = "stop"
	CheckpointElapsed20m Checkpoint = "elapsed_20m"
	CheckpointElapsed60m Checkpoint = "elapsed_60m"
	CheckpointElapsed4h  Checkpoint = "elapsed_4h"
)

func (c Checkpoint) Elapsed() bool {
	switch c {
	case CheckpointElapsed20m, CheckpointElapsed60m, CheckpointElapsed4h:
		return true
	default:
		return false
	}
}
