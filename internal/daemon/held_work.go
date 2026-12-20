package daemon

// goHeld starts work the daemon begins on its own and holds the step clock until the work returns, so a test that
// settles the daemon waits for it. Without a step clock the hold does nothing.
func (d *Daemon) goHeld(name string, work func()) {
	release := d.clock.Hold()
	if !d.life.Go(name, func() {
		defer release()
		work()
	}) {
		release()
	}
}
