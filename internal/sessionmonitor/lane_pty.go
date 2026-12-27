package sessionmonitor

import (
	"os"
	"time"
)

const (
	EnvSubmitDelay          = "ATTN_SUBMIT_DELAY"
	EnvInputPlacementWindow = "ATTN_INPUT_PLACEMENT_WINDOW"
)

var (
	SubmitDelay          = durationFromEnv(EnvSubmitDelay, 150*time.Millisecond)
	InputPlacementWindow = durationFromEnv(EnvInputPlacementWindow, 5*time.Second)
)

func durationFromEnv(name string, shipped time.Duration) time.Duration {
	if d, err := time.ParseDuration(os.Getenv(name)); err == nil {
		return d
	}
	return shipped
}
