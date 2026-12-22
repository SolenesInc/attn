package server

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"os"
	"strings"
	"sync"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
)

var ErrSwapDeferred = errors.New("server: swap deferred")

type Spec struct {
	Binary     string
	Version    string
	ConfigHash string
}

type RestartState struct {
	Requested bool
	Swapping  bool
	ForceAt   time.Time
	Refusal   string
	RefusedOn string
}

func ProfileKey(profile string) string {
	sum := sha256.Sum256([]byte(profile))
	return hex.EncodeToString(sum[:4])
}

func TerminalID(prefix, profile string) harness.TerminalID {
	return harness.TerminalID(prefix + ProfileKey(profile))
}

func Digest(parts ...string) string {
	sum := sha256.Sum256([]byte(strings.Join(parts, "\x00")))
	return hex.EncodeToString(sum[:])
}

func ReadConfigHash(path string) (string, error) {
	raw, err := os.ReadFile(path)
	if errors.Is(err, os.ErrNotExist) {
		return "", nil
	}
	if err != nil {
		return "", err
	}
	return strings.TrimSpace(string(raw)), nil
}

func WriteConfigHash(path, hash string) error {
	return os.WriteFile(path, []byte(hash), 0o600)
}

func LastLine(text string) string {
	lines := strings.Split(strings.TrimSpace(text), "\n")
	return strings.TrimSpace(lines[len(lines)-1])
}

type Instance[T any] struct {
	Profile  string
	Terminal harness.TerminalID
	State    T
	EnsureMu sync.Mutex

	mu        sync.Mutex
	gen       uint64
	cancel    context.CancelCauseFunc
	leases    int
	draining  bool
	drainDone chan struct{}
	connected bool
	applied   Spec
	exited    chan struct{}
	failedAt  time.Time
	failedErr error
	restart   RestartState
	forceNow  bool
}

func (i *Instance[T]) Connect(cause error, applied Spec) uint64 {
	i.mu.Lock()
	defer i.mu.Unlock()
	return i.advanceLocked(cause, applied)
}

func (i *Instance[T]) Advance(parent context.Context, cause error, applied Spec) (uint64, context.Context) {
	i.mu.Lock()
	defer i.mu.Unlock()
	gen := i.advanceLocked(cause, applied)
	ctx, cancel := context.WithCancelCause(parent)
	i.cancel = cancel
	return gen, ctx
}

func (i *Instance[T]) advanceLocked(cause error, applied Spec) uint64 {
	if i.cancel != nil {
		i.cancel(cause)
		i.cancel = nil
	}
	i.gen++
	i.connected = true
	i.applied = applied
	i.failedAt, i.failedErr = time.Time{}, nil
	return i.gen
}

func (i *Instance[T]) CancelGeneration(cause error) {
	i.mu.Lock()
	defer i.mu.Unlock()
	if i.cancel != nil {
		i.cancel(cause)
		i.cancel = nil
	}
}

func (i *Instance[T]) Clear(cause error) {
	i.mu.Lock()
	defer i.mu.Unlock()
	i.connected = false
	i.applied = Spec{}
	if i.cancel != nil {
		i.cancel(cause)
		i.cancel = nil
	}
}

func (i *Instance[T]) Gen() uint64 {
	i.mu.Lock()
	defer i.mu.Unlock()
	return i.gen
}

func (i *Instance[T]) IsGen(gen uint64) bool {
	i.mu.Lock()
	defer i.mu.Unlock()
	return i.gen == gen
}

func (i *Instance[T]) Connected() bool {
	i.mu.Lock()
	defer i.mu.Unlock()
	return i.connected
}

func (i *Instance[T]) Applied() Spec {
	i.mu.Lock()
	defer i.mu.Unlock()
	return i.applied
}

func (i *Instance[T]) SetApplied(applied Spec) {
	i.mu.Lock()
	defer i.mu.Unlock()
	i.applied = applied
}

func (i *Instance[T]) UpdateApplied(fn func(*Spec)) {
	i.mu.Lock()
	defer i.mu.Unlock()
	fn(&i.applied)
}

func (i *Instance[T]) AcquireLease(onZero func()) func() {
	for {
		i.mu.Lock()
		if !i.draining {
			i.leases++
			i.mu.Unlock()
			return i.releaseLeaseFunc(onZero)
		}
		done := i.drainDone
		i.mu.Unlock()
		<-done
	}
}

func (i *Instance[T]) TryAcquireLease(onZero func()) (func(), bool) {
	i.mu.Lock()
	if i.draining {
		i.mu.Unlock()
		return nil, false
	}
	i.leases++
	i.mu.Unlock()
	return i.releaseLeaseFunc(onZero), true
}

func (i *Instance[T]) releaseLeaseFunc(onZero func()) func() {
	return sync.OnceFunc(func() {
		i.mu.Lock()
		i.leases--
		zero := i.leases == 0
		i.mu.Unlock()
		if zero && onZero != nil {
			onZero()
		}
	})
}

func (i *Instance[T]) HasLeases() bool {
	i.mu.Lock()
	defer i.mu.Unlock()
	return i.leases > 0
}

type drainOutcome uint8

const (
	drainAcquired drainOutcome = iota
	drainDeferredLease
	drainSkipped
	drainRetry
)

func (i *Instance[T]) tryAcquireSwapDrain(now bool, applied Spec, restart RestartState) drainOutcome {
	i.mu.Lock()
	defer i.mu.Unlock()
	if !i.connected {
		return drainSkipped
	}
	if !now && i.leases > 0 {
		return drainDeferredLease
	}
	if i.applied != applied || i.restart != restart {
		return drainRetry
	}
	i.draining = true
	i.drainDone = make(chan struct{})
	return drainAcquired
}

func (i *Instance[T]) beginIdleDrain() bool {
	i.mu.Lock()
	defer i.mu.Unlock()
	if i.leases > 0 || i.draining {
		return false
	}
	i.draining = true
	i.drainDone = make(chan struct{})
	return true
}

func (i *Instance[T]) endDrain() {
	i.mu.Lock()
	done := i.drainDone
	i.draining = false
	i.drainDone = nil
	i.mu.Unlock()
	if done != nil {
		close(done)
	}
}

func (i *Instance[T]) Drifted(desired Spec) bool {
	i.mu.Lock()
	defer i.mu.Unlock()
	return drifted(i.applied, desired)
}

func drifted(applied, desired Spec) bool {
	if desired.ConfigHash != "" && applied.ConfigHash != "" && desired.ConfigHash != applied.ConfigHash {
		return true
	}
	if desired.Binary != "" && applied.Binary != "" && desired.Binary != applied.Binary {
		return true
	}
	if desired.Version != "" && applied.Version != "" && desired.Version != applied.Version {
		return true
	}
	return false
}

func (i *Instance[T]) CooledDown(limit time.Duration, now time.Time) (time.Duration, error) {
	i.mu.Lock()
	defer i.mu.Unlock()
	if i.failedErr == nil {
		return 0, nil
	}
	elapsed := now.Sub(i.failedAt)
	if elapsed >= limit {
		return 0, nil
	}
	return elapsed, i.failedErr
}

func (i *Instance[T]) RecordStartFailure(now time.Time, err error) {
	i.mu.Lock()
	defer i.mu.Unlock()
	i.failedAt, i.failedErr = now, err
}

func (i *Instance[T]) ExitSignal() <-chan struct{} {
	i.mu.Lock()
	defer i.mu.Unlock()
	if i.exited == nil {
		i.exited = make(chan struct{})
	}
	return i.exited
}

func (i *Instance[T]) MarkExited() {
	i.mu.Lock()
	defer i.mu.Unlock()
	if i.exited != nil {
		close(i.exited)
		i.exited = nil
	}
}

func (i *Instance[T]) Restart() RestartState {
	i.mu.Lock()
	defer i.mu.Unlock()
	return i.restart
}

func (i *Instance[T]) Observed() (Spec, RestartState) {
	i.mu.Lock()
	defer i.mu.Unlock()
	return i.applied, i.restart
}

func (i *Instance[T]) SetForceAt(at time.Time) {
	i.mu.Lock()
	defer i.mu.Unlock()
	i.restart.ForceAt = at
}

func (i *Instance[T]) ClearRequested() {
	i.mu.Lock()
	defer i.mu.Unlock()
	i.restart.Requested = false
}

func (i *Instance[T]) RecordRefusal(refusedOn string, err error) {
	i.mu.Lock()
	defer i.mu.Unlock()
	i.restart.Refusal = LastLine(err.Error())
	i.restart.RefusedOn = refusedOn
	i.restart.Requested = false
}

func (i *Instance[T]) ClearRefusal(refusedOn string) {
	i.mu.Lock()
	defer i.mu.Unlock()
	if refusedOn == "" || i.restart.RefusedOn == refusedOn {
		i.restart.Refusal = ""
		i.restart.RefusedOn = ""
	}
}

type AdoptOutcome uint8

const (
	AdoptRestart AdoptOutcome = iota
	AdoptNeedsProbe
	AdoptReady
)

type EnsureOps[T any] struct {
	AlreadyConnected func(inst *Instance[T]) bool
	Adopt            func(ctx context.Context, inst *Instance[T], running bool) (AdoptOutcome, error)
	Start            func(ctx context.Context, inst *Instance[T]) error
	Probe            func(ctx context.Context, inst *Instance[T]) (ready bool, err error)
	FormatCooldown   func(inst *Instance[T], elapsed time.Duration, err error) error
	FormatExited     func(inst *Instance[T], lastErr error) error
	FormatTimeout    func(inst *Instance[T], lastErr error) error
	OnProbeFailed    func(inst *Instance[T], running bool, err error)
	AcquireLease     bool
}

type SupervisorConfig[T any] struct {
	Name           string
	TerminalPrefix string
	Host           harness.Host
	Terminals      harness.HostTerminals
	Clock          harness.Clock
	StopGrace      time.Duration
	StartTimeout   time.Duration
	StartCooldown  time.Duration
	PollInterval   time.Duration
	IdlePausePoint string
	ExitPausePoint string

	NewState       func(inst *Instance[T]) T
	Desired        func(profile string) (Spec, bool)
	IsQuiet        func(inst *Instance[T]) bool
	IsNeeded       func(inst *Instance[T]) bool
	ShouldRestart  func(inst *Instance[T], applied, desired Spec, restart RestartState) bool
	PrepareSwap    func(inst *Instance[T], desired Spec, now bool) (any, error)
	Swap           func(inst *Instance[T], desired Spec, now bool, prepared any) (after func(), err error)
	StopIdle       func(ctx context.Context, inst *Instance[T]) error
	OnExit         func(ctx context.Context, inst *Instance[T]) (after func())
	RefusalKey     func(desired Spec) string
	OnStateChanged func(profile string)
}

type Supervisor[T any] struct {
	cfg SupervisorConfig[T]

	mu        sync.Mutex
	instances map[string]*Instance[T]
}

func NewSupervisor[T any](cfg SupervisorConfig[T]) *Supervisor[T] {
	return &Supervisor[T]{
		cfg:       cfg,
		instances: map[string]*Instance[T]{},
	}
}

func (s *Supervisor[T]) now() time.Time {
	if s.cfg.Clock != nil {
		return s.cfg.Clock.Now()
	}
	return time.Now()
}

func (s *Supervisor[T]) Instance(profile string) *Instance[T] {
	s.mu.Lock()
	defer s.mu.Unlock()
	inst := s.instances[profile]
	if inst == nil {
		inst = &Instance[T]{
			Profile:  profile,
			Terminal: TerminalID(s.cfg.TerminalPrefix, profile),
		}
		if s.cfg.NewState != nil {
			inst.State = s.cfg.NewState(inst)
		}
		s.instances[profile] = inst
	}
	return inst
}

func (s *Supervisor[T]) Get(profile string) *Instance[T] {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.instances[profile]
}

func (s *Supervisor[T]) ByTerminal(t harness.TerminalID) *Instance[T] {
	s.mu.Lock()
	defer s.mu.Unlock()
	for _, inst := range s.instances {
		if inst.Terminal == t {
			return inst
		}
	}
	return nil
}

func (s *Supervisor[T]) Profiles() []string {
	s.mu.Lock()
	defer s.mu.Unlock()
	profiles := make([]string, 0, len(s.instances))
	for profile := range s.instances {
		profiles = append(profiles, profile)
	}
	return profiles
}

func (s *Supervisor[T]) All() []*Instance[T] {
	s.mu.Lock()
	defer s.mu.Unlock()
	out := make([]*Instance[T], 0, len(s.instances))
	for _, inst := range s.instances {
		out = append(out, inst)
	}
	return out
}

func (s *Supervisor[T]) RunsTerminal(t harness.TerminalID) bool {
	return strings.HasPrefix(string(t), s.cfg.TerminalPrefix)
}

func (s *Supervisor[T]) Running(ctx context.Context, t harness.TerminalID) bool {
	if _, live := s.cfg.Terminals.Live(ctx)[t]; !live {
		return false
	}
	if info, supported, err := s.cfg.Terminals.Info(ctx, t); supported {
		return err == nil && info.Running
	}
	return true
}

func (s *Supervisor[T]) AcquireLease(profile string) func() {
	return s.AcquireLeaseOn(s.Instance(profile))
}

func (s *Supervisor[T]) AcquireLeaseOn(inst *Instance[T]) func() {
	profile := inst.Profile
	return inst.AcquireLease(func() {
		if s.cfg.StopIdle != nil {
			s.IdleSoon(profile)
		}
		s.ReconcileWhenQuiet(profile)
	})
}

func (s *Supervisor[T]) Ensure(ctx context.Context, profile string, ops EnsureOps[T]) (*Instance[T], func(), error) {
	noop := func() {}
	inst := s.Instance(profile)
	inst.EnsureMu.Lock()
	defer inst.EnsureMu.Unlock()
	if ops.AlreadyConnected != nil && ops.AlreadyConnected(inst) {
		if ops.AcquireLease {
			return inst, s.AcquireLeaseOn(inst), nil
		}
		return inst, noop, nil
	}
	running := s.Running(ctx, inst.Terminal)
	outcome := AdoptRestart
	if ops.Adopt != nil {
		var err error
		outcome, err = ops.Adopt(ctx, inst, running)
		if err != nil {
			return nil, noop, err
		}
	} else if running {
		s.cfg.Terminals.Adopt(ctx, inst.Terminal)
		outcome = AdoptNeedsProbe
	}
	if outcome == AdoptRestart {
		if s.cfg.StartCooldown > 0 {
			if elapsed, err := inst.CooledDown(s.cfg.StartCooldown, s.now()); err != nil {
				if ops.FormatCooldown != nil {
					return nil, noop, ops.FormatCooldown(inst, elapsed, err)
				}
				return nil, noop, err
			}
		}
		if err := ops.Start(ctx, inst); err != nil {
			return nil, noop, err
		}
	}
	if outcome != AdoptReady {
		err := s.PollReady(ctx, inst, s.cfg.StartTimeout,
			func() (bool, error) { return ops.Probe(ctx, inst) },
			func(lastErr error) error {
				if ops.FormatExited != nil {
					return ops.FormatExited(inst, lastErr)
				}
				return fmt.Errorf("%s of profile %s exited before answering: %w", s.cfg.Name, inst.Profile, lastErr)
			},
			func(lastErr error) error {
				if ops.FormatTimeout != nil {
					return ops.FormatTimeout(inst, lastErr)
				}
				return fmt.Errorf("%s of profile %s did not answer within %s: %w", s.cfg.Name, inst.Profile, s.cfg.StartTimeout, lastErr)
			},
		)
		if err != nil {
			stillRunning := s.Running(ctx, inst.Terminal)
			if !stillRunning && s.cfg.StartCooldown > 0 {
				inst.RecordStartFailure(s.now(), err)
			}
			if ops.OnProbeFailed != nil {
				ops.OnProbeFailed(inst, stillRunning, err)
			}
			return nil, noop, err
		}
	}
	if ops.AcquireLease {
		return inst, s.AcquireLeaseOn(inst), nil
	}
	return inst, noop, nil
}

func (s *Supervisor[T]) PollReady(
	ctx context.Context,
	inst *Instance[T],
	timeout time.Duration,
	probe func() (ready bool, err error),
	onExited func(lastErr error) error,
	onTimeout func(lastErr error) error,
) error {
	pollInterval := s.cfg.PollInterval
	if pollInterval <= 0 {
		pollInterval = defaultPollInterval
	}
	deadline := s.now().Add(timeout)
	for {
		ready, err := probe()
		if ready {
			return err
		}
		if ctx.Err() != nil {
			return ctx.Err()
		}
		if timeout > 0 && s.now().After(deadline) {
			return onTimeout(err)
		}
		if !s.Running(ctx, inst.Terminal) {
			return onExited(err)
		}
		timer := time.NewTimer(pollInterval)
		select {
		case <-ctx.Done():
			timer.Stop()
			return ctx.Err()
		case <-timer.C:
		}
	}
}

func (s *Supervisor[T]) TerminalExited(t harness.TerminalID, e harness.Exited) {
	inst := s.ByTerminal(t)
	var after func()
	func() {
		if inst != nil {
			inst.MarkExited()
			inst.EnsureMu.Lock()
			defer inst.EnsureMu.Unlock()
		}
		ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
		defer cancel()
		if s.Running(ctx, t) {
			return
		}
		if err := s.cfg.Terminals.RemoveExited(ctx, t, e); err != nil {
			s.cfg.Host.Logf("%s: remove the exited server terminal %s: %v", s.cfg.Name, t, err)
		}
		if inst != nil && s.cfg.OnExit != nil {
			after = s.cfg.OnExit(ctx, inst)
		}
		if s.cfg.ExitPausePoint != "" {
			pausepoint.At(s.cfg.ExitPausePoint)
		}
	}()
	if after != nil {
		after()
	}
}

func (s *Supervisor[T]) IdleSoon(profile string) {
	if profile == "" || s.cfg.StopIdle == nil {
		return
	}
	s.cfg.Host.Life().Go(s.cfg.Name+"Idle", func() { s.ReleaseIfIdle(profile) })
}

func (s *Supervisor[T]) ReleaseIfIdle(profile string) {
	inst := s.Get(profile)
	if inst == nil || s.cfg.StopIdle == nil {
		return
	}
	inst.EnsureMu.Lock()
	defer inst.EnsureMu.Unlock()
	if s.cfg.IsNeeded != nil && s.cfg.IsNeeded(inst) {
		return
	}
	if s.cfg.IdlePausePoint != "" {
		defer pausepoint.At(s.cfg.IdlePausePoint)
	}
	if !inst.beginIdleDrain() {
		return
	}
	defer inst.endDrain()
	if s.cfg.IsNeeded != nil && s.cfg.IsNeeded(inst) {
		return
	}
	grace := s.cfg.StopGrace
	if grace <= 0 {
		grace = 5 * time.Second
	}
	ctx, cancel := context.WithTimeout(context.Background(), grace)
	defer cancel()
	if !s.Running(ctx, inst.Terminal) {
		return
	}
	if err := s.cfg.StopIdle(ctx, inst); err != nil {
		s.cfg.Host.Logf("%s: stop the server of profile %s: %v", s.cfg.Name, inst.Profile, err)
	}
}

func (s *Supervisor[T]) StopProcess(inst *Instance[T], grace time.Duration, forget func()) {
	if forget != nil {
		defer forget()
	}
	if grace <= 0 {
		grace = s.cfg.StopGrace
	}
	exited := inst.ExitSignal()
	ctx := context.Background()
	info, supported, err := s.cfg.Terminals.Info(ctx, inst.Terminal)
	if !supported {
		s.cfg.Host.Logf("%s: the PTY backend reports no process ids; killing the server of profile %s", s.cfg.Name, inst.Profile)
		s.KillProcess(ctx, inst)
		return
	}
	if err != nil && !errors.Is(err, os.ErrNotExist) {
		s.cfg.Host.Logf("%s: reading the process of the server of profile %s: %v; killing it", s.cfg.Name, inst.Profile, err)
		s.KillProcess(ctx, inst)
		return
	}
	if err != nil || !info.Running || info.PID <= 0 {
		return
	}
	if err := syscall.Kill(info.PID, syscall.SIGTERM); err != nil && !errors.Is(err, syscall.ESRCH) {
		s.cfg.Host.Logf("%s: signalling the server of profile %s (pid %d): %v", s.cfg.Name, inst.Profile, info.PID, err)
	}
	timer := time.NewTimer(grace)
	defer timer.Stop()
	select {
	case <-exited:
		return
	case <-timer.C:
		s.cfg.Host.Logf("%s: the server of profile %s still ran %s after SIGTERM; killing it", s.cfg.Name, inst.Profile, grace)
	case <-s.cfg.Host.Life().Context().Done():
		s.cfg.Host.Logf("%s: attn is stopping while the server of profile %s drains; killing it", s.cfg.Name, inst.Profile)
	}
	s.KillProcess(ctx, inst)
}

func (s *Supervisor[T]) KillProcess(ctx context.Context, inst *Instance[T]) {
	if err := s.cfg.Terminals.Kill(ctx, inst.Terminal, syscall.SIGKILL); err != nil && !errors.Is(err, os.ErrNotExist) {
		s.cfg.Host.Logf("%s: killing the server of profile %s: %v", s.cfg.Name, inst.Profile, err)
	}
}

func (s *Supervisor[T]) RefusalKey(desired Spec) string {
	if s.cfg.RefusalKey != nil {
		return s.cfg.RefusalKey(desired)
	}
	return desired.Binary + "|" + desired.Version + "|" + desired.ConfigHash
}

func (s *Supervisor[T]) shouldRestart(inst *Instance[T], applied, desired Spec, restart RestartState) bool {
	if restart.Swapping {
		return false
	}
	if restart.Refusal != "" && restart.RefusedOn == s.RefusalKey(desired) {
		return false
	}
	if s.cfg.ShouldRestart != nil {
		return s.cfg.ShouldRestart(inst, applied, desired, restart)
	}
	return restart.Requested || drifted(applied, desired)
}

func (s *Supervisor[T]) DriftPending(profile string) bool {
	inst := s.Get(profile)
	if inst == nil || s.cfg.Desired == nil {
		return false
	}
	desired, ok := s.cfg.Desired(profile)
	if !ok {
		return false
	}
	inst.mu.Lock()
	connected, applied, restart := inst.connected, inst.applied, inst.restart
	inst.mu.Unlock()
	if !connected {
		return false
	}
	return s.shouldRestart(inst, applied, desired, restart)
}

func (s *Supervisor[T]) ReconcileWhenQuiet(profile string) {
	if s.cfg.Desired == nil || s.cfg.Swap == nil {
		return
	}
	inst := s.Get(profile)
	if inst == nil {
		return
	}
	for {
		inst.mu.Lock()
		connected, leases, draining, applied, restart := inst.connected, inst.leases, inst.draining, inst.applied, inst.restart
		inst.mu.Unlock()
		if !connected || leases > 0 || draining || restart.Swapping {
			return
		}
		if s.cfg.IsQuiet != nil && !s.cfg.IsQuiet(inst) {
			return
		}
		desired, ok := s.cfg.Desired(profile)
		if !ok {
			return
		}
		if !s.shouldRestart(inst, applied, desired, restart) {
			return
		}
		inst.mu.Lock()
		if !inst.connected || inst.leases > 0 || inst.draining || inst.restart.Swapping {
			inst.mu.Unlock()
			return
		}
		if inst.applied != applied || inst.restart != restart {
			inst.mu.Unlock()
			continue
		}
		inst.restart.Swapping = true
		inst.mu.Unlock()
		s.beginSwap(inst, desired, false)
		return
	}
}

func (s *Supervisor[T]) ReconcileAllWhenQuiet() {
	for _, profile := range s.Profiles() {
		s.ReconcileWhenQuiet(profile)
	}
}

func (s *Supervisor[T]) RequestRestart(profile string, now bool) bool {
	inst := s.Get(profile)
	if inst == nil || s.cfg.Desired == nil || s.cfg.Swap == nil {
		return false
	}
	desired, ok := s.cfg.Desired(profile)
	if !ok {
		return false
	}
	inst.mu.Lock()
	if !inst.connected {
		inst.mu.Unlock()
		return false
	}
	inst.restart.Requested, inst.restart.Refusal, inst.restart.RefusedOn = true, "", ""
	begin := now && !inst.restart.Swapping
	if begin {
		inst.restart.Swapping = true
	} else if now {
		inst.forceNow = true
	}
	inst.mu.Unlock()
	if begin {
		s.beginSwap(inst, desired, true)
		return true
	}
	s.notify(profile)
	if !now {
		s.ReconcileWhenQuiet(profile)
	}
	return true
}

func (s *Supervisor[T]) beginSwap(inst *Instance[T], desired Spec, now bool) {
	s.notify(inst.Profile)
	if !s.cfg.Host.Life().Go(s.cfg.Name+"Restart", func() { s.runSwap(inst, desired, now) }) {
		inst.mu.Lock()
		inst.restart.Swapping = false
		inst.forceNow = false
		inst.mu.Unlock()
	}
}

func (s *Supervisor[T]) runSwap(inst *Instance[T], desired Spec, now bool) {
	deferred := false
	defer func() { s.finishSwap(inst, desired, deferred) }()
	var prepared any
	if s.cfg.PrepareSwap != nil {
		var err error
		prepared, err = s.cfg.PrepareSwap(inst, desired, now)
		if err != nil {
			inst.RecordRefusal(s.RefusalKey(desired), err)
			return
		}
	}
	var after func()
	var swapErr error
	func() {
		inst.EnsureMu.Lock()
		defer inst.EnsureMu.Unlock()
		for {
			if !now && s.cfg.IsQuiet != nil && !s.cfg.IsQuiet(inst) {
				deferred = true
				return
			}
			inst.mu.Lock()
			connected, leases, applied, restart := inst.connected, inst.leases, inst.applied, inst.restart
			inst.mu.Unlock()
			if !connected {
				return
			}
			if !now && leases > 0 {
				deferred = true
				return
			}
			if !now {
				checkRestart := restart
				checkRestart.Swapping = false
				if !s.shouldRestart(inst, applied, desired, checkRestart) {
					return
				}
			}
			outcome := inst.tryAcquireSwapDrain(now, applied, restart)
			if outcome == drainRetry {
				continue
			}
			if outcome == drainDeferredLease {
				deferred = true
				return
			}
			if outcome != drainAcquired {
				return
			}
			defer inst.endDrain()
			if !now && s.cfg.IsQuiet != nil && !s.cfg.IsQuiet(inst) {
				deferred = true
				return
			}
			after, swapErr = s.cfg.Swap(inst, desired, now, prepared)
			return
		}
	}()
	if after != nil {
		after()
	}
	if swapErr != nil && !errors.Is(swapErr, ErrSwapDeferred) {
		inst.RecordRefusal(s.RefusalKey(desired), swapErr)
	}
}

func (s *Supervisor[T]) finishSwap(inst *Instance[T], desired Spec, deferred bool) {
	inst.mu.Lock()
	inst.restart.Swapping, inst.restart.ForceAt = false, time.Time{}
	force := inst.forceNow && inst.connected
	inst.forceNow = false
	recheck := deferred && inst.leases == 0 && inst.connected
	if force {
		inst.restart.Swapping = true
	}
	inst.mu.Unlock()
	s.notify(inst.Profile)
	if force {
		if next, ok := s.cfg.Desired(inst.Profile); ok {
			s.beginSwap(inst, next, true)
			return
		}
		inst.mu.Lock()
		inst.restart.Swapping = false
		inst.mu.Unlock()
		return
	}
	if recheck {
		s.ReconcileWhenQuiet(inst.Profile)
		return
	}
	if next, ok := s.cfg.Desired(inst.Profile); ok && next != desired {
		s.ReconcileWhenQuiet(inst.Profile)
	}
}

func (s *Supervisor[T]) notify(profile string) {
	if s.cfg.OnStateChanged != nil {
		s.cfg.OnStateChanged(profile)
	}
}
