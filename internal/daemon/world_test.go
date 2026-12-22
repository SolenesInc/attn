package daemon_test

import (
	"context"
	"net"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"testing"
	"testing/synctest"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/faultpoint"
	"github.com/victorarias/attn/internal/harnesshost"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/testworld"
)

// A world starts its daemon as a program, the attn binary the test reaches only through sockets, its stepped clock and
// its pause points, unless its test is marked inProcess for one thing a program does not offer yet.
type world struct {
	*testworld.World
	need          need
	stack         *testworld.Stack
	cloud         *testworld.Cloud
	bubbled       bool
	unix          net.Listener
	ws            net.Listener
	diag          net.Listener
	daemon        *daemon.WireDaemon
	terms         *testworld.Terminals
	ptyHost       []string
	clock         daemonClock
	pauses        *testworld.Pauses
	ssh           *testworld.SSH
	diagHost      string
	diagPort      string
	running       bool
	startedIn2000 bool
	ending        bool
}

// need is what a test still needs that a daemon started as a program does not offer, so its worlds start the daemon
// inside the test process.
type need string

const (
	needsBubble        need = "the synctest bubble"
	needsHeldDaemon    need = "a stop or an advance while the test holds the daemon's work"
	needsClosedStore   need = "a stop that closes the store"
	needsFullSocket    need = "a connection that the test can fill"
	needsOwnDataFolder need = "a data folder that the program harness cannot serve"
	needsSteppedClock  need = "daemon timers and time readings on the stepped clock"
)

var inProcessNeeds sync.Map

// inProcess has every world the test and its subtests build start the daemon inside the test process, for n.
func inProcess(t testing.TB, n need) {
	t.Helper()
	inProcessNeeds.Store(t.Name(), n)
	t.Cleanup(func() { inProcessNeeds.Delete(t.Name()) })
}

func needOf(t testing.TB) need {
	n, _ := markOf(t, &inProcessNeeds).(need)
	return n
}

var endingTerminals sync.Map

// terminalsEndWithDaemon has every stop the test and its subtests make end the daemon's terminals too, as a reboot of
// the machine does. In process they always end with it.
func terminalsEndWithDaemon(t testing.TB) {
	t.Helper()
	endingTerminals.Store(t.Name(), true)
	t.Cleanup(func() { endingTerminals.Delete(t.Name()) })
}

var startingIn2000 sync.Map

// startsIn2000 has a daemon the test and its subtests start as a program begin at 2000-01-01T00:00Z, as every daemon in
// a synctest bubble does.
func startsIn2000(t testing.TB) {
	t.Helper()
	startingIn2000.Store(t.Name(), true)
	t.Cleanup(func() { startingIn2000.Delete(t.Name()) })
}

var advanceSteps sync.Map

// advancesInStepsOf has every advance the test and its subtests make of a daemon started as a program go step by step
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

// daemonClock is the stepped clock of the world's daemon: a stepclock.Clock inside the test process, or the clock hub
// of a daemon started as a program.
type daemonClock interface {
	Advance(time.Duration)
	Fire(stepclock.Name)
	FireEach(context.Context, stepclock.Name)
	Now() time.Time
	Wall() time.Time
	AwaitIdle(context.Context) bool
	AwaitTimer(context.Context, stepclock.Name) ([]string, bool)
	AwaitArmed(context.Context, stepclock.Name) bool
	AwaitDisarmed(context.Context, stepclock.Name) bool
	Armings() uint64
	AwaitArmedSince(context.Context, stepclock.Name, uint64) bool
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

func newWorldInLongestDataDir(t *testing.T, agents ...fakeagent.Harness) *world {
	t.Helper()
	w := &world{World: setWorldEnv(t, testworld.PrepareInLongestDataDir(t, testworld.AttnBinary(t), agents...))}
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
	inWorldOf(t, prepareWorld(t), needOf(t), nil, func(t *testing.T, w *world) {
		held := make(map[string]*testworld.Pause, len(points))
		for _, point := range points {
			held[point] = w.PauseAt(point)
		}
		w.start()
		script(t, w, held)
	})
}

func inCrewBubble(t *testing.T, script func(t *testing.T, w *world)) {
	t.Helper()
	w := &world{World: prepareWorld(t)}
	writeCrewHomes(t, w)
	inPreparedBubble(t, w.World, script)
}

// inPreparedBubble runs script in a started world: a daemon started as a program, or for a test marked inProcess, one
// inside a synctest bubble.
func inPreparedBubble(t *testing.T, prepared *testworld.World, script func(t *testing.T, w *world)) {
	t.Helper()
	inWorldOf(t, prepared, needOf(t), nil, func(t *testing.T, w *world) {
		w.start()
		script(t, w)
	})
}

// inBubbleWithFakeTerminals runs script in a started world whose daemon runs its terminals in fake terminals: a daemon
// started as a program on the fake PTY host, or for a test marked inProcess, one inside a synctest bubble.
func inBubbleWithFakeTerminals(t *testing.T, prepared *testworld.World, script func(t *testing.T, w *world)) {
	t.Helper()
	inWorldOf(t, prepared, needOf(t), testworld.NewTerminals, func(t *testing.T, w *world) {
		w.start()
		script(t, w)
	})
}

// inWorldOf runs script with an unstarted world of prepared: inside a synctest bubble when n names what the test needs
// in process, else for a daemon started as a program.
func inWorldOf(t *testing.T, prepared *testworld.World, n need, terminals func(testing.TB) *testworld.Terminals, script func(t *testing.T, w *world)) {
	t.Helper()
	if n == "" {
		w := &world{World: prepared}
		if terminals != nil {
			w.terms = terminals(t)
		}
		script(t, w)
		return
	}
	synctest.Test(t, func(t *testing.T) {
		bubbled := *prepared
		bubbled.T = t
		w := &world{World: &bubbled, need: n, bubbled: true}
		if terminals != nil {
			w.terms = terminals(t)
		}
		script(t, w)
	})
}

func (w *world) asProgram() bool {
	if w.need == "" {
		w.need = needOf(w.T)
	}
	return w.need == ""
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

func (w *world) startProgram() {
	w.T.Helper()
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

// now is the daemon's clock reading.
func (w *world) now() time.Time {
	w.T.Helper()
	if w.bubbled {
		return time.Now()
	}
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
	if w.clock == nil {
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

// settle waits until the daemon has done all it can without the test: in a bubble, until every goroutine in it is
// blocked; otherwise until it has read what each app connection sent, neither its held work nor the fake terminals
// hold its clock, and every app connection holds what the daemon sent it.
func (w *world) settle() {
	w.T.Helper()
	if w.bubbled {
		synctest.Wait()
		return
	}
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
	if !w.bubbled && w.cloud == nil {
		w.cloud = testworld.StartCloud(w.T)
		w.T.Setenv(config.CloudURLEnv, w.cloud.HomeURL)
	}
	if w.asProgram() {
		w.startProgram()
		return
	}
	w.listen()
	if !w.bubbled && w.clock == nil {
		w.clock = stepclock.New()
		w.LaunchClaudesPolling(w.clock)
		w.OnTranscriptWrite(w.readTranscripts)
		w.StampWith(w.clock.Wall)
		if w.terms != nil {
			w.terms.StampWith(w.clock.Wall)
		}
		testworld.EndEachSessionCostWindow(w.T, w.clock)
	}
	if w.pauses != nil {
		w.pauses.Reopen()
	}
	if !w.bubbled {
		w.T.Cleanup(func() { harnesshost.ReapDataDir(filepath.Dir(w.Socket)) })
	}
	if os.Getenv("ATTN_TEST_WIRE_ON_PTY_HOST") != "" && !w.bubbled && w.terms == nil {
		w.T.Cleanup(func() {
			w.StopCodexServers()
			ptyhost.ReapDataDir(filepath.Dir(w.Socket))
		})
	}
	stepped, _ := w.clock.(*stepclock.Clock)
	started, err := daemon.StartWireDaemonWithTerminals(w.Socket, w.unix, w.ws, w.diag, w.terms, !w.bubbled, stepped)
	if err != nil {
		w.T.Fatalf("start daemon: %v", err)
	}
	w.daemon = started
	w.running = true
	w.T.Cleanup(w.end)
}

// PauseAt holds the world's daemon the first time each run reaches the pause point name. A world can arm before
// w.start.
func (w *world) PauseAt(name string) *testworld.Pause {
	w.T.Helper()
	return w.armPause(name, false)
}

// PauseEvery holds the world's daemon each time it reaches the pause point name.
func (w *world) PauseEvery(name string) *testworld.Pause {
	w.T.Helper()
	return w.armPause(name, true)
}

// PassesOf tells the test each time the world's daemon passes the pause point name, without holding it there.
func (w *world) PassesOf(name string) <-chan struct{} {
	w.T.Helper()
	if w.asProgram() {
		return w.program().PassesOf(name)
	}
	return w.routedPauses(name).ArmPasses(w.T, name)
}

// EveryPassOf is PassesOf for a test that counts arrivals which can come together.
func (w *world) EveryPassOf(name string) <-chan struct{} {
	w.T.Helper()
	if w.asProgram() {
		return w.program().EveryPassOf(name)
	}
	return w.routedPauses(name).ArmEveryPass(w.T, name)
}

func (w *world) armPause(name string, every bool) *testworld.Pause {
	w.T.Helper()
	switch {
	case !w.asProgram():
		return w.routedPauses(name).Arm(w.T, name, every)
	case every:
		return w.program().PauseEvery(name)
	default:
		return w.program().PauseAt(name)
	}
}

func (w *world) routedPauses(name string) *testworld.Pauses {
	w.T.Helper()
	if w.pauses == nil {
		pauses := testworld.NewPauses()
		unroute, err := pausepoint.InProcess(pauses)
		if err != nil {
			w.T.Fatalf("arm pause point %q: %v", name, err)
		}
		w.pauses = pauses
		w.T.Cleanup(func() {
			w.end()
			unroute()
			pauses.FailUnreached()
		})
	}
	return w.pauses
}

func (w *world) listen() {
	w.T.Helper()
	if w.bubbled {
		unix, ws := newPipeListener(), newPipeListener()
		w.unix, w.ws, w.Dial, w.WSAddr = unix, ws, ws.dial, ws.Addr().String()
		w.DialUnix = func() (net.Conn, error) { return unix.dial(context.Background()) }
		return
	}
	unix, err := net.Listen("unix", w.Socket)
	if err != nil {
		w.T.Fatal(err)
	}
	ws, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		w.T.Fatal(err)
	}
	w.T.Setenv("ATTN_WS_PORT", strconv.Itoa(ws.Addr().(*net.TCPAddr).Port))
	w.unix, w.ws, w.WSAddr = unix, ws, ws.Addr().String()
	if w.diagHost != "" {
		w.listenForDiagnostics()
	}
	w.Dial = func(ctx context.Context) (net.Conn, error) {
		var dialer net.Dialer
		return dialer.DialContext(ctx, "tcp", ws.Addr().String())
	}
	w.DialUnix = func() (net.Conn, error) { return net.Dial("unix", w.Socket) }
}

func (w *world) listenForDiagnostics() {
	w.T.Helper()
	diag, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		w.T.Fatal(err)
	}
	w.diag, w.diagPort = diag, strconv.Itoa(diag.Addr().(*net.TCPAddr).Port)
	w.T.Setenv("ATTN_PPROF", net.JoinHostPort(w.diagHost, w.diagPort))
}

func (w *world) end() {
	if !w.running {
		return
	}
	if w.pauses != nil {
		w.pauses.Close()
	}
	if w.stack != nil {
		w.stack.ReleasePauses()
	}
	w.FinishLaunches()
	w.ending = true
	w.stop()
}

// stop stops the daemon once calls the agents already have in flight have landed. A daemon started as a program must not
// be held at a pause point then.
func (w *world) stop() {
	if !w.running {
		return
	}
	if w.stack != nil && !w.T.Failed() {
		w.settle()
	}
	w.running = false
	if w.stack != nil {
		if markOf(w.T, &endingTerminals) != nil && !w.ending {
			w.stack.Reboot()
		} else {
			w.stack.Stop()
		}
		return
	}
	if w.pauses != nil {
		w.pauses.Close()
	}
	if w.bubbled {
		synctest.Wait()
	}
	w.ClosePeers()
	if err := w.stopDaemon(); err != nil {
		w.T.Errorf("stop daemon: %v", err)
	}
	w.daemon = nil
	if w.T.Failed() {
		w.LogDaemonTail()
	}
}

func (w *world) stopDaemon() error {
	if w.bubbled {
		return w.daemon.Stop()
	}
	stopped := make(chan error, 1)
	d := w.daemon
	go func() { stopped <- d.Stop() }()
	guard := time.NewTimer(fakeagent.HangGuard)
	defer guard.Stop()
	select {
	case err := <-stopped:
		return err
	case <-guard.C:
	}
	w.T.Errorf("the daemon did not stop within %s; a timer on its stepped clock may hold it, so the world advances a day to finish", fakeagent.HangGuard)
	w.clock.Advance(24 * time.Hour)
	return <-stopped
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

// stopMidWork stops a daemon started as a program without settling first, while work it began still waits on the test.
func (w *world) stopMidWork() {
	w.T.Helper()
	w.running = false
	w.stack.Stop()
}

// advance moves the daemon clock by d. In a bubble, and for a daemon started as a program, the daemon settles before
// the clock moves and again after. A test that holds the daemon at a pause point moves the clock with elapse.
func (w *world) advance(d time.Duration) {
	w.T.Helper()
	switch {
	case w.bubbled:
		w.elapse(d)
		synctest.Wait()
	case w.stack != nil:
		w.settle()
		if step, ok := markOf(w.T, &advanceSteps).(time.Duration); ok {
			for ; d > step; d -= step {
				w.clock.Advance(step)
				w.settle()
			}
		}
		w.clock.Advance(d)
		w.settle()
	default:
		w.clock.Advance(d)
	}
}

// elapse moves the daemon clock by d without waiting for the work it makes due.
func (w *world) elapse(d time.Duration) {
	w.T.Helper()
	if !w.bubbled {
		w.clock.Advance(d)
		return
	}
	time.Sleep(d)
}

// closeWatchWindows closes each folder-watch window as soon as it opens, for the rest of the test.
func (w *world) closeWatchWindows() {
	w.T.Helper()
	w.stepped("closeWatchWindows")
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

// stepped fails a world in a bubble, whose daemon keeps the bubble's time instead of a stepped clock.
func (w *world) stepped(what string) {
	w.T.Helper()
	if w.bubbled {
		w.T.Fatalf("%s reads the stepped clock, which a world in a bubble does not have", what)
	}
}

// scheduleTickLimit is past the most schedule ticks any automation test waits for one outcome.
const scheduleTickLimit = 10

// tickSchedulesUntil ticks the automation schedule until done reports true after a tick. Each tick waits until the job
// runner is idle, moves the daemon clock one schedule tick and waits until the runner is idle again.
func (w *world) tickSchedulesUntil(what string, done func() bool) {
	w.T.Helper()
	w.stepped("tickSchedulesUntil")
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
	w.stepped("awaitJobsSettled")
	if w.stack != nil {
		w.stack.AwaitJobsSettled()
		return
	}
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	if !w.clock.AwaitIdle(ctx) {
		w.T.Fatalf("the job runner was still busy after %s", fakeagent.HangGuard)
	}
}

func (w *world) tickSchedulesUntilPaused(what string, pause *testworld.Pause) {
	w.T.Helper()
	w.stepped("tickSchedulesUntilPaused")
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

// awaitTimer waits for the daemon of a world outside a bubble to arm the timer named name after the last advance or awaitTimer.
func (w *world) awaitTimer(name stepclock.Name) {
	w.T.Helper()
	w.stepped("awaitTimer")
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	if seen, ok := w.clock.AwaitTimer(ctx, name); !ok {
		w.T.Fatalf("awaitTimer(%s): no such timer armed within %s; timers pending: %v", name, fakeagent.HangGuard, seen)
	}
}

// awaitDisarmed waits until the daemon no longer has a timer named name armed.
func (w *world) awaitDisarmed(name stepclock.Name) {
	w.T.Helper()
	w.stepped("awaitDisarmed")
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	if !w.clock.AwaitDisarmed(ctx, name) {
		w.T.Fatalf("awaitDisarmed(%s): still armed after %s", name, fakeagent.HangGuard)
	}
}

// passFirstTurnLimit ends the wait of a delegation whose agent reports no first turn. In a bubble the limit passes by
// itself once the test waits for the delegation.
func (w *world) passFirstTurnLimit() {
	w.T.Helper()
	if w.bubbled {
		return
	}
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
	w.stepped("awaitArmed")
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	if !w.clock.AwaitArmed(ctx, name) {
		w.T.Fatalf("awaitArmed(%s): no such timer armed within %s", name, fakeagent.HangGuard)
	}
}

type pipeListener struct {
	conns  chan net.Conn
	closed chan struct{}
	once   sync.Once
}

func newPipeListener() *pipeListener {
	return &pipeListener{conns: make(chan net.Conn), closed: make(chan struct{})}
}

func (l *pipeListener) Accept() (net.Conn, error) {
	select {
	case conn := <-l.conns:
		return conn, nil
	case <-l.closed:
		return nil, net.ErrClosed
	}
}

func (l *pipeListener) Close() error {
	l.once.Do(func() { close(l.closed) })
	return nil
}

func (l *pipeListener) Addr() net.Addr {
	return pipeAddr{}
}

func (l *pipeListener) dial(ctx context.Context) (net.Conn, error) {
	server, client := net.Pipe()
	select {
	case l.conns <- server:
		return client, nil
	case <-l.closed:
		return nil, net.ErrClosed
	case <-ctx.Done():
		return nil, ctx.Err()
	}
}

type pipeAddr struct{}

func (pipeAddr) Network() string { return "pipe" }
func (pipeAddr) String() string  { return "localhost" }

func (w *world) RefuseDatabaseCommits() func() {
	return w.stack.Refuse(faultpoint.DatabaseCommits)
}

func (w *world) RefuseSessionDirectoryReads() func() {
	return w.stack.Refuse(faultpoint.SessionDirectoryReads)
}
