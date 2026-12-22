package daemon

import (
	"github.com/victorarias/attn/internal/stepclock"
	"os"
	"sync"
	"time"
)

// emptyDesktopGrace outlasts a launch picked from an empty desktop's launcher after the user moves on.
// Tests that cannot fake the clock shorten it with ATTN_EMPTY_DESKTOP_GRACE.
const emptyDesktopGrace = 30 * time.Second

type emptyDesktopRemoval struct {
	grace time.Duration
	mu    sync.Mutex
	timer stepclock.Timer
	due   time.Time
}

func emptyDesktopGraceFromEnv() time.Duration {
	if grace, err := time.ParseDuration(os.Getenv("ATTN_EMPTY_DESKTOP_GRACE")); err == nil && grace >= 0 {
		return grace
	}
	return emptyDesktopGrace
}

func (d *Daemon) desktopEmptied(at time.Time) {
	if !d.home.Active() {
		return
	}
	d.scheduleEmptyDesktopRemoval(at.Add(d.home.emptyDesktops.grace))
}

func (d *Daemon) stopEmptyDesktopRemoval() {
	r := &d.home.emptyDesktops
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.timer != nil {
		r.timer.Stop()
		r.timer = nil
	}
	r.due = time.Time{}
}

func (d *Daemon) scheduleEmptyDesktopRemoval(due time.Time) {
	if !d.home.Active() {
		return
	}
	r := &d.home.emptyDesktops
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.timer != nil {
		if !due.Before(r.due) {
			return
		}
		r.timer.Stop()
	}
	r.due = due
	r.timer = d.life.AfterFunc(d.clock, "removeEmptyDesktops", due.Sub(d.clock.Wall()), d.removeEmptyDesktops)
}

func (d *Daemon) removeEmptyDesktops() {
	r := &d.home.emptyDesktops
	r.mu.Lock()
	r.timer = nil
	r.mu.Unlock()
	if !d.home.Active() {
		return
	}
	profileIDs, next, err := d.store.RemoveEmptyDesktops(r.grace)
	if err != nil {
		d.logf("removing empty desktops: %v", err)
		return
	}
	for _, profileID := range profileIDs {
		d.publishArrangementChanged(profileID)
	}
	if !next.IsZero() {
		d.scheduleEmptyDesktopRemoval(next)
	}
}
