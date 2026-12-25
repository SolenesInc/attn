package daemon

import (
	"cmp"
	"context"
	"math"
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
		if profileID != "" {
			return fallback
		}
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
		return p.CPUCores + p.EndedCores
	}
	filter := strings.ToLower(strings.TrimSpace(protocol.Deref(msg.Filter)))
	groups := map[*protocol.MachineProcessOwner]*processGroup{}
	var kept []machinevitals.Process
	for _, p := range table.Processes {
		owner := ownerOf(p.PID)
		wholeOwner := filter == "" || owner != nil && strings.Contains(strings.ToLower(owner.Name), filter)
		if !wholeOwner && !strings.Contains(strings.ToLower(p.Name), filter) && !strings.Contains(strings.ToLower(p.Command), filter) {
			continue
		}
		if !wholeOwner {
			p.EndedCores = 0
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
		addEnded(&g.group, p.EndedCores)
	}
	slices.SortFunc(kept, func(a, b machinevitals.Process) int {
		return cmp.Or(cmp.Compare(rank(b), rank(a)), cmp.Compare(a.PID, b.PID))
	})
	room := newProcessRoom(msg)
	for _, p := range kept {
		owner := ownerOf(p.PID)
		if !room.takes(owner) {
			continue
		}
		g := groups[owner]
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

type processRoom struct {
	msg    protocol.MachineProcessesMessage
	listed map[string]int
}

func newProcessRoom(msg protocol.MachineProcessesMessage) processRoom {
	return processRoom{msg: msg, listed: map[string]int{}}
}

func (r processRoom) takes(owner *protocol.MachineProcessOwner) bool {
	group, most := "", r.msg.Limit
	if r.msg.Each != nil {
		group = processGroupID(owner)
		if group != protocol.Deref(r.msg.Expand) {
			most = *r.msg.Each
		}
	}
	r.listed[group]++
	return r.listed[group] <= most
}

func processGroupID(owner *protocol.MachineProcessOwner) string {
	switch {
	case owner == nil:
		return "outside"
	case owner.Kind == protocol.MachineProcessOwnerKindAttn:
		return "attn"
	default:
		return protocol.Deref(owner.ID)
	}
}

func addEnded(group *protocol.MachineProcessGroup, cores float64) {
	if cores > 0 {
		group.CpuCores += cores
		group.EndedCpuCores = protocol.Ptr(protocol.Deref(group.EndedCpuCores) + cores)
	}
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

func (d *Daemon) registerMachineCommands(commands *commandRegistry) {
	onAppCall(commands, protocol.CmdAgentCatalog, besideClient, servedInRecovery, d.handleAgentCatalogWS)
	onApp(commands, protocol.CmdMachinesRead, besideClient, servedInRecovery, d.handleMachinesRead).quiet()
	onApp(commands, protocol.CmdMachineProcesses, besideClient, servedInRecovery, d.handleMachineProcesses).quiet()
	onApp(commands, protocol.CmdMachineLoad, besideClient, servedInRecovery, d.handleMachineLoad).quiet()
	onApp(commands, protocol.CmdMachineSignal, besideClient, servedInRecovery, d.handleMachineSignal)
	onApp(commands, protocol.CmdHarnessLogo, holdsClient, servedInRecovery, d.handleHarnessLogo).quiet()
	onApp(commands, protocol.CmdHarnessModels, besideClient, servedInRecovery, d.handleHarnessModels).quiet()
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
	if protocol.Deref(msg.Each) < 1 && msg.Each != nil {
		return protocol.MachineProcesses{}, protocol.Refuse(protocol.RefusalInvalidInput, "each is %d; list at least 1 process of each group", *msg.Each)
	}
	if d.machineFor(msg.Host).IsLocal() {
		return d.processesHereForProfile(ctx, msg, profileID)
	}
	remoteMsg := msg
	if profileID != "" && strings.TrimSpace(protocol.Deref(msg.Filter)) != "" {
		remoteMsg.Filter = nil
		remoteMsg.Limit, remoteMsg.Each, remoteMsg.Expand = math.MaxInt32, nil, nil
	}
	processes, err := callMachine[protocol.MachineProcesses](d, ctx, remoteMsg)
	if err != nil || profileID == "" {
		return processes, err
	}
	return d.redactForeignProcessOwners(processes, profileID, msg), nil
}

func (d *Daemon) isForeignProcessOwner(owner *protocol.MachineProcessOwner, profileID string) bool {
	if owner == nil {
		return false
	}
	switch owner.Kind {
	case protocol.MachineProcessOwnerKindAttn:
		return false
	case protocol.MachineProcessOwnerKindSession:
		sid := protocol.SessionID(protocol.Deref(owner.ID))
		return sid == "" || d.sessionProfileOwner(sid) != profileID
	case protocol.MachineProcessOwnerKindTerminal:
		tid := harness.TerminalID(protocol.Deref(owner.ID))
		if tid == "" {
			return true
		}
		sid := d.terminals().owner(tid)
		return sid == "" || d.sessionProfileOwner(sid) != profileID
	default:
		return true
	}
}

func wireProcessRank(p protocol.MachineProcess, sort protocol.MachineProcessSort) float64 {
	if p.CpuCores == nil && p.Memory == nil {
		return -1
	}
	if sort == protocol.MachineProcessSortMemory {
		return float64(protocol.Deref(p.Memory))
	}
	return protocol.Deref(p.CpuCores)
}

func wireGroupRank(g protocol.MachineProcessGroup, sort protocol.MachineProcessSort) float64 {
	if sort == protocol.MachineProcessSortMemory {
		return float64(g.Memory)
	}
	return g.CpuCores
}

func firstGroupPID(g protocol.MachineProcessGroup) int {
	if len(g.Processes) == 0 {
		return 0
	}
	return g.Processes[0].Pid
}

func mergeProcessGroup(into *protocol.MachineProcessGroup, from protocol.MachineProcessGroup) {
	ended := protocol.Deref(from.EndedCpuCores)
	into.Processes = append(into.Processes, from.Processes...)
	into.Count += from.Count
	into.Memory += from.Memory
	into.CpuCores += from.CpuCores - ended
	addEnded(into, ended)
}

func (d *Daemon) redactForeignProcessOwners(processes protocol.MachineProcesses, profileID string, msg protocol.MachineProcessesMessage) protocol.MachineProcesses {
	if profileID == "" || len(processes.Groups) == 0 {
		return processes
	}
	attnOwner := &protocol.MachineProcessOwner{Kind: protocol.MachineProcessOwnerKindAttn, Name: "attn"}
	if filter := strings.ToLower(strings.TrimSpace(protocol.Deref(msg.Filter))); filter != "" {
		return d.filterRedactedProcesses(processes, profileID, msg, filter, attnOwner)
	}
	groups := make([]protocol.MachineProcessGroup, 0, len(processes.Groups))
	attnIdx := -1
	for _, g := range processes.Groups {
		if d.isForeignProcessOwner(g.Owner, profileID) {
			if attnIdx >= 0 {
				mergeProcessGroup(&groups[attnIdx], g)
			} else {
				attnIdx = len(groups)
				g.Owner = attnOwner
				groups = append(groups, g)
			}
			continue
		}
		if g.Owner != nil && g.Owner.Kind == protocol.MachineProcessOwnerKindAttn {
			if attnIdx >= 0 {
				mergeProcessGroup(&groups[attnIdx], g)
				continue
			}
			attnIdx = len(groups)
		}
		groups = append(groups, g)
	}
	if attnIdx >= 0 {
		slices.SortFunc(groups[attnIdx].Processes, func(a, b protocol.MachineProcess) int {
			return cmp.Or(cmp.Compare(wireProcessRank(b, msg.Sort), wireProcessRank(a, msg.Sort)), cmp.Compare(a.Pid, b.Pid))
		})
		if msg.Each != nil {
			room := newProcessRoom(msg)
			groups[attnIdx].Processes = slices.DeleteFunc(groups[attnIdx].Processes, func(protocol.MachineProcess) bool { return !room.takes(attnOwner) })
		}
	}
	slices.SortFunc(groups, func(a, b protocol.MachineProcessGroup) int {
		return cmp.Or(cmp.Compare(wireGroupRank(b, msg.Sort), wireGroupRank(a, msg.Sort)), cmp.Compare(firstGroupPID(a), firstGroupPID(b)))
	})
	processes.Groups = groups
	return processes
}

func (d *Daemon) filterRedactedProcesses(processes protocol.MachineProcesses, profileID string, msg protocol.MachineProcessesMessage, filter string, attnOwner *protocol.MachineProcessOwner) protocol.MachineProcesses {
	type keptProcess struct {
		process protocol.MachineProcess
		group   *processGroup
	}
	var kept []keptProcess
	var attnGroup *processGroup
	groups := make([]*processGroup, 0, len(processes.Groups))
	for _, g := range processes.Groups {
		owner := g.Owner
		isAttn := false
		if d.isForeignProcessOwner(owner, profileID) {
			owner = attnOwner
			isAttn = true
		} else if owner != nil && owner.Kind == protocol.MachineProcessOwnerKindAttn {
			isAttn = true
		}
		ownerMatches := owner != nil && strings.Contains(strings.ToLower(owner.Name), filter)
		var dst *processGroup
		if isAttn {
			dst = attnGroup
		}
		for _, p := range g.Processes {
			if !ownerMatches && !strings.Contains(strings.ToLower(p.Name), filter) && !strings.Contains(strings.ToLower(p.Command), filter) {
				continue
			}
			if dst == nil {
				dst = &processGroup{group: protocol.MachineProcessGroup{Owner: owner, Processes: []protocol.MachineProcess{}}}
				if isAttn {
					attnGroup = dst
				}
				groups = append(groups, dst)
			}
			dst.group.Count++
			if p.CpuCores != nil || p.Memory != nil {
				dst.group.CpuCores += protocol.Deref(p.CpuCores)
				dst.group.Memory += protocol.Deref(p.Memory)
				dst.rank += wireProcessRank(p, msg.Sort)
			}
			kept = append(kept, keptProcess{process: p, group: dst})
		}
		if ended := protocol.Deref(g.EndedCpuCores); ownerMatches && dst != nil {
			addEnded(&dst.group, ended)
			if msg.Sort != protocol.MachineProcessSortMemory {
				dst.rank += ended
			}
		}
	}
	slices.SortFunc(kept, func(a, b keptProcess) int {
		return cmp.Or(cmp.Compare(wireProcessRank(b.process, msg.Sort), wireProcessRank(a.process, msg.Sort)), cmp.Compare(a.process.Pid, b.process.Pid))
	})
	room := newProcessRoom(msg)
	for _, item := range kept {
		if !room.takes(item.group.group.Owner) {
			continue
		}
		item.group.group.Processes = append(item.group.group.Processes, item.process)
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
	out := protocol.MachineProcesses{
		Groups:      make([]protocol.MachineProcessGroup, len(shown)),
		Total:       len(kept),
		CpuWindowMs: processes.CpuWindowMs,
	}
	for i, g := range shown {
		out.Groups[i] = g.group
	}
	return out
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
