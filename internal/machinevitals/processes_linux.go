//go:build linux

package machinevitals

import (
	"bytes"
	"fmt"
	"os"
	"strconv"
	"strings"
	"syscall"
	"time"
)

// userHZ is the unit of the tick counts /proc/<pid>/stat reports; the kernel fixes it at 100 for user space.
const userHZ = 100

// pfKthread marks a kernel thread in /proc/<pid>/stat's flags (include/linux/sched.h).
const pfKthread = 0x00200000

type procStat struct {
	name      string
	parent    int
	flags     uint64
	cpuTicks  uint64
	startTick uint64
	rssPages  uint64
}

func readProcesses() ([]sample, error) {
	boot, err := bootTime()
	if err != nil {
		return nil, err
	}
	dir, err := os.Open("/proc")
	if err != nil {
		return nil, err
	}
	names, err := dir.Readdirnames(-1)
	dir.Close()
	if err != nil {
		return nil, err
	}
	page := uint64(os.Getpagesize())
	users := userNames{}
	var buf procBuffer
	out := make([]sample, 0, len(names))
	for _, name := range names {
		pid, err := strconv.Atoi(name)
		if err != nil {
			continue
		}
		stat, err := buf.stat(pid)
		if err != nil || stat.flags&pfKthread != 0 {
			continue
		}
		var owner syscall.Stat_t
		if syscall.Stat("/proc/"+name, &owner) != nil {
			continue
		}
		command := stat.name
		if raw, err := buf.read("/proc/" + name + "/cmdline"); err == nil && len(raw) > 0 {
			command = string(bytes.ReplaceAll(bytes.TrimRight(raw, "\x00"), []byte{0}, []byte{' '}))
		}
		out = append(out, sample{
			Process: Process{
				PID:     pid,
				Parent:  stat.parent,
				Started: started(boot, stat.startTick),
				Name:    stat.name,
				Command: command,
				User:    users.of(owner.Uid),
				Memory:  stat.rssPages * page,
			},
			cpu: time.Duration(stat.cpuTicks) * time.Second / userHZ,
		})
	}
	return out, nil
}

func startedAt(pid int) (time.Time, error) {
	boot, err := bootTime()
	if err != nil {
		return time.Time{}, err
	}
	var buf procBuffer
	stat, err := buf.stat(pid)
	if err != nil {
		return time.Time{}, err
	}
	return started(boot, stat.startTick), nil
}

func started(boot time.Time, tick uint64) time.Time {
	return boot.Add(time.Duration(tick) * time.Second / userHZ).UTC()
}

func bootTime() (time.Time, error) {
	data, err := os.ReadFile("/proc/stat")
	if err != nil {
		return time.Time{}, err
	}
	for line := range strings.Lines(string(data)) {
		if value, ok := strings.CutPrefix(line, "btime "); ok {
			seconds, err := strconv.ParseInt(strings.TrimSpace(value), 10, 64)
			if err != nil {
				return time.Time{}, fmt.Errorf("/proc/stat btime: %w", err)
			}
			return time.Unix(seconds, 0), nil
		}
	}
	return time.Time{}, fmt.Errorf("/proc/stat has no btime")
}

// procBuffer reads one pass's /proc files into one buffer, which a pass of some 600 processes would otherwise
// allocate twice for each process.
type procBuffer struct{ data []byte }

func (b *procBuffer) read(path string) ([]byte, error) {
	fd, err := syscall.Open(path, syscall.O_RDONLY|syscall.O_CLOEXEC, 0)
	if err != nil {
		return nil, err
	}
	defer syscall.Close(fd)
	if b.data == nil {
		b.data = make([]byte, 4096)
	}
	n := 0
	for {
		if n == len(b.data) {
			b.data = append(b.data, make([]byte, len(b.data))...)
		}
		got, err := syscall.Read(fd, b.data[n:])
		if err == syscall.EINTR {
			continue
		}
		if err != nil {
			return nil, err
		}
		if got == 0 {
			return b.data[:n], nil
		}
		n += got
	}
}

// stat reads /proc/<pid>/stat. The name sits in parentheses and may hold spaces and parentheses itself, so the
// fields after it start after the last ')'.
func (b *procBuffer) stat(pid int) (procStat, error) {
	data, err := b.read("/proc/" + strconv.Itoa(pid) + "/stat")
	if err != nil {
		return procStat{}, err
	}
	open, end := bytes.IndexByte(data, '('), bytes.LastIndexByte(data, ')')
	if open < 0 || end < open {
		return procStat{}, fmt.Errorf("/proc/%d/stat has no name", pid)
	}
	fields := strings.Fields(string(data[end+1:]))
	if len(fields) < 22 {
		return procStat{}, fmt.Errorf("/proc/%d/stat has %d fields after the name", pid, len(fields))
	}
	number := func(i int) uint64 {
		n, _ := strconv.ParseUint(fields[i], 10, 64)
		return n
	}
	return procStat{
		name:      string(data[open+1 : end]),
		parent:    int(number(1)),
		flags:     number(6),
		cpuTicks:  number(11) + number(12),
		startTick: number(19),
		rssPages:  number(21),
	}, nil
}
