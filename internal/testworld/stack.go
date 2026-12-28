package testworld

import (
	"bufio"
	"bytes"
	"context"
	"errors"
	"fmt"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync/atomic"
	"syscall"
	"testing"
	"time"

	"github.com/fsnotify/fsnotify"

	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/stepclock"

	"github.com/victorarias/attn/internal/codenav"
	"github.com/victorarias/attn/internal/daemonctl"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harnesshost"
	"github.com/victorarias/attn/internal/plugins"
	"github.com/victorarias/attn/internal/procreap"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/ptyworker"
)

type Stack struct {
	*World
	DaemonDir           string
	binary              string
	daemon              *os.Process
	fileSizeLimitBlocks uint64
	exited              chan error
	pauses              *pauseSocket
	faults              *faults
	diag                *net.TCPListener
	diagHost            string
	clock               *stepclock.Hub
	wsListener          *net.TCPListener
	inherit             bool
	costWindowsKept     func()
	heldStopped         atomic.Bool
}

type stackSetup struct {
	harnesses       []fakeagent.Harness
	withoutAgentKit bool
	realClaude      string
	besideNotebooks bool
}

type StackOption func(*stackSetup)

func WithAgents(h ...fakeagent.Harness) StackOption {
	return func(s *stackSetup) { s.harnesses = append(s.harnesses, h...) }
}

// WithRealClaude runs the Claude Code at executable for every Claude session in the stack.
func WithRealClaude(executable string) StackOption {
	return func(s *stackSetup) { s.realClaude = executable }
}

func WithoutAgentKit() StackOption {
	return func(s *stackSetup) { s.withoutAgentKit = true }
}

// WithNotebooksBesideTheDataFolder keeps the machine's Notebooks outside its data folder, where a real machine keeps
// them. By default they lie inside it, where attn refuses every path anyway.
func WithNotebooksBesideTheDataFolder() StackOption {
	return func(s *stackSetup) { s.besideNotebooks = true }
}

func NewStack(t *testing.T, opts ...StackOption) *Stack {
	t.Helper()
	if testing.Short() {
		t.Skip("a stack test runs the built attn binary, which -short does not build")
	}
	RemoveTempDirsAfterTheDaemon(t)
	var setup stackSetup
	for _, opt := range opts {
		opt(&setup)
	}
	binary := AttnBinary(t)
	return StackOf(prepareIn(t, filepath.Join(worldDir(t), "data"), binary, setup), binary)
}

// StackOf runs the daemon of a prepared world as the attn binary, a program the test reaches only through its sockets,
// its clock and its pause points.
func StackOf(world *World, binary string) *Stack {
	t := world.T
	t.Helper()
	s := &Stack{World: world, binary: binary}
	s.clock = listenForClock(t, s.Dir)
	s.LaunchClaudesPolling(s.clock)
	s.appClosed = s.holdUntilDropped
	s.costWindowsKept = EndEachSessionCostWindow(t, s.clock)
	s.OnTranscriptWrite(s.readTranscripts)
	s.StampWith(s.clock.Wall)
	listener, err := net.ListenTCP("tcp", &net.TCPAddr{IP: net.ParseIP("127.0.0.1")})
	if err != nil {
		t.Fatal(err)
	}
	s.wsListener = listener
	t.Cleanup(func() { _ = listener.Close() })
	port := strconv.Itoa(listener.Addr().(*net.TCPAddr).Port)
	wsAddr := net.JoinHostPort("127.0.0.1", port)
	s.WSAddr = wsAddr
	s.Dial = func(ctx context.Context) (net.Conn, error) {
		var dialer net.Dialer
		return dialer.DialContext(ctx, "tcp", wsAddr)
	}
	s.DialUnix = func() (net.Conn, error) { return net.Dial("unix", s.Socket) }
	s.faults = listenForFaults(t, s.Dir)
	s.Vars = append(s.Vars,
		s.clock.Env(),
		s.faults.env(),
		"ATTN_WS_PORT="+port,
		"ATTN_PTY_SKIP_STARTUP_PROBE=1",
		"ATTN_MOCK_GH_URL=http://127.0.0.1:1",
	)
	t.Cleanup(s.reap)
	t.Cleanup(s.end)
	s.pauses = s.listenForPauses()
	s.UseSharedHostBinary(SharedHostBinary(t))
	return s
}

// InheritEnvironment starts the daemon with the variables the test process set: TestMain's ATTN_ ones under the variables the stack adds, and every one of the test's own, the world's
// among them, over them.
func (s *Stack) InheritEnvironment() {
	s.inherit = true
}

func (s *Stack) Start() {
	s.T.Helper()
	s.start()
}

// StartUntilReady starts the daemon with vars and returns once it signals ready, without connecting an app to it.
func (s *Stack) StartUntilReady(vars ...string) {
	s.T.Helper()
	s.launch(vars...)
}

func (s *Stack) StartCrashingAt(point string) {
	s.T.Helper()
	s.start("ATTN_CRASH_AT=" + point)
}

// CrashWhileStartingAt starts the daemon to be killed at point before it is ready, and waits for the kill.
func (s *Stack) CrashWhileStartingAt(point string) {
	s.T.Helper()
	s.pauses.Reopen()
	s.spawnProcess("ATTN_CRASH_AT=" + point)
	s.AwaitCrash()
}

func (s *Stack) DaemonPID() int { return s.daemon.Pid }

func (s *Stack) AwaitCrash() {
	s.T.Helper()
	if s.daemon == nil {
		s.T.Fatal("AwaitCrash: the stack's daemon is not running")
	}
	pid := s.daemon.Pid
	var err error
	select {
	case err = <-s.exited:
	case <-time.After(fakeagent.HangGuard):
		s.T.Errorf("attn daemon (pid %d) did not crash within %s", pid, fakeagent.HangGuard)
		s.Stop()
		s.T.FailNow()
	}
	s.ClosePeers()
	s.daemon, s.exited = nil, nil
	if killed(err) {
		return
	}
	s.LogDaemonTail()
	s.T.Fatalf("attn daemon (pid %d) exited with %v, want it killed by SIGKILL at its crash point", pid, err)
}

func killed(err error) bool {
	var exit *exec.ExitError
	if !errors.As(err, &exit) {
		return false
	}
	status, ok := exit.Sys().(syscall.WaitStatus)
	return ok && status.Signaled() && status.Signal() == syscall.SIGKILL
}

func (s *Stack) StartHeldAt(p *Pause) {
	s.T.Helper()
	s.launch()
	p.Await()
}

func (s *Stack) StartHeldBeforeReady(p *Pause) func() {
	s.T.Helper()
	s.pauses.Reopen()
	started := make(chan struct{})
	go func() {
		defer close(started)
		s.spawn()
	}()
	s.T.Cleanup(func() {
		s.pauses.Close()
		<-started
	})
	p.Await()
	return func() { <-started }
}

func (s *Stack) start(vars ...string) {
	s.T.Helper()
	s.launch(vars...)
	s.checkStarted()
}

// checkStarted connects an app the way the attn app does. A machine that dials its home answers it with the home's
// initial_state, or with home_unreachable until it reaches the home; either says this daemon is up.
func (s *Stack) checkStarted() {
	s.T.Helper()
	probe := s.Connect(s.appHello(), nil)
	first := AwaitEvent(probe, "initial_state or home_unreachable", func(e protocol.WebSocketEvent) bool {
		return e.Event == protocol.EventInitialState || e.Event == protocol.EventHomeUnreachable
	})
	for _, warning := range first.Warnings {
		if strings.HasPrefix(warning.Code, "pty_backend_") {
			s.T.Fatalf("the daemon started on a fallback PTY backend: %s: %s", warning.Code, warning.Message)
		}
	}
	probe.Close()
}

func (s *Stack) launch(vars ...string) {
	s.T.Helper()
	s.pauses.Reopen()
	s.spawn(vars...)
}

func (s *Stack) spawn(vars ...string) {
	s.T.Helper()
	line := s.spawnProcess(vars...)
	select {
	case text := <-line:
		if text != "ready" {
			s.failStart(fmt.Sprintf("signalled %q instead of ready", text))
		}
		s.heldStopped.Store(false)
	case <-time.After(fakeagent.HangGuard):
		s.failStart(fmt.Sprintf("was not ready within %s", fakeagent.HangGuard))
	}
}

// spawnProcess starts the daemon and yields the line it writes to its ready pipe, empty when it exits first.
func (s *Stack) spawnProcess(vars ...string) <-chan string {
	s.T.Helper()
	if s.daemon != nil {
		s.T.Fatal("Start: the stack's daemon is already running")
	}
	ready, signal, err := os.Pipe()
	if err != nil {
		s.T.Fatal(err)
	}
	stderr, err := os.OpenFile(s.stderrPath(), os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0o600)
	if err != nil {
		s.T.Fatal(err)
	}
	defer stderr.Close()
	name, args := s.daemonCommand()
	cmd := exec.Command(name, args...)
	cmd.Dir = s.DaemonDir
	cmd.Env = append(append(append(s.env(), s.pauses.env()...), vars...), "ATTN_DAEMON_READY_FD=3", "GOTRACEBACK=all")
	cmd.ExtraFiles = []*os.File{signal}
	file, err := s.wsListenerFile()
	if err != nil {
		s.T.Fatal(err)
	}
	defer file.Close()
	cmd.ExtraFiles = append(cmd.ExtraFiles, file)
	cmd.Env = append(cmd.Env, "ATTN_HARNESS_WS_LISTENER_FD=4")
	lifeline, holder, err := os.Pipe()
	if err != nil {
		s.T.Fatal(err)
	}
	cmd.ExtraFiles = append(cmd.ExtraFiles, lifeline)
	cmd.Env = append(cmd.Env, "ATTN_HARNESS_LIFELINE_FD=5")
	if s.diag != nil {
		diag, err := s.diag.File()
		if err != nil {
			s.T.Fatal(err)
		}
		defer diag.Close()
		cmd.ExtraFiles = append(cmd.ExtraFiles, diag)
		cmd.Env = append(cmd.Env, "ATTN_HARNESS_DIAG_LISTENER_FD=6", "ATTN_PPROF="+net.JoinHostPort(s.diagHost, s.DiagnosticsPort()))
	}
	cmd.Stdout, cmd.Stderr = stderr, stderr
	err = cmd.Start()
	signal.Close()
	lifeline.Close()
	if err != nil {
		holder.Close()
		s.T.Fatalf("start attn daemon: %v", err)
	}
	exited := make(chan error, 1)
	go func() {
		err := cmd.Wait()
		if killed(err) {
			s.heldStopped.Store(true)
		}
		holder.Close()
		exited <- err
	}()
	s.daemon, s.exited = cmd.Process, exited

	line := make(chan string, 1)
	go func() {
		defer ready.Close()
		text, _ := bufio.NewReader(ready).ReadString('\n')
		line <- strings.TrimSuffix(text, "\n")
	}()
	return line
}

func (s *Stack) failStart(reason string) {
	s.T.Helper()
	s.T.Errorf("attn daemon %s", reason)
	s.logPressure()
	_ = s.daemon.Signal(syscall.SIGQUIT)
	var exit error
	select {
	case exit = <-s.exited:
	case <-time.After(fakeagent.HangGuard):
		s.T.Errorf("attn daemon (pid %d) outlived SIGQUIT by %s", s.daemon.Pid, fakeagent.HangGuard)
		_ = s.daemon.Kill()
		exit = <-s.exited
	}
	s.T.Logf("attn daemon exited: %v", exit)
	s.daemon, s.exited = nil, nil
	s.LogDaemonTail()
	s.logStderr()
	s.T.FailNow()
}

func (s *Stack) stderrPath() string {
	return filepath.Join(s.Dir, "daemon.stderr")
}

func (s *Stack) logStderr() {
	s.T.Helper()
	stderr, _ := os.ReadFile(s.stderrPath())
	s.T.Logf("daemon.stderr:\n%s", boundedDiagnostic(string(stderr)))
}

func (s *Stack) end() {
	if s.daemon == nil {
		return
	}
	s.pauses.Close()
	s.FinishLaunches()
	s.Stop()
}

// Stop stops the daemon and keeps it stopped until Start: the stack's ssh machine refuses commands, so the redial a home
// sends as soon as its bridge closes cannot start the daemon first. A daemon that dies by SIGKILL is held the same way,
// and one that exits on its own is not. LetAHomeStart lifts the hold.
func (s *Stack) Stop() {
	if s.daemon == nil {
		return
	}
	s.heldStopped.Store(true)
	s.pauses.Close()
	s.ClosePeers()
	select {
	case err := <-s.exited:
		s.T.Errorf("attn daemon (pid %d) exited before Stop: %v", s.daemon.Pid, err)
	default:
		s.terminate()
	}
	s.daemon, s.exited = nil, nil
	if s.T.Failed() {
		s.LogDaemonTail()
		s.logStderr()
	}
}

// raceExitCode is what the race detector ends a program with, unless GORACE sets another.
const raceExitCode = 66

// RaceEnded reports whether the race detector ended the program whose Wait returned err.
func RaceEnded(err error) bool {
	var exit *exec.ExitError
	return errors.As(err, &exit) && exit.ExitCode() == raceExitCode
}

func (s *Stack) failOnRace(err error) {
	s.T.Helper()
	if RaceEnded(err) {
		s.T.Errorf("the race detector ended the attn daemon (pid %d)", s.daemon.Pid)
		s.logStderr()
	}
}

// LetAHomeStart lets a home's next dial start the stopped daemon over ssh, as it does on a real machine.
func (s *Stack) LetAHomeStart() { s.heldStopped.Store(false) }

func (s *Stack) terminate() {
	_ = s.daemon.Signal(syscall.SIGTERM)
	select {
	case err := <-s.exited:
		s.failOnRace(err)
	case <-time.After(fakeagent.HangGuard):
		s.T.Errorf("attn daemon (pid %d) outlived SIGTERM by %s", s.daemon.Pid, fakeagent.HangGuard)
		_ = s.daemon.Kill()
		<-s.exited
	}
}

func (s *Stack) env() []string {
	env := append(s.startingEnv(), RaceEnv...)
	if gogc, set := os.LookupEnv("GOGC"); set {
		env = append(env, "GOGC="+gogc)
	}
	if inSessions, set := os.LookupEnv(chatsInSessionsEnv); set {
		env = append(env, chatsInSessionsEnv+"="+inSessions)
	}
	if len(s.onPath) == 0 {
		return env
	}
	return append(env, "PATH="+strings.Join(append(slices.Clone(s.onPath), pathOf(env)), string(os.PathListSeparator)))
}

// chatsInSessionsEnv reaches the daemon from a test run that sets it, so that run keeps its chats in sessions.
const chatsInSessionsEnv = "ATTN_CHATS_IN_SESSIONS"

func (s *Stack) startingEnv() []string {
	var env []string
	for _, pair := range daemonctl.BirthEnv(os.Environ()) {
		if !strings.HasPrefix(pair, "ATTN_") {
			env = append(env, pair)
		}
	}
	if s.inherit {
		for _, pair := range setBetween(startEnv, runEnv) {
			if strings.HasPrefix(pair, "ATTN_") {
				env = append(env, pair)
			}
		}
		env = append(env, s.Vars[s.prepared:]...)
		return append(env, setBetween(runEnv, os.Environ())...)
	}
	return append(env, s.Vars...)
}

var startEnv, runEnv []string

// setBetween is each variable in after that before does not hold with the same value.
func setBetween(before, after []string) []string {
	var set []string
	for _, pair := range after {
		if !slices.Contains(before, pair) {
			set = append(set, pair)
		}
	}
	return set
}

func (s *Stack) reap() {
	if s.kit != nil {
		s.kit.StopCodexServers()
	}
	for _, r := range s.reapWorkers() {
		if r.Outcome != ptyworker.ReapRemoved && r.Outcome != ptyworker.ReapAlreadyGone {
			s.T.Errorf("PTY worker for session %s (pid %d) %s: %v", r.SessionID, r.WorkerPID, r.Outcome, r.Err)
		}
	}
	reaped := append(ptyhost.ReapDataDir(s.Dir), harnesshost.ReapDataDir(s.Dir)...)
	reaped = append(reaped, plugins.ReapRuntimeProcesses(stepclock.Process(), s.Dir)...)
	reaped = append(reaped, codenav.Reap(nil, filepath.Join(s.Dir, "code-navigation", "servers"))...)
	for _, r := range reaped {
		if r.Outcome != procreap.ReapTerminated && r.Outcome != procreap.ReapAlreadyGone {
			s.T.Errorf("process %s (pid %d) %s: %v", r.ID, r.PID, r.Outcome, r.Err)
		}
	}
}

func (s *Stack) reapWorkers() []ptyworker.ReapResult {
	ctx, reaped := context.WithCancel(context.Background())
	results := make(chan []ptyworker.ReapResult, 1)
	go func() {
		defer reaped()
		results <- ptyworker.ReapDataDir(s.Dir)
	}()
	for {
		if _, armed := s.clock.AwaitTimer(ctx, pty.KillDeadlineTimer); !armed {
			return <-results
		}
		s.Advance(workerKillDeadline)
	}
}

// AwaitLogged returns once daemon.log holds line. The daemon writes its log on a thread of its own, and a stop
// drops the lines still waiting there, so await the line before Stop.
func (s *Stack) AwaitLogged(line string) {
	s.T.Helper()
	watcher, err := fsnotify.NewWatcher()
	if err != nil {
		s.T.Fatal(err)
	}
	defer watcher.Close()
	path := filepath.Join(s.Dir, "daemon.log")
	if err := watcher.Add(path); err != nil {
		s.T.Fatal(err)
	}
	hung := time.After(fakeagent.HangGuard)
	for {
		log, err := os.ReadFile(path)
		if err != nil {
			s.T.Fatal(err)
		}
		if bytes.Contains(log, []byte(line)) {
			return
		}
		select {
		case <-watcher.Events:
		case err := <-watcher.Errors:
			s.T.Fatalf("watch daemon.log: %v", err)
		case <-hung:
			s.T.Fatalf("daemon.log has no %q after %s", line, fakeagent.HangGuard)
		}
	}
}

const workerKillDeadline = 10 * time.Second

func (s *Stack) AwaitStopped() {
	s.T.Helper()
	if s.daemon == nil {
		s.T.Fatal("AwaitStopped: the stack's daemon is not running")
	}
	select {
	case err := <-s.exited:
		s.ClosePeers()
		s.daemon, s.exited = nil, nil
		var exited *exec.ExitError
		if err != nil {
			if !errors.As(err, &exited) {
				s.T.Fatalf("daemon exited unexpectedly: %v", err)
			}
			status, ok := exited.Sys().(syscall.WaitStatus)
			if !ok || !status.Signaled() || status.Signal() != syscall.SIGTERM {
				s.T.Fatalf("daemon exited unexpectedly: %v", err)
			}
		}
	case <-time.After(fakeagent.HangGuard):
		s.T.Fatalf("daemon did not stop within %s", fakeagent.HangGuard)
	}
}

// holdUntilDropped has the next settle wait until the daemon has dropped the app connection that came from address.
func (s *Stack) holdUntilDropped(address string) {
	if s.daemon != nil {
		s.clock.HoldUntilReceived("the daemon dropping the app connection from "+address, s.daemon.Pid, stepclock.AppDropped(address))
	}
}
