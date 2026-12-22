package daemon

import "context"

// goHeld starts work the daemon begins on its own and holds the step clock until the work returns, so a test that
// settles the daemon waits for it. The work lets go with stepclock.LetGo(ctx) while it waits for something outside the
// daemon. Without a step clock the hold does nothing.
func (d *Daemon) goHeld(name string, work func(ctx context.Context)) {
	ctx, release := d.clock.HoldUnder(context.Background())
	if !d.life.Go(name, func() {
		defer release()
		work(ctx)
	}) {
		release()
	}
}

// spawnHeld is goHeld for work that runs only while this daemon is the home, under the home's context.
func (d *Daemon) spawnHeld(name string, work func(homeCtx context.Context)) {
	release := d.clock.Hold()
	if !d.home.Spawn(d, name, func(homeCtx context.Context) {
		defer release()
		work(homeCtx)
	}) {
		release()
	}
}
