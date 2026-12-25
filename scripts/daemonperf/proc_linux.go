package main

import (
	"fmt"
	"os"
	"strconv"
	"strings"
	"time"

	"golang.org/x/sys/unix"
)

// USER_HZ, the unit of the times in /proc/<pid>/stat, is 100 on every Linux that attn builds for.
const clockTick = time.Second / 100

func readUsage(pid int) (usage, map[uint64]uint64, error) {
	dir := "/proc/" + strconv.Itoa(pid)
	stat, err := os.ReadFile(dir + "/stat")
	if err != nil {
		return usage{}, nil, err
	}
	fields := strings.Fields(string(stat[strings.LastIndexByte(string(stat), ')')+1:]))
	if len(fields) < 18 {
		return usage{}, nil, fmt.Errorf("%s/stat has %d fields after the name", dir, len(fields))
	}
	ticks := func(from, to int) time.Duration {
		var total uint64
		for _, field := range fields[from:to] {
			value, _ := strconv.ParseUint(field, 10, 64)
			total += value
		}
		return time.Duration(total) * clockTick
	}
	cpu, err := processCPU(pid)
	if err != nil {
		return usage{}, nil, err
	}
	out := usage{CPU: cpu, ChildCPU: ticks(13, 15)}
	status, err := statusOf(dir + "/status")
	if err != nil {
		return usage{}, nil, err
	}
	out.Resident, out.Peak, out.Threads = status["VmRSS"]*1024, status["VmHWM"]*1024, int(status["Threads"])
	rollup, err := statusOf(dir + "/smaps_rollup")
	if err != nil {
		return usage{}, nil, err
	}
	out.Private = (rollup["Private_Clean"] + rollup["Private_Dirty"]) * 1024
	out.Anonymous = rollup["Anonymous"] * 1024
	tasks, err := os.ReadDir(dir + "/task")
	if err != nil {
		return usage{}, nil, err
	}
	wakeups := map[uint64]uint64{}
	for _, task := range tasks {
		id, err := strconv.ParseUint(task.Name(), 10, 64)
		if err != nil {
			continue
		}
		thread, err := statusOf(dir + "/task/" + task.Name() + "/status")
		if err == nil {
			wakeups[id] = thread["voluntary_ctxt_switches"]
		}
	}
	return out, wakeups, nil
}

// /proc/<pid>/stat counts CPU in ticks of 10 ms, too coarse for 20 reads of a few ms each. The kernel's clock of a
// process's CPU counts nanoseconds; its id is CPUCLOCK_SCHED of the pid, as clock_getcpuclockid(3) builds it.
func processCPU(pid int) (time.Duration, error) {
	var spent unix.Timespec
	if err := unix.ClockGettime(int32(^pid<<3|2), &spent); err != nil {
		return 0, fmt.Errorf("read the CPU clock of process %d: %w", pid, err)
	}
	return time.Duration(spent.Nano()), nil
}

func statusOf(path string) (map[string]uint64, error) {
	raw, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	values := map[string]uint64{}
	for line := range strings.SplitSeq(string(raw), "\n") {
		name, rest, _ := strings.Cut(line, ":")
		fields := strings.Fields(rest)
		if len(fields) == 0 {
			continue
		}
		if value, err := strconv.ParseUint(fields[0], 10, 64); err == nil {
			values[name] = value
		}
	}
	return values, nil
}
