package machinevitals

import (
	"context"
	"errors"
	"fmt"
	"os/user"
	"strconv"
	"sync"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/stepclock"
)

// Process is one process of this machine as one pass of the process table reads it.
type Process struct {
	PID, Parent int
	Started     time.Time
	Name        string
	Command     string
	User        string
	CPUCores    float64
	Memory      uint64
}

// ProcessTable is every process this machine's user can see, with the span its busy cores average over.
type ProcessTable struct {
	Processes []Process
	Window    time.Duration
}

const (
	ProcessWindowTimer stepclock.Name = "machine-processes-window"
	processForgetTimer stepclock.Name = "machine-processes-forget"
)

type processKey struct {
	pid     int
	started int64
}

type sample struct {
	Process
	cpu time.Duration
}

type cpuPass struct {
	at  time.Time
	cpu map[processKey]time.Duration
}

// Processes reads the process table, and samples only inside Read. Between requests it keeps each process's CPU time
// from the pass that began the current window, and the busy cores the last window measured, and drops both
// stalestCounters after the last request.
// Receipt (s-zgpzmf, 2026-12-05): one request costs its daemon 8 ms of CPU on oma (589 /proc entries) and 18 ms on
// the MacBook Air (736 processes), so a request every 2 s uses under 1% of a core.
type Processes struct {
	clock  *stepclock.Clock
	users  userNames
	mu     sync.Mutex
	base   cpuPass
	busy   map[processKey]float64
	window time.Duration
	forget stepclock.Timer
}

func NewProcesses(clock *stepclock.Clock) *Processes {
	return &Processes{clock: clock, users: userNames{}}
}

// Read lists this machine's processes. A request within ColdWindow of the pass that began the window reads the
// table again and keeps that window's busy cores, so a filter typed key by key answers at once; a later one closes
// the window; one with no recent window measures over ColdWindow first.
func (p *Processes) Read(ctx context.Context) (ProcessTable, error) {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.forget != nil {
		p.forget.Stop()
	}
	p.forget = p.clock.AfterFunc(processForgetTimer, stalestCounters, p.drop)
	samples, pass, err := p.pass()
	if err != nil {
		return ProcessTable{}, err
	}
	age := pass.at.Sub(p.base.at)
	switch {
	case p.base.at.IsZero() || age < 0:
		p.base = pass
		timer := p.clock.NewTimer(ProcessWindowTimer, ColdWindow)
		select {
		case <-ctx.Done():
			timer.Stop()
			return ProcessTable{}, context.Cause(ctx)
		case <-timer.C():
		}
		if samples, pass, err = p.pass(); err != nil {
			return ProcessTable{}, err
		}
		p.close(pass)
	case age >= ColdWindow:
		p.close(pass)
	}
	table := ProcessTable{Processes: make([]Process, len(samples)), Window: p.window}
	for i, s := range samples {
		s.CPUCores = p.busy[s.key()]
		table.Processes[i] = s.Process
	}
	return table, nil
}

func (p *Processes) pass() ([]sample, cpuPass, error) {
	samples, err := readProcesses(p.users)
	if err != nil {
		return nil, cpuPass{}, err
	}
	pass := cpuPass{at: p.clock.Now(), cpu: make(map[processKey]time.Duration, len(samples))}
	for _, s := range samples {
		pass.cpu[s.key()] = s.cpu
	}
	return samples, pass, nil
}

func (p *Processes) drop() {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.base, p.busy, p.window = cpuPass{}, nil, 0
}

func (p *Processes) close(pass cpuPass) {
	window := pass.at.Sub(p.base.at)
	busy := make(map[processKey]float64, len(pass.cpu))
	if window > 0 {
		for key, cpu := range pass.cpu {
			busy[key] = max(float64(cpu-p.base.cpu[key]), 0) / float64(window)
		}
	}
	p.base, p.busy, p.window = pass, busy, window
}

func (s sample) key() processKey {
	return processKey{pid: s.PID, started: s.Started.UnixNano()}
}

// ErrAnotherProcess means the pid now names a process that started at another time than the caller saw.
var ErrAnotherProcess = errors.New("another process")

// Signal sends sig to process pid only while pid names the process that started at started, so a pid the kernel
// gave to a new process is never signalled.
func Signal(pid int, started time.Time, sig syscall.Signal) error {
	now, err := startedAt(pid)
	if err != nil {
		return fmt.Errorf("no process %d: %w", pid, err)
	}
	if !now.Equal(started) {
		return fmt.Errorf("process %d started at %s, not %s; it is %w", pid, now.UTC().Format(time.RFC3339Nano), started.UTC().Format(time.RFC3339Nano), ErrAnotherProcess)
	}
	return syscall.Kill(pid, sig)
}

// userNames keeps each user id's name for the sampler's life: on macOS each lookup asks opendirectoryd, which cost a
// pass of 729 processes run by 40 users 6 ms (s-zgpzmf, MacBook Air, 2026-12-05).
type userNames map[uint32]string

func (u userNames) of(uid uint32) string {
	if name, ok := u[uid]; ok {
		return name
	}
	name := strconv.FormatUint(uint64(uid), 10)
	if found, err := user.LookupId(name); err == nil {
		name = found.Username
	}
	u[uid] = name
	return name
}
