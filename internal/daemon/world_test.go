package daemon_test

import (
	"context"
	"os"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/faultpoint"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/testworld"
)

// A world starts its daemon as a program, the attn binary the test reaches only through sockets, its stepped clock and
// its pause points.
type world struct {
	*testworld.World
	stack         *testworld.Stack
	cloud         *testworld.Cloud
	terms         *testworld.Terminals
	ptyHost       []string
	clock         testworld.DaemonClock
	ssh           *testworld.SSH
	diagHost      string
	diagPort      string
	running       bool
	startedIn2000 bool
	ending        bool
}

var endingTerminals sync.Map

// terminalsEndWithDaemon has every stop the test and its subtests make end the daemon's terminals too, as a reboot of
// the machine does.
func terminalsEndWithDaemon(t testing.TB) {
	t.Helper()
	endingTerminals.Store(t.Name(), true)
	t.Cleanup(func() { endingTerminals.Delete(t.Name()) })
}

var startingIn2000 sync.Map

// startsIn2000 has a daemon the test and its subtests start begin at 2000-01-01T00:00Z.
func startsIn2000(t testing.TB) {
	t.Helper()
	startingIn2000.Store(t.Name(), true)
	t.Cleanup(func() { startingIn2000.Delete(t.Name()) })
}

var advanceSteps sync.Map

// advancesInStepsOf has every advance the test and its subtests make go step by step
// and settle after each, so timers due within it fire in turn. Without it they all fire at its end.
func advancesInStepsOf(t testing.TB, step time.Duration) {
	t.Helper()
	advanceSteps.Store(t.Name(), step)
	t.Cleanup(func() { advanceSteps.Delete(t.Name()) })
}

func markOf(t testing.TB, marks *sync.Map) any {
	name := t.Name()
	for {
		if mark, ok := marks.Load(name); ok {
			return mark
		}
		parent, _, nested := strings.Cut(name, "/")
		if !nested {
			return nil
		}
		name = parent
	}
}

func newWorld(t testing.TB, agents ...fakeagent.Harness) *world {
	t.Helper()
	w := &world{World: prepareWorld(t, agents...)}
	w.start()
	return w
}

// newWorldServingDiagnostics starts a world whose daemon serves its diagnostics on host, at w.diagPort.
func newWorldServingDiagnostics(t testing.TB, host string, agents ...fakeagent.Harness) *world {
	t.Helper()
	w := &world{World: prepareWorld(t, agents...), diagHost: host}
	w.start()
	return w
}

func inBubble(t *testing.T, script func(t *testing.T, w *world)) {
	t.Helper()
	inPreparedBubble(t, prepareWorld(t), script)
}

// inBubbleHeldAt runs script in a world whose pause points are armed before its daemon starts.
func inBubbleHeldAt(t *testing.T, points []string, script func(t *testing.T, w *world, held map[string]*testworld.Pause)) {
	t.Helper()
	w := &world{World: prepareWorld(t)}
	held := make(map[string]*testworld.Pause, len(points))
	for _, point := range points {
		held[point] = w.PauseAt(point)
	}
	w.start()
	script(t, w, held)
}

func inCrewBubble(t *testing.T, script func(t *testing.T, w *world)) {
	t.Helper()
	w := &world{World: prepareWorld(t)}
	writeCrewHomes(t, w)
	inPreparedBubble(t, w.World, script)
}

// inPreparedBubble runs script in a started world of prepared.
func inPreparedBubble(t *testing.T, prepared *testworld.World, script func(t *testing.T, w *world)) {
	t.Helper()
	w := &world{World: prepared}
	w.start()
	script(t, w)
}

// inBubbleWithFakeTerminals runs script in a started world whose daemon runs its terminals on the fake PTY host.
func inBubbleWithFakeTerminals(t *testing.T, prepared *testworld.World, script func(t *testing.T, w *world)) {
	t.Helper()
	w := &world{World: prepared, terms: testworld.NewTerminals(t)}
	w.start()
	script(t, w)
}

func (w *world) program() *testworld.Stack {
	w.T.Helper()
	if w.stack == nil {
		w.stack = testworld.StackOf(w.World, testworld.AttnBinary(w.T))
		w.stack.InheritEnvironment()
		w.stack.AskAtEveryPoint()
		w.clock = w.stack.Clock()
		w.ssh = testworld.NewSSH(w.T)
		w.ssh.UseScripted(w.World)
	}
	return w.stack
}

// now is the daemon's clock reading.
func (w *world) now() time.Time {
	w.T.Helper()
	return w.clock.Now()
}

// advancePastScheduledRun steps one schedule tick past the next run the daemon named for an automation just applied, and
// returns when that run was due.
func (w *world) advancePastScheduledRun(applied protocol.AutomationDefinitionSummary) time.Time {
	w.T.Helper()
	due, err := time.Parse(time.RFC3339, protocol.Deref(applied.NextRunAt))
	if err != nil {
		w.T.Fatalf("automation %d names no next run: %v", applied.ID, err)
	}
	w.advance(due.Sub(w.now()) + daemon.AutomationScheduleTick)
	return due
}

// wall is the time the daemon and the world's fakes date events by.
func (w *world) wall() time.Time {
	if w.stack == nil {
		return time.Now()
	}
	return w.clock.Wall()
}

// span is a stretch of the clock that wall reads.
type span struct{ from, to time.Time }

// during runs act and answers when it ran. An act that ends before the daemon has done its part settles first.
func (w *world) during(act func()) span {
	w.T.Helper()
	from := w.wall()
	act()
	return span{from: from, to: w.wall()}
}

func (s span) holds(at time.Time) bool { return !at.Before(s.from) && !at.After(s.to) }

func (s span) String() string {
	return s.from.UTC().Format(time.RFC3339Nano) + " to " + s.to.UTC().Format(time.RFC3339Nano)
}

// settle waits until the daemon has done all it can without the test: until it has read what each app
// connection sent, neither its held work nor the fake terminals hold its clock, and every app connection holds what the
// daemon sent it.
func (w *world) settle() {
	w.T.Helper()
	w.SyncPeers()
	w.awaitJobsSettled()
	w.SyncPeers()
}

func prepareWorld(t testing.TB, agents ...fakeagent.Harness) *testworld.World {
	t.Helper()
	wrapper := ""
	if len(agents) > 0 {
		wrapper = testworld.AttnBinary(t)
	}
	return setWorldEnv(t, testworld.Prepare(t, wrapper, agents...))
}

func setWorldEnv(t testing.TB, prepared *testworld.World) *testworld.World {
	t.Helper()
	for _, pair := range prepared.Vars {
		key, value, _ := strings.Cut(pair, "=")
		t.Setenv(key, value)
	}
	return prepared
}

func (w *world) start() {
	w.T.Helper()
	testworld.RemoveTempDirsAfterTheDaemon(w.T)
	if w.cloud == nil {
		w.cloud = testworld.StartCloud(w.T)
		w.T.Setenv(config.CloudURLEnv, w.cloud.HomeURL)
	}
	if w.diagHost != "" {
		w.program().ServeDiagnostics(w.diagHost)
		w.diagPort = w.program().DiagnosticsPort()
	}
	vars := []string{
		sessionmonitor.EnvSubmitDelay + "=" + sessionmonitor.SubmitDelay.String(),
		sessionmonitor.EnvInputPlacementWindow + "=" + sessionmonitor.InputPlacementWindow.String(),
	}
	if checker := os.Getenv("ATTN_MODULE_CHECK_BIN"); checker != "" {
		vars = append(vars, "ATTN_MODULE_CHECK_BIN="+checker)
	}
	if w.terms != nil {
		if w.ptyHost == nil {
			w.ptyHost = w.terms.ServePTYHost(w.T, w.program().Clock().Hub)
		}
		vars = append(vars, w.ptyHost...)
	}
	if markOf(w.T, &startingIn2000) != nil && !w.startedIn2000 {
		w.startedIn2000 = true
		if err := w.program().Clock().Hub.Advance(context.Background(), time.Until(time.Date(2000, 1, 1, 0, 0, 0, 0, time.UTC))); err != nil {
			w.T.Fatalf("start the stepped clock in 2000: %v", err)
		}
	}
	w.program().StartUntilReady(vars...)
	if w.terms != nil {
		w.terms.DaemonListening(w.program().DaemonPID())
	}
	w.running = true
	w.T.Cleanup(w.end)
}

// PauseAt holds the world's daemon the first time each run reaches the pause point name. A world can arm before
// w.start.
func (w *world) PauseAt(name string) *testworld.Pause {
	w.T.Helper()
	return w.program().PauseAt(name)
}

// PauseEvery holds the world's daemon each time it reaches the pause point name.
func (w *world) PauseEvery(name string) *testworld.Pause {
	w.T.Helper()
	return w.program().PauseEvery(name)
}

// PassesOf tells the test each time the world's daemon passes the pause point name, without holding it there.
func (w *world) PassesOf(name string) <-chan struct{} {
	w.T.Helper()
	return w.program().PassesOf(name)
}

// EveryPassOf is PassesOf for a test that counts arrivals which can come together.
func (w *world) EveryPassOf(name string) <-chan struct{} {
	w.T.Helper()
	return w.program().EveryPassOf(name)
}

func (w *world) end() {
	if !w.running {
		return
	}
	w.stack.ReleasePauses()
	w.FinishLaunches()
	w.ending = true
	w.stop()
}

// stop stops the daemon once calls the agents already have in flight have landed. The daemon must not be held at a
// pause point then.
func (w *world) stop() {
	if !w.running {
		return
	}
	if !w.T.Failed() {
		w.settle()
	}
	w.running = false
	if markOf(w.T, &endingTerminals) != nil && !w.ending {
		w.stack.Reboot()
	} else {
		w.stack.Stop()
	}
}

func (w *world) restart() {
	w.T.Helper()
	w.stop()
	w.start()
}

// restartHoldingRevives restarts the daemon and holds it before it brings back the agents it lost, so they stay
// recoverable until the test releases the returned pause.
func (w *world) restartHoldingRevives() *testworld.Pause {
	w.T.Helper()
	w.stop()
	return w.startHoldingRevives()
}

func (w *world) startHoldingRevives() *testworld.Pause {
	w.T.Helper()
	held := w.PauseEvery(pausepoint.RecoverableAgentsReviving)
	w.start()
	held.Await()
	return held
}

// stopMidWork stops the daemon without settling first, while work it began still waits on the test.
func (w *world) stopMidWork() {
	w.T.Helper()
	w.running = false
	w.stack.Stop()
}

// advance moves the daemon clock by d. The daemon settles before the clock moves and again after. A test that holds the daemon at a pause point moves the clock with elapse.
func (w *world) advance(d time.Duration) {
	w.T.Helper()
	w.settle()
	if step, ok := markOf(w.T, &advanceSteps).(time.Duration); ok {
		for ; d > step; d -= step {
			w.clock.Advance(step)
			w.settle()
		}
	}
	w.clock.Advance(d)
	w.settle()
}

// elapse moves the daemon clock by d without waiting for the work it makes due.
func (w *world) elapse(d time.Duration) {
	w.T.Helper()
	w.clock.Advance(d)
}

// closeWatchWindows closes each folder-watch window as soon as it opens, for the rest of the test.
func (w *world) closeWatchWindows() {
	w.T.Helper()
	ctx, cancel := context.WithCancel(context.Background())
	done := make(chan struct{})
	go func() {
		defer close(done)
		for {
			if !w.clock.AwaitArmed(ctx, notebook.WatchDebounceTimer) {
				return
			}
			w.clock.Fire(notebook.WatchDebounceTimer)
		}
	}()
	w.T.Cleanup(func() {
		cancel()
		<-done
	})
}

// scheduleTickLimit is past the most schedule ticks any automation test waits for one outcome.
const scheduleTickLimit = 10

// tickSchedulesUntil ticks the automation schedule until done reports true after a tick. Each tick waits until the job
// runner is idle, moves the daemon clock one schedule tick and waits until the runner is idle again.
func (w *world) tickSchedulesUntil(what string, done func() bool) {
	w.T.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	awaitIdle := func() {
		w.T.Helper()
		if !w.clock.AwaitIdle(ctx) {
			w.T.Fatalf("%s: the job runner was still busy after %s", what, fakeagent.HangGuard)
		}
	}
	for range scheduleTickLimit {
		awaitIdle()
		w.clock.Advance(daemon.AutomationScheduleTick)
		awaitIdle()
		if done() {
			return
		}
	}
	w.T.Fatalf("%s: not after %d schedule ticks (scheduleTickLimit)", what, scheduleTickLimit)
}

// awaitJobsSettled waits until the job runner has no work in hand. A run is in hand until it has published its last
// task.changed fact, which comes after the task list already shows the run done.
func (w *world) awaitJobsSettled() {
	w.T.Helper()
	w.stack.AwaitJobsSettled()
}

func (w *world) tickSchedulesUntilPaused(what string, pause *testworld.Pause) {
	w.T.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	for range scheduleTickLimit {
		w.clock.Advance(daemon.AutomationScheduleTick)
		settled := make(chan struct{})
		go func() {
			w.clock.AwaitIdle(ctx)
			close(settled)
		}()
		if pause.AwaitBefore(settled) {
			return
		}
		if ctx.Err() != nil {
			w.T.Fatalf("%s: the job runner was still busy after %s", what, fakeagent.HangGuard)
		}
	}
	w.T.Fatalf("%s: not after %d schedule ticks (scheduleTickLimit)", what, scheduleTickLimit)
}

// readTranscripts fires every pending transcript poll without moving the clock and returns when their callbacks return.
// A poll another fire already took reads later, so tests assert what the read shows, not that it finished.
func (w *world) readTranscripts() { w.clock.Fire(sessionmonitor.TranscriptPoll) }

// awaitTimer waits for the daemon to arm the timer named name after the last advance or awaitTimer.
func (w *world) awaitTimer(name stepclock.Name) {
	w.T.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	if seen, ok := w.clock.AwaitTimer(ctx, name); !ok {
		w.T.Fatalf("awaitTimer(%s): no such timer armed within %s; timers pending: %v", name, fakeagent.HangGuard, seen)
	}
}

// awaitDisarmed waits until the daemon no longer has a timer named name armed.
func (w *world) awaitDisarmed(name stepclock.Name) {
	w.T.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	if !w.clock.AwaitDisarmed(ctx, name) {
		w.T.Fatalf("awaitDisarmed(%s): still armed after %s", name, fakeagent.HangGuard)
	}
}

// passFirstTurnLimit ends the wait of a delegation whose agent reports no first turn.
func (w *world) passFirstTurnLimit() {
	w.T.Helper()
	w.awaitArmed(daemon.DelegationFirstTurnTimer)
	w.clock.Fire(daemon.DelegationFirstTurnTimer)
}

// delegateWithoutFirstTurn delegates to an agent that reports no first turn, and returns once the wait for one is over.
func (w *world) delegateWithoutFirstTurn(cli *client.Client, request protocol.DelegateMessage) *protocol.DelegateResult {
	w.T.Helper()
	type answer struct {
		result *protocol.DelegateResult
		err    error
	}
	answers := make(chan answer, 1)
	go func() {
		result, err := cli.Delegate(request)
		answers <- answer{result, err}
	}()
	w.passFirstTurnLimit()
	delegated := <-answers
	if delegated.err != nil {
		w.T.Fatal(delegated.err)
	}
	return delegated.result
}

// awaitArmed waits until a timer named name is armed now, however long ago it was armed. It neither waits for nor moves
// the awaitTimer mark.
func (w *world) awaitArmed(name stepclock.Name) {
	w.T.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	if !w.clock.AwaitArmed(ctx, name) {
		w.T.Fatalf("awaitArmed(%s): no such timer armed within %s", name, fakeagent.HangGuard)
	}
}

func (w *world) RefuseDatabaseCommits() func() {
	return w.stack.Refuse(faultpoint.DatabaseCommits)
}

func (w *world) RefuseSessionDirectoryReads() func() {
	return w.stack.Refuse(faultpoint.SessionDirectoryReads)
}
