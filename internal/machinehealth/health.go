// Package machinehealth derives the one health word every consumer of a machine reading shows (D8 of s-q3a6rm).
package machinehealth

import (
	"fmt"

	"github.com/victorarias/attn/internal/protocol"
)

// BusyShare of a machine's cores in use makes it busy. Receipt (s-m84x4m, 2026-12-05): idle, 1.2-1.9 of 24 on oma
// and p95 4.4 of 10 on the Mac; a cold build of attn, p50 11.3 of 12 on attn-linux and 9.4 of 10 on the Mac.
const BusyShare = 0.8

// MemoryPressure is the PSI "some avg10" percentage of memory stalls past which work waits on memory (Linux).
// Receipt: 0.00 at idle on oma and through a whole cold build on attn-linux; a build starved of memory there reached 5
// with 0.06 GB available and 18.5 before the kernel killed the hog.
const MemoryPressure = 5.0

// IOPressure is the PSI "some avg10" percentage of IO stalls past which work waits on the disk (Linux). Receipt: at
// most 1.44 through a cold build on attn-linux and 1.14 (avg300) on oma's desktop; the starved build reached 35.8.
const IOPressure = 20.0

// AvailableShare of memory left available makes a Linux machine strained. macOS keeps little memory available while
// healthy, so its kernel's pressure level decides instead. Receipt: a cold build on attn-linux left at least 7.07 of
// 11.5 GB (61%); the starved build passed 5% (0.56 GB) 19 s before the kernel killed the hog.
const AvailableShare = 0.05

// DiskFree below this on a watched volume makes a machine strained. Receipt: a cold build of attn writes 2.3 GB on
// attn-linux and 1.7 GB on the Mac, so this holds four.
const DiskFree = 10_000_000_000

// Of is the health of a machine that answered with v, and why when it is not ok.
func Of(v protocol.MachineVitals) (protocol.MachineHealth, string) {
	if reason := strained(v); reason != "" {
		return protocol.MachineHealthStrained, reason
	}
	cores := v.Capacity.Cores
	if cores > 0 && v.CpuBusyCores >= BusyShare*float64(cores) {
		return protocol.MachineHealthBusy, fmt.Sprintf("%.1f of %d cores busy", v.CpuBusyCores, cores)
	}
	return protocol.MachineHealthOk, ""
}

func strained(v protocol.MachineVitals) string {
	p := v.Pressure
	if level := p.MemoryLevel; level != nil && *level != protocol.MachineMemoryLevelNormal {
		return "memory pressure " + string(*level)
	}
	if p.Memory != nil && *p.Memory >= MemoryPressure {
		return fmt.Sprintf("memory pressure %.0f", *p.Memory)
	}
	if p.Io != nil && *p.Io >= IOPressure {
		return fmt.Sprintf("disk pressure %.0f", *p.Io)
	}
	if p.MemoryLevel == nil && v.Capacity.Memory > 0 && float64(v.MemoryAvailable) < AvailableShare*float64(v.Capacity.Memory) {
		return gigabytes(v.MemoryAvailable) + " memory available"
	}
	for _, disk := range v.Disks {
		if disk.Free < DiskFree {
			return gigabytes(disk.Free) + " free on " + disk.Path
		}
	}
	return ""
}

func gigabytes(bytes int) string {
	return fmt.Sprintf("%.1f GB", float64(bytes)/1e9)
}
