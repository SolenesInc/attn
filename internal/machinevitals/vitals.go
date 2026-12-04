package machinevitals

import (
	"context"
	"errors"
	"runtime"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/stepclock"
	"golang.org/x/sys/unix"
)

type Capacity struct {
	Cores  int
	Memory uint64
	OS     string
	Arch   string
}

// Pressure holds what the kernel says about work waiting. Linux fills the PSI "some avg10" percentages; macOS fills
// MemoryLevel from the kernel's memory pressure level.
type Pressure struct {
	CPU, Memory, IO *float64
	MemoryLevel     MemoryLevel
}

type MemoryLevel string

const (
	MemoryNormal   MemoryLevel = "normal"
	MemoryWarn     MemoryLevel = "warn"
	MemoryCritical MemoryLevel = "critical"
)

type Disk struct {
	Path        string
	Free, Total uint64
}

type Vitals struct {
	Capacity        Capacity
	BusyCores       float64
	Window          time.Duration
	Load1           float64
	MemoryAvailable uint64
	Pressure        Pressure
	Disks           []Disk
}

type cpuTicks struct{ busy, total uint64 }

type counters struct {
	ticks cpuTicks
	at    time.Time
}

// ColdWindow is how long a request with no recent CPU counters measures busy cores before it answers.
// Receipt: see the seed s-m84x4m (C11), where the spread of busy cores under a steady load was measured per window.
const ColdWindow = 250 * time.Millisecond

// stalestCounters is the oldest earlier reading a request turns into busy cores. The chip asks every 10 s (D10 of
// s-q3a6rm), so a watched machine's counters are at most about 10 s old; older ones cover a span nobody watched.
const stalestCounters = 20 * time.Second

const WindowTimer stepclock.Name = "machine-vitals-window"

// Sampler turns two CPU counter readings into busy cores. It keeps the last reading between requests and starts no
// goroutine and no timer of its own: it samples only inside Read.
type Sampler struct {
	clock *stepclock.Clock
	mu    sync.Mutex
	last  counters
}

func New(clock *stepclock.Clock) *Sampler {
	return &Sampler{clock: clock}
}

// Read samples this machine. folders name the volumes whose free space it reports; one that does not exist is
// skipped, and two on one volume report it once.
func (s *Sampler) Read(ctx context.Context, folders []string) (Vitals, error) {
	start, wait, err := s.start()
	if err != nil {
		return Vitals{}, err
	}
	if wait > 0 {
		timer := s.clock.NewTimer(WindowTimer, wait)
		select {
		case <-ctx.Done():
			timer.Stop()
			return Vitals{}, context.Cause(ctx)
		case <-timer.C():
		}
	}
	ticks, err := readCPU()
	if err != nil {
		return Vitals{}, err
	}
	end := counters{ticks: ticks, at: s.clock.Now()}
	s.keep(end)
	v, err := readSystem()
	if err != nil {
		return Vitals{}, err
	}
	v.Capacity.OS, v.Capacity.Arch = runtime.GOOS, runtime.GOARCH
	v.Window = end.at.Sub(start.at)
	if total := end.ticks.total - start.ticks.total; total > 0 && end.ticks.total > start.ticks.total {
		v.BusyCores = float64(v.Capacity.Cores) * float64(end.ticks.busy-start.ticks.busy) / float64(total)
	}
	v.Disks = disks(folders)
	return v, nil
}

func (s *Sampler) start() (counters, time.Duration, error) {
	s.mu.Lock()
	last := s.last
	s.mu.Unlock()
	now := s.clock.Now()
	age := now.Sub(last.at)
	if !last.at.IsZero() && age >= 0 && age <= stalestCounters {
		return last, max(ColdWindow-age, 0), nil
	}
	ticks, err := readCPU()
	if err != nil {
		return counters{}, 0, err
	}
	return counters{ticks: ticks, at: now}, ColdWindow, nil
}

func (s *Sampler) keep(c counters) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if c.at.After(s.last.at) {
		s.last = c
	}
}

func disks(folders []string) []Disk {
	out := []Disk{}
	seen := map[unix.Fsid]bool{}
	for _, folder := range folders {
		if folder == "" {
			continue
		}
		var st unix.Statfs_t
		if err := unix.Statfs(folder, &st); err != nil {
			continue
		}
		if seen[st.Fsid] {
			continue
		}
		seen[st.Fsid] = true
		size := uint64(st.Bsize)
		out = append(out, Disk{Path: folder, Free: uint64(st.Bavail) * size, Total: uint64(st.Blocks) * size})
	}
	return out
}

var errUnsupported = errors.New("machine vitals are read on Linux and macOS only")
