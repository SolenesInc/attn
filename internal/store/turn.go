package store

import (
	"time"
)

type TurnStamps struct {
	OpenedAt     time.Time
	SettledAt    time.Time
	SnoozedUntil time.Time
	AgentAt      time.Time
	RequestedAt  time.Time
	CaptureAt    time.Time
}
