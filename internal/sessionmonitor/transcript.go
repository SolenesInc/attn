package sessionmonitor

import (
	"time"

	"github.com/victorarias/attn/internal/stepclock"
)

const (
	TranscriptQuietWindow = 1500 * time.Millisecond
)

const TranscriptPoll stepclock.Name = "transcript-poll"
