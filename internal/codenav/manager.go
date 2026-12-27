package codenav

import (
	"time"

	"github.com/victorarias/attn/internal/procreap"
	"github.com/victorarias/attn/internal/stepclock"
)

// shutdownGrace is how long a server has to exit after shutdown before it is
// killed. gopls exits on attn 12 to 19 ms after it is asked.
const shutdownGrace = 5 * time.Second

func Reap(clock *stepclock.Clock, reapDir string) []procreap.ReapResult {
	results := procreap.ReapDir(clock, reapDir, shutdownGrace)
	for _, result := range results {
		if result.Outcome == procreap.ReapSurvived || result.Path == "" {
			continue
		}
		_ = procreap.RemoveEntry(result.Path)
	}
	return results
}
