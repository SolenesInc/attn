package machinevitals

import (
	"context"
	"fmt"
	"os/user"
	"strconv"
	"sync"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/stepclock"
)

type Process struct {
	PID, Parent int
	Started     time.Time
	Name        string
	Command     string
	User        string
	CPUCores    float64
	EndedCores  float64
	Memory      uint64
	Unreadable  bool
}

type ProcessTable struct {
	Processes []Process
	Window    time.Duration
}

const ProcessWindowTimer stepclock.Name = "machine-processes-window"

type processKey struct {
	pid     int
	started int64
}

type sample struct {
	Process
	cpu   time.Duration
	ended time.Duration
}

type processTimes struct {
	parent     int
	cpu, ended time.Duration
}

type cpuPass struct {
	at    time.Time
	spent map[processKey]processTimes
}

type busyCores struct{ own, ended float64 }

// Processes reads the process table. Between requests it keeps each process's CPU time from the pass that began
// the current window, and the busy cores the last window measured; it starts no goroutine and no timer of its own,
// so it samples only inside Read. EndedCores is what a process's children used in the window and ended with: the
// system adds a child's CPU time to its parent when the parent waits for it. Without it, 22 cores of builds showed 15
// in 10 s windows, and 21 with it (s-6gfarz, oma, 2026-12-25). Counters older than stalestCounters are measured again, as Sampler does.
// Receipt (s-zgpzmf, 2026-12-05): one request costs its daemon 8 ms of CPU on oma (589 /proc entries) and 18 ms on
// the MacBook Air (736 processes), so a request every 2 s uses under 1% of a core.
type Processes struct {
	clock  *stepclock.Clock
	users  userNames
	mu     sync.Mutex
	base   cpuPass
	busy   map[processKey]busyCores
	window time.Duration
}

func NewProcesses(clock *stepclock.Clock) *Processes {
	return &Processes{clock: clock, users: userNames{}}
}

func (p *Processes) Read(ctx context.Context) (ProcessTable, error) {
	p.mu.Lock()
	defer p.mu.Unlock()
	samples, pass, err := p.pass()
	if err != nil {
		return ProcessTable{}, err
	}
	age := pass.at.Sub(p.base.at)
	switch {
	case p.base.at.IsZero() || age < 0 || age > stalestCounters:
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
		busy := p.busy[s.key()]
		s.CPUCores, s.EndedCores = busy.own, busy.ended
		table.Processes[i] = s.Process
	}
	return table, nil
}

func (p *Processes) pass() ([]sample, cpuPass, error) {
	samples, err := readProcesses(p.users)
	if err != nil {
		return nil, cpuPass{}, err
	}
	pass := cpuPass{at: p.clock.Now(), spent: make(map[processKey]processTimes, len(samples))}
	for _, s := range samples {
		pass.spent[s.key()] = processTimes{parent: s.Parent, cpu: s.cpu, ended: s.ended}
	}
	return samples, pass, nil
}

func (p *Processes) close(pass cpuPass) {
	window := pass.at.Sub(p.base.at)
	busy := make(map[processKey]busyCores, len(pass.spent))
	if window > 0 {
		before := p.base.spentByEnded(pass)
		for key, now := range pass.spent {
			base := p.base.spent[key]
			busy[key] = busyCores{
				own:   max(float64(now.cpu-base.cpu), 0) / float64(window),
				ended: max(float64(now.ended-base.ended-before[key]), 0) / float64(window),
			}
		}
	}
	p.base, p.busy, p.window = pass, busy, window
}

// spentByEnded totals what the processes that ended since had already used, by their nearest ancestor that still runs.
func (p cpuPass) spentByEnded(now cpuPass) map[processKey]time.Duration {
	running := make(map[int]processKey, len(p.spent))
	for key := range p.spent {
		running[key.pid] = key
	}
	spent := map[processKey]time.Duration{}
	for key, ended := range p.spent {
		if _, runs := now.spent[key]; runs {
			continue
		}
		up, known := running[ended.parent]
		for range len(p.spent) {
			if _, runs := now.spent[up]; !known || runs {
				break
			}
			up, known = running[p.spent[up].parent]
		}
		if known {
			spent[up] += ended.cpu + ended.ended
		}
	}
	return spent
}

func (s sample) key() processKey {
	return processKey{pid: s.PID, started: s.Started.UnixNano()}
}

func Signal(pid int, started time.Time, sig syscall.Signal) error {
	now, err := startedAt(pid)
	if err != nil {
		return fmt.Errorf("no process %d: %w", pid, err)
	}
	if !now.Equal(started) {
		return fmt.Errorf("process %d started at %s, not %s; it is another process", pid, now.UTC().Format(time.RFC3339Nano), started.UTC().Format(time.RFC3339Nano))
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
