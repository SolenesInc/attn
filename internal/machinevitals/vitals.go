package machinevitals

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"runtime"
	"slices"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/pausepoint"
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

// Disk is one volume. Folders lists every folder asked about that lies on it; Path is the first of them.
type Disk struct {
	Path        string
	Folders     []string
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

// EnvVitals holds, as JSON, the Vitals of a machine that a daemon reads in place of the one it runs on, so a test
// decides the health of its machines whatever the load of the computer running it.
const EnvVitals = "ATTN_TEST_MACHINE_VITALS"

type machine interface {
	cpu() (cpuTicks, error)
	system() (Vitals, error)
	disks(folders []string) []Disk
}

type thisMachine struct{}

// described is the machine EnvVitals gives. Its CPU counters never move, so it is as busy as it says.
type described Vitals

func (described) cpu() (cpuTicks, error) { return cpuTicks{}, nil }

func (m described) system() (Vitals, error) { return Vitals(m), nil }

func (m described) disks([]string) []Disk { return m.Disks }

func machineHere() machine {
	given := os.Getenv(EnvVitals)
	if given == "" {
		return thisMachine{}
	}
	var m described
	if err := json.Unmarshal([]byte(given), &m); err != nil {
		panic(fmt.Sprintf("%s: %v", EnvVitals, err))
	}
	return m
}

type counters struct {
	ticks cpuTicks
	at    time.Time
}

// ColdWindow is how long a request with no recent CPU counters measures busy cores before it answers.
// Receipt (s-m84x4m, 2026-12-05): under one steady busy core on oma, 20 reads per window gave p10-p90 of 0.80-1.18
// cores at 50 ms, 0.92-1.08 at 250 ms and 0.97-1.12 at 1 s; past 250 ms only the wait grows.
const ColdWindow = 250 * time.Millisecond

// stalestCounters is the oldest earlier reading a request turns into busy cores. The Machines button asks every 10 s (D10 of
// s-q3a6rm), so a watched machine's counters are at most about 10 s old; older ones cover a span nobody watched.
const stalestCounters = 20 * time.Second

const WindowTimer stepclock.Name = "machine-vitals-window"

// Sampler turns two CPU counter readings into busy cores. It keeps the last reading between requests and starts no
// goroutine and no timer until a request calls Read.
type Sampler struct {
	clock    *stepclock.Clock
	machine  machine
	mu       sync.Mutex
	last     counters
	diskSlot chan struct{}
}

// New samples the machine it runs on, or the one EnvVitals describes.
func New(clock *stepclock.Clock) *Sampler {
	return &Sampler{clock: clock, machine: machineHere(), diskSlot: make(chan struct{}, 1)}
}

// Read samples this machine. folders name the volumes whose free space it reports; one that does not exist is
// skipped, and two on one volume report it once. atOnce answers without waiting out ColdWindow, so busy cores cover
// only the time since the last reading, none when there was none.
func (s *Sampler) Read(ctx context.Context, folders []string, atOnce bool) (Vitals, error) {
	if ctx.Err() != nil {
		return Vitals{}, context.Cause(ctx)
	}
	start, wait, err := s.start()
	if err != nil {
		return Vitals{}, err
	}
	if wait > 0 && !atOnce {
		timer := s.clock.NewTimer(WindowTimer, wait)
		select {
		case <-ctx.Done():
			timer.Stop()
			return Vitals{}, context.Cause(ctx)
		case <-timer.C():
		}
	}
	ticks, err := s.machine.cpu()
	if err != nil {
		return Vitals{}, err
	}
	end := counters{ticks: ticks, at: s.clock.Now()}
	s.keep(end)
	v, err := s.machine.system()
	if err != nil {
		return Vitals{}, err
	}
	v.Capacity.OS, v.Capacity.Arch = runtime.GOOS, runtime.GOARCH
	v.Window = end.at.Sub(start.at)
	if total := end.ticks.total - start.ticks.total; total > 0 && end.ticks.total > start.ticks.total {
		v.BusyCores = float64(v.Capacity.Cores) * float64(end.ticks.busy-start.ticks.busy) / float64(total)
	}
	if v.Disks, err = s.readDisks(ctx, folders); err != nil {
		return Vitals{}, err
	}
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
	ticks, err := s.machine.cpu()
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

func (s *Sampler) readDisks(ctx context.Context, folders []string) ([]Disk, error) {
	slot := s.diskSlot
	select {
	case slot <- struct{}{}:
	case <-ctx.Done():
		return nil, context.Cause(ctx)
	}
	if ctx.Err() != nil {
		<-slot
		return nil, context.Cause(ctx)
	}

	paths := slices.Clone(folders)
	result := make(chan []Disk, 1)
	go func() {
		pausepoint.At(pausepoint.MachineVitalsDisksReading)
		reading := s.machine.disks(paths)
		<-slot
		result <- reading
	}()

	select {
	case reading := <-result:
		return reading, nil
	case <-ctx.Done():
		return nil, context.Cause(ctx)
	}
}

func (thisMachine) disks(folders []string) []Disk {
	out := []Disk{}
	seen := map[unix.Fsid]int{}
	for _, folder := range folders {
		if folder == "" {
			continue
		}
		var st unix.Statfs_t
		if err := unix.Statfs(folder, &st); err != nil {
			continue
		}
		if at, ok := seen[st.Fsid]; ok {
			out[at].Folders = append(out[at].Folders, folder)
			continue
		}
		seen[st.Fsid] = len(out)
		size := uint64(st.Bsize)
		out = append(out, Disk{Path: folder, Folders: []string{folder}, Free: uint64(st.Bavail) * size, Total: uint64(st.Blocks) * size})
	}
	return out
}
