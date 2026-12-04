// Package machinehealth derives the one health word every consumer of a machine reading shows (D8 of s-q3a6rm).
package machinehealth

import (
	"fmt"

	"github.com/victorarias/attn/internal/protocol"
)

// BusyShare of a machine's cores in use makes it busy.
const BusyShare = 0.8

// MemoryPressure is the PSI "some avg10" percentage of memory stalls past which work waits on memory (Linux).
const MemoryPressure = 10.0

// IOPressure is the PSI "some avg10" percentage of IO stalls past which work waits on the disk (Linux).
const IOPressure = 40.0

// AvailableShare of memory left available makes a Linux machine strained. macOS keeps little memory available while
// healthy, so its kernel's pressure level decides instead.
const AvailableShare = 0.05

// DiskFree below this on a watched volume makes a machine strained.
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
