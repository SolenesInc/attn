package supervise

import (
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"time"
)

type DesiredState string

const (
	DesiredRunning DesiredState = "running"
	DesiredStopped DesiredState = "stopped"
)

type Phase string

const (
	PhaseStarting  Phase = "starting"
	PhaseConnected Phase = "connected"
	PhaseBackoff   Phase = "backoff"
	PhaseStopped   Phase = "stopped"
	PhaseParked    Phase = "parked"
)

var RestartBackoff = []time.Duration{
	250 * time.Millisecond,
	500 * time.Millisecond,
	time.Second,
	2 * time.Second,
	4 * time.Second,
	8 * time.Second,
	16 * time.Second,
	30 * time.Second,
}

// Plugin starts take 20–30 ms on an idle machine. On a loaded desktop, four starts in a row passed 5 s and were killed before they connected. In a landing gate, a start took 25 s (2026-12-21).
const StartDeadline = 60 * time.Second

const DisconnectGrace = 5 * time.Second

const StableConnection = 60 * time.Second

const DefaultGiveUpAfter = 10

type Exit struct {
	At       time.Time
	ExitCode *int
	Signal   string
	Error    string
}

func (e Exit) String() string {
	detail := strings.TrimSpace(e.Error)
	if detail == "" && e.Signal != "" {
		detail = "signal " + e.Signal
	}
	if detail == "" && e.ExitCode != nil {
		detail = fmt.Sprintf("exit code %d", *e.ExitCode)
	}
	if detail == "" {
		detail = "process exited"
	}
	if e.At.IsZero() {
		return detail
	}
	return fmt.Sprintf("%s: %s", e.At.UTC().Format(time.RFC3339), detail)
}

type Snapshot struct {
	Desired        DesiredState
	Phase          Phase
	Generation     uint64
	Running        bool
	Connected      bool
	RestartAttempt int
	StartedAt      time.Time
	ConnectedAt    time.Time
	NextRestartAt  time.Time
	ParkedAt       time.Time
	LastExit       *Exit
}

type Park struct {
	ParkedAt       time.Time
	RestartAttempt int
	LastExit       *Exit
}

type Process interface {
	Wait() Exit
	Kill() error
}

type StartRequest struct {
	Name       string
	Generation uint64
	Log        io.Writer
}

type StartFunc func(StartRequest) (Process, error)

type Timer interface {
	Stop() bool
}

type TimerKind string

const (
	TimerRestart         TimerKind = "supervise-restart"
	TimerStartDeadline   TimerKind = "supervise-start-deadline"
	TimerDisconnectGrace TimerKind = "supervise-disconnect-grace"
	TimerStable          TimerKind = "supervise-stable"
)

type Clock interface {
	Now() time.Time
	AfterFunc(TimerKind, time.Duration, func()) Timer
}

type realClock struct{}

func (realClock) Now() time.Time { return time.Now() }
func (realClock) AfterFunc(_ TimerKind, delay time.Duration, fn func()) Timer {
	return time.AfterFunc(delay, fn)
}

type Options struct {
	Clock       Clock
	LogDir      string
	GiveUpAfter int
	OnChange    func(name string)
	OnGiveUp    func(name string, snapshot Snapshot)
	Logf        func(format string, args ...any)
	// ConnectedOnStart counts a child as connected once it starts, for children with no
	// connection to make, so only exits before StableConnection count against it.
	ConnectedOnStart bool
}

type child struct {
	name    string
	start   StartFunc
	desired DesiredState
	phase   Phase

	generation     uint64
	process        Process
	restartAttempt int
	startedAt      time.Time
	connectedAt    time.Time
	nextRestartAt  time.Time
	parkedAt       time.Time
	lastExit       *Exit
	overdue        string

	exited          chan struct{}
	restartTimer    Timer
	disconnectTimer Timer
	stabilityTimer  Timer
}

type Supervisor struct {
	mu          sync.Mutex
	children    map[string]*child
	clock       Clock
	logDir      string
	giveUpAfter int
	onChange    func(string)
	onGiveUp    func(string, Snapshot)
	logf        func(string, ...any)
	connected   bool
	shutdown    bool
	changed     chan struct{}
}

func New(opts Options) *Supervisor {
	clock := opts.Clock
	if clock == nil {
		clock = realClock{}
	}
	giveUpAfter := opts.GiveUpAfter
	if giveUpAfter == 0 {
		giveUpAfter = DefaultGiveUpAfter
	}
	logf := opts.Logf
	if logf == nil {
		logf = func(string, ...any) {}
	}
	return &Supervisor{
		children:    make(map[string]*child),
		clock:       clock,
		logDir:      opts.LogDir,
		giveUpAfter: giveUpAfter,
		onChange:    opts.OnChange,
		onGiveUp:    opts.OnGiveUp,
		logf:        logf,
		connected:   opts.ConnectedOnStart,
		changed:     make(chan struct{}),
	}
}

var ErrParked = errors.New("supervise: child is parked")

func (s *Supervisor) Ensure(name string, start StartFunc) error {
	return s.ensure(name, start, true)
}

func (s *Supervisor) EnsureUnlessParked(name string, start StartFunc) error {
	return s.ensure(name, start, false)
}

func (s *Supervisor) AdoptParked(name string, park Park) error {
	if err := validateName(name); err != nil {
		return err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.shutdown {
		return fmt.Errorf("supervise: supervisor is shut down, cannot adopt %q", name)
	}
	if s.children[name] != nil {
		return fmt.Errorf("supervise: child %q is already supervised, so a persisted park cannot be adopted onto it", name)
	}
	s.children[name] = &child{
		name:           name,
		desired:        DesiredRunning,
		phase:          PhaseParked,
		parkedAt:       park.ParkedAt,
		restartAttempt: park.RestartAttempt,
		lastExit:       copyExit(park.LastExit),
	}
	return nil
}

func (s *Supervisor) ensure(name string, start StartFunc, revive bool) error {
	if err := validateName(name); err != nil {
		return err
	}
	if start == nil {
		return fmt.Errorf("supervise: child %q needs a start function", name)
	}
	s.mu.Lock()
	if s.shutdown {
		s.mu.Unlock()
		return fmt.Errorf("supervise: supervisor is shut down, cannot start %q", name)
	}
	c := s.children[name]
	if c == nil {
		c = &child{name: name, start: start, desired: DesiredRunning, phase: PhaseStarting}
		s.children[name] = c
	} else {
		c.start = start
		c.desired = DesiredRunning
		if c.process != nil || c.restartTimer != nil {
			s.mu.Unlock()
			return nil
		}
		if c.phase == PhaseParked {
			if !revive {
				s.mu.Unlock()
				return ErrParked
			}
			c.restartAttempt = 0
		}
	}
	err := s.spawnLocked(c)
	parked, snapshot := c.phase == PhaseParked, snapshotOf(c)
	s.mu.Unlock()
	if parked {
		s.reportGiveUp(name, snapshot)
	}
	s.notify(name)
	return err
}

func (s *Supervisor) Restart(name string, start StartFunc) (uint64, error) {
	if err := validateName(name); err != nil {
		return 0, err
	}
	if start == nil {
		return 0, fmt.Errorf("supervise: child %q needs a start function", name)
	}
	s.mu.Lock()
	if s.shutdown {
		s.mu.Unlock()
		return 0, fmt.Errorf("supervise: supervisor is shut down, cannot restart %q", name)
	}
	c := s.children[name]
	if c == nil {
		c = &child{name: name}
		s.children[name] = c
	}
	c.start = start
	c.desired = DesiredRunning
	c.restartAttempt = 0
	c.connectedAt = time.Time{}
	c.parkedAt = time.Time{}
	stopTimer(&c.restartTimer)
	stopTimer(&c.disconnectTimer)
	stopTimer(&c.stabilityTimer)
	if previous, exited := c.process, c.exited; previous != nil {
		c.generation++
		c.phase = PhaseStarting
		generation := c.generation
		s.mu.Unlock()
		s.notify(name)
		_ = previous.Kill()
		<-exited
		s.mu.Lock()
		if s.shutdown || s.children[name] != c || c.generation != generation || c.desired != DesiredRunning {
			s.mu.Unlock()
			return 0, fmt.Errorf("supervise: %q was stopped while it restarted", name)
		}
		c.process = nil
	}
	err := s.spawnLocked(c)
	generation := c.generation
	s.mu.Unlock()
	s.notify(name)
	return generation, err
}

func (s *Supervisor) AwaitConnected(ctx context.Context, name string, generation uint64) error {
	for {
		s.mu.Lock()
		c := s.children[name]
		changed := s.changed
		var err error
		connected := false
		switch {
		case c == nil || c.desired != DesiredRunning:
			err = fmt.Errorf("%q was stopped before it connected", name)
		case c.generation != generation:
			err = fmt.Errorf("%q was restarted again before it connected", name)
		case c.phase == PhaseConnected:
			connected = true
		case c.process == nil:
			err = fmt.Errorf("%q exited before it connected: %s", name, c.lastExitDetail())
		}
		s.mu.Unlock()
		if connected || err != nil {
			return err
		}
		select {
		case <-changed:
		case <-ctx.Done():
			return fmt.Errorf("%q did not connect: %w", name, context.Cause(ctx))
		}
	}
}

func (s *Supervisor) Stop(name string) {
	s.mu.Lock()
	c := s.children[name]
	if c == nil {
		s.mu.Unlock()
		return
	}
	c.desired = DesiredStopped
	c.phase = PhaseStopped
	c.restartAttempt = 0
	c.generation++
	c.connectedAt = time.Time{}
	c.nextRestartAt = time.Time{}
	c.parkedAt = time.Time{}
	stopTimer(&c.restartTimer)
	stopTimer(&c.disconnectTimer)
	stopTimer(&c.stabilityTimer)
	process := c.process
	c.process = nil
	s.mu.Unlock()
	if process != nil {
		_ = process.Kill()
	}
	s.notify(name)
}

func (s *Supervisor) TerminateGeneration(name string, generation uint64) (bool, error) {
	s.mu.Lock()
	c := s.children[name]
	if c == nil || generation == 0 || generation != c.generation || c.desired != DesiredRunning || c.process == nil {
		s.mu.Unlock()
		return false, nil
	}
	process := c.process
	s.mu.Unlock()

	return true, process.Kill()
}

func (s *Supervisor) Shutdown() {
	s.mu.Lock()
	if s.shutdown {
		s.mu.Unlock()
		return
	}
	s.shutdown = true
	names := make([]string, 0, len(s.children))
	for name := range s.children {
		names = append(names, name)
	}
	s.mu.Unlock()
	for _, name := range names {
		s.Stop(name)
	}
}

func (s *Supervisor) NoteConnected(name string, generation uint64) bool {
	s.mu.Lock()
	c := s.children[name]
	if c == nil {
		s.mu.Unlock()
		return true
	}
	if generation == 0 || generation != c.generation || c.desired != DesiredRunning || c.process == nil {
		s.mu.Unlock()
		return false
	}
	s.connectLocked(c)
	s.mu.Unlock()
	s.notify(name)
	return true
}

func (s *Supervisor) connectLocked(c *child) {
	c.phase = PhaseConnected
	c.connectedAt = s.clock.Now()
	c.nextRestartAt = time.Time{}
	stopTimer(&c.disconnectTimer)
	stopTimer(&c.stabilityTimer)
	name, generation := c.name, c.generation
	c.stabilityTimer = s.clock.AfterFunc(TimerStable, StableConnection, func() {
		s.markStable(name, generation)
	})
}

func (s *Supervisor) NoteDisconnected(name string, generation uint64) {
	s.mu.Lock()
	c := s.children[name]
	if c == nil || generation != c.generation || c.desired != DesiredRunning || c.process == nil {
		s.mu.Unlock()
		return
	}
	c.phase = PhaseStarting
	c.connectedAt = time.Time{}
	stopTimer(&c.stabilityTimer)
	stopTimer(&c.disconnectTimer)
	capturedProcess := c.process
	capturedGeneration := c.generation
	c.disconnectTimer = s.clock.AfterFunc(TimerDisconnectGrace, DisconnectGrace, func() {
		s.connectionOverdue(name, capturedGeneration, capturedProcess, DisconnectGrace)
	})
	s.mu.Unlock()
	s.notify(name)
}

func (s *Supervisor) Snapshot(name string) (Snapshot, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	c := s.children[name]
	if c == nil {
		return Snapshot{}, false
	}
	return snapshotOf(c), true
}

func snapshotOf(c *child) Snapshot {
	snapshot := Snapshot{
		Desired:        c.desired,
		Phase:          c.phase,
		Generation:     c.generation,
		Running:        c.process != nil,
		Connected:      c.phase == PhaseConnected,
		RestartAttempt: c.restartAttempt,
		StartedAt:      c.startedAt,
		ConnectedAt:    c.connectedAt,
		NextRestartAt:  c.nextRestartAt,
		ParkedAt:       c.parkedAt,
	}
	snapshot.LastExit = copyExit(c.lastExit)
	return snapshot
}

func copyExit(from *Exit) *Exit {
	if from == nil {
		return nil
	}
	exit := *from
	if from.ExitCode != nil {
		code := *from.ExitCode
		exit.ExitCode = &code
	}
	return &exit
}

func (s *Supervisor) spawnLocked(c *child) error {
	c.generation++
	c.phase = PhaseStarting
	c.nextRestartAt = time.Time{}
	c.parkedAt = time.Time{}
	stopTimer(&c.restartTimer)
	generation := c.generation
	process, err := s.startChild(c, generation)
	if err != nil {
		exit := Exit{At: s.clock.Now(), Error: err.Error()}
		c.lastExit = &exit
		s.scheduleRestartLocked(c)
		return err
	}
	c.process = process
	c.overdue = ""
	c.startedAt = s.clock.Now()
	name := c.name
	stopTimer(&c.disconnectTimer)
	if s.connected {
		s.connectLocked(c)
	} else {
		c.disconnectTimer = s.clock.AfterFunc(TimerStartDeadline, StartDeadline, func() {
			s.connectionOverdue(name, generation, process, StartDeadline)
		})
	}
	exited := make(chan struct{})
	c.exited = exited
	go func(name string, generation uint64, process Process) {
		exit := process.Wait()
		s.processExited(name, generation, process, exit)
		close(exited)
	}(name, generation, process)
	return nil
}

func (s *Supervisor) startChild(c *child, generation uint64) (Process, error) {
	req := StartRequest{Name: c.name, Generation: generation}
	if file := s.openLog(c.name, generation); file != nil {
		defer func() { _ = file.Close() }()
		req.Log = file
	}
	return c.start(req)
}

func (s *Supervisor) openLog(name string, generation uint64) *os.File {
	if s.logDir == "" {
		return nil
	}
	if err := os.MkdirAll(s.logDir, 0o700); err != nil {
		s.logf("supervise: log dir %s: %v", s.logDir, err)
		return nil
	}
	path := filepath.Join(s.logDir, name+".log")
	file, err := os.OpenFile(path, os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0o600)
	if err != nil {
		s.logf("supervise: log file %s: %v", path, err)
		return nil
	}
	fmt.Fprintf(file, "\n=== %s starting %s generation %d ===\n", s.clock.Now().Format(time.RFC3339), name, generation)
	return file
}

func (s *Supervisor) processExited(name string, generation uint64, process Process, exit Exit) {
	s.mu.Lock()
	c := s.children[name]
	if c == nil || generation != c.generation || c.process != process {
		s.mu.Unlock()
		return
	}
	c.process = nil
	c.connectedAt = time.Time{}
	stopTimer(&c.disconnectTimer)
	stopTimer(&c.stabilityTimer)
	exit.At = s.clock.Now()
	if c.overdue != "" {
		exit.Error = c.overdue
	}
	c.lastExit = &exit
	if c.desired == DesiredRunning && !s.shutdown {
		s.scheduleRestartLocked(c)
	} else {
		c.phase = PhaseStopped
		c.nextRestartAt = time.Time{}
	}
	parked, snapshot := c.phase == PhaseParked, snapshotOf(c)
	s.mu.Unlock()
	if parked {
		s.reportGiveUp(name, snapshot)
	}
	s.notify(name)
}

func (s *Supervisor) scheduleRestartLocked(c *child) {
	stopTimer(&c.restartTimer)
	if s.giveUpAfter > 0 && c.restartAttempt >= s.giveUpAfter {
		c.phase = PhaseParked
		c.nextRestartAt = time.Time{}
		c.parkedAt = s.clock.Now()
		s.logf("supervise: giving up on %q after %d restarts with no stable connection; last exit: %s", c.name, c.restartAttempt, c.lastExitDetail())
		return
	}
	c.restartAttempt++
	index := c.restartAttempt - 1
	if index >= len(RestartBackoff) {
		index = len(RestartBackoff) - 1
	}
	delay := RestartBackoff[index]
	s.logf("supervise: %q generation %d ended: %s; restarting in %s", c.name, c.generation, c.lastExitDetail(), delay)
	c.phase = PhaseBackoff
	c.nextRestartAt = s.clock.Now().Add(delay)
	name := c.name
	capturedGeneration := c.generation
	c.restartTimer = s.clock.AfterFunc(TimerRestart, delay, func() {
		s.restart(name, capturedGeneration)
	})
}

func (s *Supervisor) restart(name string, generation uint64) {
	s.mu.Lock()
	c := s.children[name]
	if c == nil || generation != c.generation || c.desired != DesiredRunning || s.shutdown {
		s.mu.Unlock()
		return
	}
	c.restartTimer = nil
	_ = s.spawnLocked(c)
	parked, snapshot := c.phase == PhaseParked, snapshotOf(c)
	s.mu.Unlock()
	if parked {
		s.reportGiveUp(name, snapshot)
	}
	s.notify(name)
}

func (s *Supervisor) markStable(name string, generation uint64) {
	s.mu.Lock()
	c := s.children[name]
	if c == nil || generation != c.generation || c.phase != PhaseConnected {
		s.mu.Unlock()
		return
	}
	c.restartAttempt = 0
	c.stabilityTimer = nil
	s.mu.Unlock()
	s.notify(name)
}

func (s *Supervisor) connectionOverdue(name string, generation uint64, process Process, waited time.Duration) {
	s.mu.Lock()
	c := s.children[name]
	if c == nil || generation != c.generation || c.process != process || c.phase == PhaseConnected || c.desired != DesiredRunning {
		s.mu.Unlock()
		return
	}
	c.disconnectTimer = nil
	c.overdue = fmt.Sprintf("stopped after %s without a connection", waited)
	s.mu.Unlock()
	s.logf("supervise: %q generation %d went %s without a connection; stopping it", name, generation, waited)
	_ = process.Kill()
}

func (c *child) lastExitDetail() string {
	if c.lastExit == nil {
		return "no exit recorded"
	}
	return c.lastExit.String()
}

func (s *Supervisor) notify(name string) {
	s.mu.Lock()
	close(s.changed)
	s.changed = make(chan struct{})
	s.mu.Unlock()
	if s.onChange != nil {
		s.onChange(name)
	}
}

func (s *Supervisor) reportGiveUp(name string, snapshot Snapshot) {
	if s.onGiveUp != nil {
		s.onGiveUp(name, snapshot)
	}
}

func validateName(name string) error {
	if strings.TrimSpace(name) == "" {
		return errors.New("supervise: child name is required")
	}
	if name != filepath.Base(name) || name == "." || name == ".." || strings.ContainsRune(name, os.PathSeparator) {
		return fmt.Errorf("supervise: child name %q must be a plain file name", name)
	}
	return nil
}

func stopTimer(timer *Timer) {
	if *timer != nil {
		(*timer).Stop()
		*timer = nil
	}
}
