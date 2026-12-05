package crew

import (
	"fmt"
	"time"
)

type MailStartLedger struct {
	Stamps []time.Time
	Limit  int
	Window time.Duration
}

func (l MailStartLedger) Within(now time.Time) []time.Time {
	cutoff := now.Add(-l.Window)
	kept := make([]time.Time, 0, len(l.Stamps))
	for _, at := range l.Stamps {
		if at.After(cutoff) {
			kept = append(kept, at)
		}
	}
	return kept
}

func (l MailStartLedger) Allows(name string, now time.Time) ([]time.Time, error) {
	kept := l.Within(now)
	if l.Limit <= 0 {
		return kept, fmt.Errorf("mail-started sessions are turned off (crew.mail_start_limit=%d), so attn did not start a session for %s; start one yourself from the sidebar, or raise the limit", l.Limit, name)
	}
	if len(kept) >= l.Limit {
		return kept, fmt.Errorf("attn started %d sessions for %s without the user in the last %s, and the limit is %d (crew.mail_start_limit=%d, crew.mail_start_window_seconds=%d); attn did not start another. Start one yourself from the sidebar, or raise the limit",
			len(kept), name, l.Window, l.Limit, l.Limit, int(l.Window/time.Second))
	}
	return append(kept, now), nil
}
