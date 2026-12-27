package automation

import (
	"time"
)

func ScheduledOccurrenceKey(intended time.Time) string {
	return "scheduled:" + intended.UTC().Format(time.RFC3339)
}
