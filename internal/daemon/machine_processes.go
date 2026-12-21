package daemon

import (
	"cmp"
	"context"
	"os"
	"slices"
	"strings"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptybackend"
	"github.com/victorarias/attn/internal/setting"
)

func (d *Daemon) processesHere(ctx context.Context, msg protocol.MachineProcessesMessage) (protocol.MachineProcesses, error) {
	return d.processesHereForProfile(ctx, msg, "")
}

func (d *Daemon) processesHereForProfile(ctx context.Context, msg protocol.MachineProcessesMessage, profileID string) (protocol.MachineProcesses, error) {
	table, err := d.processes.Read(ctx)
	if err != nil {
		return protocol.MachineProcesses{}, err
	}
	return arrangeProcesses(table, d.processRoots(ctx, profileID), msg), nil
}

func (d *Daemon) signalHere(_ context.Context, msg protocol.MachineSignalMessage) (struct{}, error) {
	started, err := time.Parse(time.RFC3339Nano, msg.StartedAt)
	if err != nil {
		return struct{}{}, protocol.Refuse(protocol.RefusalInvalidInput, "started_at %q is not an RFC3339 time", msg.StartedAt)
	}
	sig := syscall.SIGTERM
	if msg.Signal == protocol.MachineSignalKill {
		sig = syscall.SIGKILL
	}
	d.logf("machine_signal: %s to pid %d started at %s", msg.Signal, msg.Pid, msg.StartedAt)
	return struct{}{}, machinevitals.Signal(msg.Pid, started, sig)
}

func (d *Daemon) processRoots(ctx context.Context, profileID string) map[int]*protocol.MachineProcessOwner {
	attn := &protocol.MachineProcessOwner{Kind: protocol.MachineProcessOwnerKindAttn, Name: "attn"}
	roots := map[int]*protocol.MachineProcessOwner{os.Getpid(): attn}
	d.programProcessRoots(roots, profileID, attn)
	if hosts, ok := d.ptyBackend.(ptybackend.WorkerProcessProvider); ok {
		for _, pid := range hosts.WorkerPIDs(ctx) {
			roots[pid] = attn
		}
	}
	shells, ok := d.ptyBackend.(ptybackend.ShellProcessProvider)
	if !ok {
		return roots
	}
	sessions := map[protocol.SessionID]*protocol.MachineProcessOwner{}
	for terminal, pid := range shells.ShellPIDs(ctx) {
		roots[pid] = d.terminalOwner(ctx, harness.TerminalID(terminal), sessions, profileID, attn)
	}
	return roots
}

func (d *Daemon) terminalOwner(ctx context.Context, terminal harness.TerminalID, sessions map[protocol.SessionID]*protocol.MachineProcessOwner, profileID string, fallback *protocol.MachineProcessOwner) *protocol.MachineProcessOwner {
	id := d.terminals().owner(terminal)
	if id == "" {
		name := string(terminal)
		if info, ok := d.ptyBackend.(ptybackend.SessionInfoProvider); ok {
			if shell, err := info.SessionInfo(ctx, terminal); err == nil && shell.Title != "" {
				name = shell.Title
			}
		}
		return &protocol.MachineProcessOwner{Kind: protocol.MachineProcessOwnerKindTerminal, ID: protocol.Ptr(string(terminal)), Name: name}
	}
	if owner := sessions[id]; owner != nil {
		return owner
	}
	var session *protocol.Session
	if profileID != "" {
		session = d.profileStore(profileID).GetSession(id)
		if session == nil {
			sessions[id] = fallback
			return fallback
		}
	} else {
		session = d.store.Get(id)
	}
	name := shortSessionID(id)
	if session != nil {
		name = sessionDisplayName(session)
	}
	owner := &protocol.MachineProcessOwner{Kind: protocol.MachineProcessOwnerKindSession, ID: protocol.Ptr(string(id)), Name: name}
	sessions[id] = owner
	return owner
}

type processGroup struct {
	group protocol.MachineProcessGroup
	rank  float64
}

func arrangeProcesses(table machinevitals.ProcessTable, roots map[int]*protocol.MachineProcessOwner, msg protocol.MachineProcessesMessage) protocol.MachineProcesses {
	ownerOf := processOwners(table.Processes, roots)
	rank := func(p machinevitals.Process) float64 {
		if p.Unreadable {
			return -1
		}
		if msg.Sort == protocol.MachineProcessSortMemory {
			return float64(p.Memory)
		}
		return p.CPUCores
	}
	filter := strings.ToLower(strings.TrimSpace(protocol.Deref(msg.Filter)))
	groups := map[*protocol.MachineProcessOwner]*processGroup{}
	var kept []machinevitals.Process
	for _, p := range table.Processes {
		owner := ownerOf(p.PID)
		if filter != "" && !strings.Contains(strings.ToLower(p.Name), filter) && !strings.Contains(strings.ToLower(p.Command), filter) && (owner == nil || !strings.Contains(strings.ToLower(owner.Name), filter)) {
			continue
		}
		kept = append(kept, p)
		g := groups[owner]
		if g == nil {
			g = &processGroup{group: protocol.MachineProcessGroup{Owner: owner, Processes: []protocol.MachineProcess{}}}
			groups[owner] = g
		}
		g.group.Count++
		if !p.Unreadable {
			g.group.CpuCores += p.CPUCores
			g.group.Memory += int(p.Memory)
			g.rank += rank(p)
		}
	}
	slices.SortFunc(kept, func(a, b machinevitals.Process) int {
		return cmp.Or(cmp.Compare(rank(b), rank(a)), cmp.Compare(a.PID, b.PID))
	})
	for _, p := range kept[:min(max(msg.Limit, 0), len(kept))] {
		g := groups[ownerOf(p.PID)]
		process := protocol.MachineProcess{
			Pid: p.PID, StartedAt: p.Started.UTC().Format(time.RFC3339Nano), Name: p.Name, Command: shortCommand(p.Command), User: p.User,
		}
		if !p.Unreadable {
			process.CpuCores, process.Memory = protocol.Ptr(p.CPUCores), protocol.Ptr(int(p.Memory))
		}
		g.group.Processes = append(g.group.Processes, process)
	}
	shown := make([]*processGroup, 0, len(groups))
	for _, g := range groups {
		if len(g.group.Processes) > 0 {
			shown = append(shown, g)
		}
	}
	slices.SortFunc(shown, func(a, b *processGroup) int {
		return cmp.Or(cmp.Compare(b.rank, a.rank), cmp.Compare(a.group.Processes[0].Pid, b.group.Processes[0].Pid))
	})
	out := protocol.MachineProcesses{Groups: make([]protocol.MachineProcessGroup, len(shown)), Total: len(kept), CpuWindowMs: int(table.Window.Milliseconds())}
	for i, g := range shown {
		out.Groups[i] = g.group
	}
	return out
}

func processOwners(processes []machinevitals.Process, roots map[int]*protocol.MachineProcessOwner) func(int) *protocol.MachineProcessOwner {
	parent := make(map[int]int, len(processes))
	for _, p := range processes {
		parent[p.PID] = p.Parent
	}
	owners := map[int]*protocol.MachineProcessOwner{}
	visiting := map[int]bool{}
	var ownerOf func(int) *protocol.MachineProcessOwner
	ownerOf = func(pid int) *protocol.MachineProcessOwner {
		if owner, ok := roots[pid]; ok {
			return owner
		}
		if owner, ok := owners[pid]; ok {
			return owner
		}
		up, known := parent[pid]
		if !known || up <= 0 || visiting[pid] {
			return nil
		}
		visiting[pid] = true
		owner := ownerOf(up)
		delete(visiting, pid)
		owners[pid] = owner
		return owner
	}
	return ownerOf
}

func (d *Daemon) handleMachineProcesses(client *wsClient, msg *protocol.MachineProcessesMessage) {
	result := protocol.MachineProcessesResultMessage{Event: protocol.EventMachineProcessesResult, RequestID: protocol.Deref(msg.RequestID)}
	processes, err := d.readProcesses(d.life.Context(), *msg, client.selectedProfile())
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Success, result.Processes = true, &processes
	}
	d.sendToClient(client, result)
}

func (d *Daemon) handleMachineSignal(client *wsClient, msg *protocol.MachineSignalMessage) {
	result := protocol.MachineSignalResultMessage{Event: protocol.EventMachineSignalResult, RequestID: protocol.Deref(msg.RequestID)}
	err := error(nil)
	if !d.on(setting.MachinesEnabled) {
		err = setting.MachinesEnabled.Refusal()
	} else {
		_, err = callMachine[struct{}](d, d.life.Context(), *msg)
	}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Success = true
	}
	d.sendToClient(client, result)
}

func (d *Daemon) readProcesses(ctx context.Context, msg protocol.MachineProcessesMessage, profileID string) (protocol.MachineProcesses, error) {
	if !d.on(setting.MachinesEnabled) {
		return protocol.MachineProcesses{}, setting.MachinesEnabled.Refusal()
	}
	if msg.Limit < 1 {
		return protocol.MachineProcesses{}, protocol.Refuse(protocol.RefusalInvalidInput, "limit is %d; list at least 1 process", msg.Limit)
	}
	if d.machineFor(msg.Host).IsLocal() {
		return d.processesHereForProfile(ctx, msg, profileID)
	}
	processes, err := callMachine[protocol.MachineProcesses](d, ctx, msg)
	if err != nil || profileID == "" {
		return processes, err
	}
	return d.redactForeignProcessOwners(processes, profileID), nil
}

func (d *Daemon) redactForeignProcessOwners(processes protocol.MachineProcesses, profileID string) protocol.MachineProcesses {
	if profileID == "" || d.store == nil || len(processes.Groups) == 0 {
		return processes
	}
	attnOwner := protocol.MachineProcessOwner{Kind: protocol.MachineProcessOwnerKindAttn, Name: "attn"}
	groups := make([]protocol.MachineProcessGroup, 0, len(processes.Groups))
	attnIdx := -1
	for _, g := range processes.Groups {
		foreign := false
		if g.Owner != nil {
			switch g.Owner.Kind {
			case protocol.MachineProcessOwnerKindSession:
				if sid := protocol.SessionID(protocol.Deref(g.Owner.ID)); sid != "" {
					if owner := d.sessionProfileOwner(sid); owner != "" && owner != profileID {
						foreign = true
					}
				}
			case protocol.MachineProcessOwnerKindProgram:
				foreign = true
			}
		}
		if foreign {
			if attnIdx >= 0 {
				groups[attnIdx].Processes = append(groups[attnIdx].Processes, g.Processes...)
				groups[attnIdx].Count += g.Count
				groups[attnIdx].Memory += g.Memory
				groups[attnIdx].CpuCores += g.CpuCores
			} else {
				attnIdx = len(groups)
				g.Owner = &attnOwner
				groups = append(groups, g)
			}
			continue
		}
		if g.Owner != nil && g.Owner.Kind == protocol.MachineProcessOwnerKindAttn && attnIdx < 0 {
			attnIdx = len(groups)
		}
		groups = append(groups, g)
	}
	processes.Groups = groups
	return processes
}

const defaultProcessLimit = 20

// longestCommand is one page, where Linux cut /proc/<pid>/cmdline before 4.2. A cargo build on oma listed commands of
// up to 46 KB, which made 20 rows 280 KB (s-zgpzmf, 2026-12-05).
const longestCommand = 4096

func shortCommand(command string) string {
	if len(command) <= longestCommand {
		return command
	}
	return strings.ToValidUTF8(command[:longestCommand], "") + "…"
}

func (d *Daemon) runMachinePs(ctx context.Context, caller command.Caller, args command.MachinePsArgs) (any, error) {
	if !d.on(setting.MachinesEnabled) {
		return nil, setting.MachinesEnabled.Refusal()
	}
	place, err := d.readMachine(args.Machine)
	if err != nil {
		return nil, err
	}
	msg := protocol.MachineProcessesMessage{Cmd: protocol.CmdMachineProcesses, Host: place.ID(), Sort: protocol.MachineProcessSort(cmp.Or(args.Sort, string(protocol.MachineProcessSortCpu))), Limit: defaultProcessLimit}
	if args.Filter != "" {
		msg.Filter = protocol.Ptr(args.Filter)
	}
	if args.Limit != nil {
		msg.Limit = int(*args.Limit)
	}
	return d.readProcesses(ctx, msg, caller.Profile)
}
