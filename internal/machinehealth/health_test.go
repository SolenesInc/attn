package machinehealth_test

import (
	"testing"

	"github.com/victorarias/attn/internal/machinehealth"
	"github.com/victorarias/attn/internal/protocol"
)

const gb = 1_000_000_000

func linux(busy float64, available int, memoryPSI, ioPSI float64) protocol.MachineVitals {
	return protocol.MachineVitals{
		Capacity:        protocol.MachineCapacity{Cores: 24, Memory: 64 * gb, Os: "linux", Arch: "amd64"},
		CpuBusyCores:    busy,
		MemoryAvailable: available,
		Pressure:        protocol.MachinePressure{Cpu: protocol.Ptr(0.0), Memory: protocol.Ptr(memoryPSI), Io: protocol.Ptr(ioPSI)},
		Disks:           []protocol.MachineDisk{{Path: "/home/me/projects", Free: 400 * gb, Total: 2000 * gb}},
	}
}

func mac(busy float64, available int, level protocol.MachineMemoryLevel) protocol.MachineVitals {
	return protocol.MachineVitals{
		Capacity:        protocol.MachineCapacity{Cores: 10, Memory: 32 * gb, Os: "darwin", Arch: "arm64"},
		CpuBusyCores:    busy,
		MemoryAvailable: available,
		Pressure:        protocol.MachinePressure{MemoryLevel: protocol.Ptr(level)},
		Disks:           []protocol.MachineDisk{{Path: "/Users/me/projects", Free: 200 * gb, Total: 1000 * gb}},
	}
}

func withDisk(v protocol.MachineVitals, free int) protocol.MachineVitals {
	v.Disks = append(v.Disks, protocol.MachineDisk{Path: "/data", Free: free, Total: 500 * gb})
	return v
}

func TestHealthFollowsTheRule(t *testing.T) {
	for _, c := range []struct {
		name   string
		vitals protocol.MachineVitals
		health protocol.MachineHealth
		reason string
	}{
		{"an idle Linux machine is ok", linux(0.4, 43*gb, 0, 0), protocol.MachineHealthOk, ""},
		{"a Linux machine building on most of its cores with nothing waiting is busy", linux(22.1, 30*gb, 0.4, 1.2), protocol.MachineHealthBusy, "22.1 of 24 cores busy"},
		{"cores in use below the busy share stay ok", linux(12, 30*gb, 0, 0), protocol.MachineHealthOk, ""},
		{"memory stalls make a Linux machine strained even while its cores are busy", linux(23, 2*gb+500_000_000, 31, 2), protocol.MachineHealthStrained, "memory pressure 31"},
		{"disk stalls make a Linux machine strained", linux(3, 40*gb, 0, 55), protocol.MachineHealthStrained, "disk pressure 55"},
		{"a Linux machine with almost no memory available is strained before its kernel stalls", linux(1, 1*gb+100_000_000, 0.5, 0), protocol.MachineHealthStrained, "1.1 GB memory available"},
		{"a nearly full volume makes a machine strained", withDisk(linux(1, 40*gb, 0, 0), 3*gb), protocol.MachineHealthStrained, "3.0 GB free on /data"},
		{"an idle Mac is ok", mac(1.6, 9*gb, protocol.MachineMemoryLevelNormal), protocol.MachineHealthOk, ""},
		{"a Mac keeps little memory available while healthy, so only its kernel's level strains it", mac(2, 300_000_000, protocol.MachineMemoryLevelNormal), protocol.MachineHealthOk, ""},
		{"a Mac whose kernel warns of memory pressure is strained", mac(2, 300_000_000, protocol.MachineMemoryLevelWarn), protocol.MachineHealthStrained, "memory pressure warn"},
		{"a Mac at critical memory pressure is strained", mac(9.8, 100_000_000, protocol.MachineMemoryLevelCritical), protocol.MachineHealthStrained, "memory pressure critical"},
		{"a Mac with most cores in use is busy", mac(8.5, 6*gb, protocol.MachineMemoryLevelNormal), protocol.MachineHealthBusy, "8.5 of 10 cores busy"},
	} {
		t.Run(c.name, func(t *testing.T) {
			health, reason := machinehealth.Of(c.vitals)
			if health != c.health || reason != c.reason {
				t.Errorf("health = %s (%q), want %s (%q)", health, reason, c.health, c.reason)
			}
		})
	}
}
