package daemon

import (
	"context"

	attngit "github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

type vitalsReader interface {
	Read(ctx context.Context, folders []string, atOnce bool) (machinevitals.Vitals, error)
}

func (d *Daemon) vitalsHere(ctx context.Context, msg protocol.MachineVitalsMessage) (protocol.MachineVitals, error) {
	folders := []string{attngit.ExpandPath(d.setting(setting.ProjectsDirectory)), d.dataRoot}
	v, err := d.vitals.Read(ctx, folders, protocol.Deref(msg.AtOnce))
	if err != nil {
		return protocol.MachineVitals{}, err
	}
	return wireVitals(v), nil
}

func wireVitals(v machinevitals.Vitals) protocol.MachineVitals {
	out := protocol.MachineVitals{
		Capacity:        protocol.MachineCapacity{Cores: v.Capacity.Cores, Memory: int(v.Capacity.Memory), Os: v.Capacity.OS, Arch: v.Capacity.Arch},
		CpuBusyCores:    v.BusyCores,
		CpuWindowMs:     int(v.Window.Milliseconds()),
		Load1:           v.Load1,
		MemoryAvailable: int(v.MemoryAvailable),
		Pressure:        protocol.MachinePressure{Cpu: v.Pressure.CPU, Memory: v.Pressure.Memory, Io: v.Pressure.IO},
		Disks:           make([]protocol.MachineDisk, 0, len(v.Disks)),
	}
	if v.Pressure.MemoryLevel != "" {
		out.Pressure.MemoryLevel = protocol.Ptr(protocol.MachineMemoryLevel(v.Pressure.MemoryLevel))
	}
	for _, disk := range v.Disks {
		out.Disks = append(out.Disks, protocol.MachineDisk{Path: disk.Path, Free: int(disk.Free), Total: int(disk.Total)})
	}
	return out
}
