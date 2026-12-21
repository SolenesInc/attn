package server

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"os"
	"strings"
	"sync"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/harness"
)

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

type Instance struct {
	Profile  string
	Terminal harness.TerminalID
	EnsureMu sync.Mutex

	mu        sync.Mutex
	gen       uint64
	cancel    context.CancelCauseFunc
	leases    int
	connected bool
	applied   Spec
	exited    chan struct{}
	failedAt  time.Time
	failedErr error
	restart   RestartState
}

func (i *Instance) Connect(cause error, applied Spec) uint64 {
	i.mu.Lock()
	defer i.mu.Unlock()
	return i.advanceLocked(cause, applied)
}

func (i *Instance) Advance(parent context.Context, cause error, applied Spec) (uint64, context.Context) {
	i.mu.Lock()
	defer i.mu.Unlock()
	gen := i.advanceLocked(cause, applied)
	ctx, cancel := context.WithCancelCause(parent)
	i.cancel = cancel
	return gen, ctx
}

func (i *Instance) advanceLocked(cause error, applied Spec) uint64 {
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

func (i *Instance) CancelGeneration(cause error) {
	i.mu.Lock()
	defer i.mu.Unlock()
	if i.cancel != nil {
		i.cancel(cause)
		i.cancel = nil
	}
}

func (i *Instance) Clear(cause error) {
	i.mu.Lock()
	defer i.mu.Unlock()
	i.connected = false
	i.applied = Spec{}
	if i.cancel != nil {
		i.cancel(cause)
		i.cancel = nil
	}
}

func (i *Instance) Gen() uint64 {
	i.mu.Lock()
	defer i.mu.Unlock()
	return i.gen
}

func (i *Instance) IsGen(gen uint64) bool {
	i.mu.Lock()
	defer i.mu.Unlock()
	return i.gen == gen
}

func (i *Instance) Connected() bool {
	i.mu.Lock()
	defer i.mu.Unlock()
	return i.connected
}

func (i *Instance) Applied() Spec {
	i.mu.Lock()
	defer i.mu.Unlock()
	return i.applied
}

func (i *Instance) SetApplied(applied Spec) {
	i.mu.Lock()
	defer i.mu.Unlock()
	i.applied = applied
}

func (i *Instance) UpdateApplied(fn func(*Spec)) {
	i.mu.Lock()
	defer i.mu.Unlock()
	fn(&i.applied)
}

func (i *Instance) AcquireLease(onZero func()) func() {
	i.mu.Lock()
	i.leases++
	i.mu.Unlock()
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

func (i *Instance) HasLeases() bool {
	i.mu.Lock()
	defer i.mu.Unlock()
	return i.leases > 0
}

func (i *Instance) Drifted(desired Spec) bool {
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

func (i *Instance) CooledDown(limit time.Duration, now time.Time) (time.Duration, error) {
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

func (i *Instance) RecordStartFailure(now time.Time, err error) {
	i.mu.Lock()
	defer i.mu.Unlock()
	i.failedAt, i.failedErr = now, err
}

func (i *Instance) ExitSignal() <-chan struct{} {
	i.mu.Lock()
	defer i.mu.Unlock()
	if i.exited == nil {
		i.exited = make(chan struct{})
	}
	return i.exited
}

func (i *Instance) MarkExited() {
	i.mu.Lock()
	defer i.mu.Unlock()
	if i.exited != nil {
		close(i.exited)
		i.exited = nil
	}
}

func (i *Instance) Restart() RestartState {
	i.mu.Lock()
	defer i.mu.Unlock()
	return i.restart
}

func (i *Instance) SetForceAt(at time.Time) {
	i.mu.Lock()
	defer i.mu.Unlock()
	i.restart.ForceAt = at
}

func (i *Instance) ClearRequested() {
	i.mu.Lock()
	defer i.mu.Unlock()
	i.restart.Requested = false
}

func (i *Instance) RecordRefusal(refusedOn string, err error) {
	i.mu.Lock()
	defer i.mu.Unlock()
	i.restart.Refusal = LastLine(err.Error())
	i.restart.RefusedOn = refusedOn
	i.restart.Requested = false
}

func (i *Instance) ClearRefusal(refusedOn string) {
	i.mu.Lock()
	defer i.mu.Unlock()
	if refusedOn == "" || i.restart.RefusedOn == refusedOn {
		i.restart.Refusal = ""
		i.restart.RefusedOn = ""
	}
}

type SupervisorConfig struct {
	Name           string
	TerminalPrefix string
	Host           harness.Host
	Terminals      harness.HostTerminals
	StopGrace      time.Duration

	Desired        func(profile string) (Spec, bool)
	IsQuiet        func(inst *Instance) bool
	ShouldRestart  func(inst *Instance, applied, desired Spec, restart RestartState) bool
	Swap           func(inst *Instance, desired Spec, now bool) error
	RefusalKey     func(desired Spec) string
	OnStateChanged func(profile string)
}

type Supervisor struct {
	cfg SupervisorConfig

	mu        sync.Mutex
	instances map[string]*Instance
}

func NewSupervisor(cfg SupervisorConfig) *Supervisor {
	return &Supervisor{
		cfg:       cfg,
		instances: map[string]*Instance{},
	}
}

func (s *Supervisor) Instance(profile string) *Instance {
	s.mu.Lock()
	defer s.mu.Unlock()
	inst := s.instances[profile]
	if inst == nil {
		inst = &Instance{
			Profile:  profile,
			Terminal: TerminalID(s.cfg.TerminalPrefix, profile),
		}
		s.instances[profile] = inst
	}
	return inst
}

func (s *Supervisor) Get(profile string) *Instance {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.instances[profile]
}

func (s *Supervisor) ByTerminal(t harness.TerminalID) *Instance {
	s.mu.Lock()
	defer s.mu.Unlock()
	for _, inst := range s.instances {
		if inst.Terminal == t {
			return inst
		}
	}
	return nil
}

func (s *Supervisor) Profiles() []string {
	s.mu.Lock()
	defer s.mu.Unlock()
	profiles := make([]string, 0, len(s.instances))
	for profile := range s.instances {
		profiles = append(profiles, profile)
	}
	return profiles
}

func (s *Supervisor) RunsTerminal(t harness.TerminalID) bool {
	return strings.HasPrefix(string(t), s.cfg.TerminalPrefix)
}

func (s *Supervisor) Running(ctx context.Context, t harness.TerminalID) bool {
	if _, live := s.cfg.Terminals.Live(ctx)[t]; !live {
		return false
	}
	if info, supported, err := s.cfg.Terminals.Info(ctx, t); supported {
		return err == nil && info.Running
	}
	return true
}

func (s *Supervisor) StopProcess(inst *Instance, grace time.Duration, forget func()) {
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

func (s *Supervisor) KillProcess(ctx context.Context, inst *Instance) {
	if err := s.cfg.Terminals.Kill(ctx, inst.Terminal, syscall.SIGKILL); err != nil && !errors.Is(err, os.ErrNotExist) {
		s.cfg.Host.Logf("%s: killing the server of profile %s: %v", s.cfg.Name, inst.Profile, err)
	}
}

func (s *Supervisor) RefusalKey(desired Spec) string {
	if s.cfg.RefusalKey != nil {
		return s.cfg.RefusalKey(desired)
	}
	return desired.Binary + "|" + desired.Version + "|" + desired.ConfigHash
}

func (s *Supervisor) shouldRestart(inst *Instance, applied, desired Spec, restart RestartState) bool {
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

func (s *Supervisor) DriftPending(profile string) bool {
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

func (s *Supervisor) ReconcileWhenQuiet(profile string) {
	if s.cfg.Desired == nil || s.cfg.Swap == nil {
		return
	}
	inst := s.Get(profile)
	if inst == nil || inst.HasLeases() {
		return
	}
	if s.cfg.IsQuiet != nil && !s.cfg.IsQuiet(inst) {
		return
	}
	desired, ok := s.cfg.Desired(profile)
	if !ok {
		return
	}
	inst.mu.Lock()
	due := inst.connected && s.shouldRestart(inst, inst.applied, desired, inst.restart)
	if due {
		inst.restart.Swapping = true
	}
	inst.mu.Unlock()
	if due {
		s.beginSwap(inst, desired, false)
	}
}

func (s *Supervisor) ReconcileAllWhenQuiet() {
	for _, profile := range s.Profiles() {
		s.ReconcileWhenQuiet(profile)
	}
}

func (s *Supervisor) RequestRestart(profile string, now bool) bool {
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
	}
	inst.mu.Unlock()
	if begin {
		s.beginSwap(inst, desired, true)
		return true
	}
	s.notify(profile)
	s.ReconcileWhenQuiet(profile)
	return true
}

func (s *Supervisor) beginSwap(inst *Instance, desired Spec, now bool) {
	s.notify(inst.Profile)
	if !s.cfg.Host.Life().Go(s.cfg.Name+"Restart", func() { s.runSwap(inst, desired, now) }) {
		inst.mu.Lock()
		inst.restart.Swapping = false
		inst.mu.Unlock()
	}
}

func (s *Supervisor) runSwap(inst *Instance, desired Spec, now bool) {
	defer s.finishSwap(inst, desired)
	if err := s.cfg.Swap(inst, desired, now); err != nil {
		inst.RecordRefusal(s.RefusalKey(desired), err)
	}
}

func (s *Supervisor) finishSwap(inst *Instance, desired Spec) {
	inst.mu.Lock()
	inst.restart.Swapping, inst.restart.ForceAt = false, time.Time{}
	inst.mu.Unlock()
	s.notify(inst.Profile)
	if next, ok := s.cfg.Desired(inst.Profile); ok && next != desired {
		s.ReconcileWhenQuiet(inst.Profile)
	}
}

func (s *Supervisor) notify(profile string) {
	if s.cfg.OnStateChanged != nil {
		s.cfg.OnStateChanged(profile)
	}
}
