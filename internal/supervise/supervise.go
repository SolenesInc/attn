package supervise

import (
	"time"
)

var RestartBackoff = []time.Duration{
	250 * time.Millisecond,
	500 * time.Millisecond,
	time.Second,
	2 * time.Second,
	4 * time.Second,
	8 * time.Second,
	16 * time.Second,
	30 * time.Second,
}

// Plugin starts take 20–30 ms on an idle machine. On a loaded desktop, four starts in a row passed 5 s and were killed before they connected. In a landing gate, a start took 25 s (2026-12-21).
const StartDeadline = 60 * time.Second

const StableConnection = 60 * time.Second

const DefaultGiveUpAfter = 10

type TimerKind string

const (
	TimerRestart       TimerKind = "supervise-restart"
	TimerStartDeadline TimerKind = "supervise-start-deadline"
)
