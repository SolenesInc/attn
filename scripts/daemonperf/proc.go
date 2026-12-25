package main

import "time"

type usage struct {
	CPU, ChildCPU  time.Duration
	Wakeups        uint64
	Resident, Peak uint64
	Private        uint64
	Anonymous      uint64
	Threads        int
}

type meter struct {
	pid     int
	threads map[uint64]uint64
	wakeups uint64
}

func newMeter(pid int) *meter { return &meter{pid: pid} }

func (m *meter) read() (usage, error) {
	now, threadWakeups, err := readUsage(m.pid)
	if err != nil {
		return usage{}, err
	}
	for id, count := range threadWakeups {
		before, known := m.threads[id]
		switch {
		case known && count >= before:
			m.wakeups += count - before
		case m.threads != nil:
			m.wakeups += count
		}
	}
	m.threads = threadWakeups
	now.Wakeups = m.wakeups
	return now, nil
}
