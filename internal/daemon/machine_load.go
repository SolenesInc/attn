package daemon

import (
	"cmp"
	"context"
	"maps"
	"math"
	"slices"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
)

const MachineLoadTimer stepclock.Name = "machine-load"

// loadEvery is Victor's choice on ask a-1y42sr. A reading costs its daemon 19 ms of CPU on the MacBook Air (1,273
// processes), 23 ms on oma (422) and 26 ms on ai-sandbox (399), about 0.2% of one core (s-6gfarz, 2026-12-25).
const loadEvery = 10 * time.Second

// loadKept is an hour of readings, the last hour Victor chose on ask a-34ptar.
const loadKept = 360

const megabyte = 1_000_000

type loadOwner struct {
	kind protocol.MachineProcessOwnerKind
	id   string
}

type ownedLoad struct {
	owner    loadOwner
	cores    float32
	memoryMB int32
}

type loadReading struct {
	at       int64
	cores    float32
	memoryMB int32
	owners   []ownedLoad
}

type namedOwner struct {
	name string
	last int64
}

type machineLoad struct {
	vitals    *machinevitals.Sampler
	processes *machinevitals.Processes

	mu       sync.Mutex
	readings []loadReading
	names    map[loadOwner]namedOwner
}

func newMachineLoad(clock *stepclock.Clock) *machineLoad {
	return &machineLoad{vitals: machinevitals.New(clock), processes: machinevitals.NewProcesses(clock), names: map[loadOwner]namedOwner{}}
}

func ownerOfLoad(owner *protocol.MachineProcessOwner) loadOwner {
	if owner == nil {
		return loadOwner{}
	}
	return loadOwner{kind: owner.Kind, id: protocol.Deref(owner.ID)}
}

func (d *Daemon) runMachineLoadLoop() {
	d.recordMachineLoad()
	d.every(MachineLoadTimer, loadEvery, d.recordMachineLoad)
}

func (d *Daemon) recordMachineLoad() {
	if !d.on(setting.MachinesEnabled) {
		d.load.forget()
		return
	}
	ctx := d.life.Context()
	vitals, err := d.load.vitals.Read(ctx, nil, false)
	if err != nil {
		d.logf("machine load: vitals: %v", err)
		return
	}
	table, err := d.load.processes.Read(ctx)
	if err != nil {
		d.logf("machine load: processes: %v", err)
		return
	}
	d.load.add(d.clock.Now(), vitals, arrangeProcesses(table, d.processRoots(ctx, ""), protocol.MachineProcessesMessage{Limit: len(table.Processes)}))
}

func (l *machineLoad) forget() {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.readings = nil
	clear(l.names)
}

func (l *machineLoad) add(at time.Time, vitals machinevitals.Vitals, processes protocol.MachineProcesses) {
	reading := loadReading{
		at:       at.UnixMilli(),
		cores:    float32(vitals.BusyCores),
		memoryMB: int32((vitals.Capacity.Memory - min(vitals.MemoryAvailable, vitals.Capacity.Memory)) / megabyte),
		owners:   make([]ownedLoad, len(processes.Groups)),
	}
	l.mu.Lock()
	defer l.mu.Unlock()
	for i, group := range processes.Groups {
		owner := ownerOfLoad(group.Owner)
		reading.owners[i] = ownedLoad{owner: owner, cores: float32(group.CpuCores), memoryMB: int32(group.Memory / megabyte)}
		if group.Owner != nil {
			l.names[owner] = namedOwner{name: group.Owner.Name, last: reading.at}
		}
	}
	if len(l.readings) == loadKept {
		copy(l.readings, l.readings[1:])
		l.readings = l.readings[:loadKept-1]
	}
	l.readings = append(l.readings, reading)
	maps.DeleteFunc(l.names, func(_ loadOwner, named namedOwner) bool { return named.last < l.readings[0].at })
}

func hundredths(cores float64) float64 { return math.Round(cores*100) / 100 }

func (l *machineLoad) since(after int64) protocol.MachineLoad {
	l.mu.Lock()
	defer l.mu.Unlock()
	from, _ := slices.BinarySearchFunc(l.readings, after+1, func(r loadReading, at int64) int { return cmp.Compare(r.at, at) })
	readings := l.readings[from:]
	out := protocol.MachineLoad{AtMs: make([]int, len(readings)), CpuCores: make([]float64, len(readings)), MemoryMb: make([]int, len(readings)), Owners: []protocol.MachineOwnerLoad{}}
	at := map[loadOwner]int{}
	for i, reading := range readings {
		out.AtMs[i], out.CpuCores[i], out.MemoryMb[i] = int(reading.at), hundredths(float64(reading.cores)), int(reading.memoryMB)
		for _, owned := range reading.owners {
			index, known := at[owned.owner]
			if !known {
				index = len(out.Owners)
				at[owned.owner] = index
				out.Owners = append(out.Owners, protocol.MachineOwnerLoad{Owner: l.wireOwner(owned.owner), CpuCores: make([]float64, len(readings)), MemoryMb: make([]int, len(readings))})
			}
			out.Owners[index].CpuCores[i] = hundredths(out.Owners[index].CpuCores[i] + float64(owned.cores))
			out.Owners[index].MemoryMb[i] += int(owned.memoryMB)
		}
	}
	return out
}

func (l *machineLoad) wireOwner(owner loadOwner) *protocol.MachineProcessOwner {
	if owner.kind == "" {
		return nil
	}
	out := &protocol.MachineProcessOwner{Kind: owner.kind, Name: l.names[owner].name}
	if owner.id != "" {
		out.ID = protocol.Ptr(owner.id)
	}
	return out
}

func (d *Daemon) loadHere(_ context.Context, msg protocol.MachineLoadMessage) (protocol.MachineLoad, error) {
	load := d.load.since(int64(protocol.Deref(msg.SinceMs)))
	load.NowMs = int(d.clock.Now().UnixMilli())
	return load, nil
}

func (d *Daemon) handleMachineLoad(client *wsClient, msg *protocol.MachineLoadMessage) {
	result := protocol.MachineLoadResultMessage{Event: protocol.EventMachineLoadResult, RequestID: protocol.Deref(msg.RequestID)}
	load, err := d.readLoad(d.life.Context(), *msg, client.selectedProfile())
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Success, result.Load = true, &load
	}
	d.sendToClient(client, result)
}

func (d *Daemon) readLoad(ctx context.Context, msg protocol.MachineLoadMessage, profileID string) (protocol.MachineLoad, error) {
	if !d.on(setting.MachinesEnabled) {
		return protocol.MachineLoad{}, setting.MachinesEnabled.Refusal()
	}
	load, err := callMachine[protocol.MachineLoad](d, ctx, msg)
	if err != nil {
		return load, err
	}
	return d.redactForeignLoad(load, profileID), nil
}

func (d *Daemon) redactForeignLoad(load protocol.MachineLoad, profileID string) protocol.MachineLoad {
	attn := &protocol.MachineProcessOwner{Kind: protocol.MachineProcessOwnerKindAttn, Name: "attn"}
	owners := make([]protocol.MachineOwnerLoad, 0, len(load.Owners))
	attnAt := -1
	for _, owned := range load.Owners {
		if owned.Owner == nil || owned.Owner.Kind != protocol.MachineProcessOwnerKindAttn && !d.isForeignProcessOwner(owned.Owner, profileID) {
			owners = append(owners, owned)
			continue
		}
		if attnAt < 0 {
			attnAt = len(owners)
			owned.Owner = attn
			owners = append(owners, owned)
			continue
		}
		for i := range owned.CpuCores {
			owners[attnAt].CpuCores[i] = hundredths(owners[attnAt].CpuCores[i] + owned.CpuCores[i])
			owners[attnAt].MemoryMb[i] += owned.MemoryMb[i]
		}
	}
	total := func(owned protocol.MachineOwnerLoad) (sum float64) {
		for _, cores := range owned.CpuCores {
			sum += cores
		}
		return sum
	}
	slices.SortStableFunc(owners, func(a, b protocol.MachineOwnerLoad) int { return cmp.Compare(total(b), total(a)) })
	load.Owners = owners
	return load
}
