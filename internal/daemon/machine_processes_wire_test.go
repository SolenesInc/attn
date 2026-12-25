package daemon_test

import (
	"context"
	"encoding/json"
	"errors"
	"os/exec"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAMachineListsAShellsProcessUnderItsSessionAndSignalsAProcessOnlyByItsPidAndStartTime(t *testing.T) {
	shell := fakeagent.Harness(protocol.SessionAgentShell)
	w := newWorld(t, shell)
	app := w.App()
	endEachWindow(w, machinevitals.ProcessWindowTimer)

	sleep := exec.Command("sleep", "31338")
	if err := sleep.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = sleep.Process.Kill() })
	if off := listProcesses(app, "", 100000); off.Success || !strings.Contains(protocol.Deref(off.Error), "machines_enabled") {
		t.Fatalf("machine_processes with the feature off = %+v; want a refusal that names machines_enabled", off)
	}
	if off := signalProcess(app, sleep.Process.Pid, time.Now().UTC().Format(time.RFC3339Nano), protocol.MachineSignalTerm); off.Success || !strings.Contains(protocol.Deref(off.Error), "machines_enabled") {
		t.Fatalf("machine_signal with the feature off = %+v; want a refusal that names machines_enabled", off)
	}
	if err := sleep.Process.Signal(syscall.Signal(0)); err != nil {
		t.Fatalf("the sleep ended after a refused signal: %v", err)
	}
	setSetting(t, app, "machines_enabled", "true")

	session := w.Spawn(app, shell, w.Path("shop"))
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	listProcesses(app, "", 100000)
	app.TypeLine(session, "sh -c 'i=0; while [ $i -lt 300000 ]; do i=$((i+1)); done'; echo burned-$((1+1))")
	app.AwaitScreen(session, "burned-2")
	w.clock.Advance(time.Second)
	afterBuild := sessionGroup(listProcesses(app, "", 100000), session)
	if ended := protocol.Deref(afterBuild.EndedCpuCores); ended <= 0 || afterBuild.CpuCores < ended {
		t.Errorf("the session's group after a command that ended counts %.2f cores, %.2f of them ended; want the ended command's CPU in both", afterBuild.CpuCores, ended)
	}

	app.TypeLine(session, "sh -c 'i=0; while [ $i -lt 300000 ]; do i=$((i+1)); done; echo counted-$((1+1)); read end'; echo closed-$((1+1))")
	app.AwaitScreen(session, "counted-2")
	w.clock.Advance(time.Second)
	counted := sessionGroup(listProcesses(app, "", 100000), session).CpuCores
	app.TypeLine(session, "")
	app.AwaitScreen(session, "closed-2")
	w.clock.Advance(time.Second)
	afterEnd := sessionGroup(listProcesses(app, "", 100000), session)
	if ended := protocol.Deref(afterEnd.EndedCpuCores); ended > counted/4 {
		t.Errorf("a command that used %.2f cores by one reading and nothing until it ended counts %.2f cores as ended in the next; want no CPU counted twice", counted, ended)
	}

	app.TypeLine(session, "sh -c 'echo started-$((1+1))-$$; exec sleep 31337'")
	app.AwaitScreen(session, "started-2-")
	pid := startedPID(t, app.Screen(session))

	listed := listProcesses(app, "", 100000)
	group, _, ok := groupOf(listed, pid)
	if !ok {
		t.Fatalf("machine_processes lists no process %d, the shell's sleep: %+v", pid, listed)
	}
	if group.Owner == nil || group.Owner.Kind != protocol.MachineProcessOwnerKindSession || protocol.Deref(group.Owner.ID) != session {
		t.Fatalf("the shell's sleep is under %+v; want the session %s", group.Owner, session)
	}
	if group.Count < 2 || group.Count != len(group.Processes) {
		t.Errorf("the session's group counts %d processes and lists %d; want the shell and its sleep, all listed", group.Count, len(group.Processes))
	}

	byOwner := listProcesses(app, group.Owner.Name, 100000)
	if _, _, ok := groupOf(byOwner, pid); !ok || byOwner.Processes.Total < group.Count {
		t.Fatalf("machine_processes filtered by the owner's name %q = %+v; want the session's %d processes, the sleep among them", group.Owner.Name, byOwner, group.Count)
	}
	top := listProcesses(app, group.Owner.Name, 1)
	if listedRows(top) != 1 || top.Processes.Total != byOwner.Processes.Total {
		t.Fatalf("machine_processes with limit 1 lists %d of %+v; want 1 process of the same total %d", listedRows(top), top.Processes, byOwner.Processes.Total)
	}

	unfolded := listEachGroup(app, 1, session)
	for _, group := range unfolded.Processes.Groups {
		most := 1
		if group.Owner != nil && protocol.Deref(group.Owner.ID) == session {
			most = group.Count
		}
		if len(group.Processes) != min(most, group.Count) {
			t.Errorf("machine_processes with each 1 that unfolds the session lists %d of the %d processes of %+v; want %d", len(group.Processes), group.Count, group.Owner, most)
		}
	}
	if sessionGroup(unfolded, session).Count < 2 || len(unfolded.Processes.Groups) < 2 {
		t.Errorf("machine_processes with each 1 answers %d groups, the session's with %d processes; want the session's shell and sleep, and the groups beside it", len(unfolded.Processes.Groups), sessionGroup(unfolded, session).Count)
	}
	if none := listEachGroup(app, 0, session); none.Success || !strings.Contains(protocol.Deref(none.Error), "each is 0") {
		t.Errorf("machine_processes with each 0 = %+v; want a refusal that names each", none)
	}

	byFilter := listProcesses(app, "31338", 100000)
	_, process, ok := groupOf(byFilter, sleep.Process.Pid)
	if !ok {
		listing, _ := json.Marshal(byFilter)
		t.Fatalf("machine_processes with filter 31338 lists no process %d, the sleep the test started: %s", sleep.Process.Pid, listing)
	}
	started, err := time.Parse(time.RFC3339Nano, process.StartedAt)
	if err != nil {
		t.Fatalf("started_at %q: %v", process.StartedAt, err)
	}

	other := started.Add(time.Second).Format(time.RFC3339Nano)
	refused := signalProcess(app, process.Pid, other, protocol.MachineSignalTerm)
	if refused.Success || !strings.Contains(protocol.Deref(refused.Error), "another process") {
		t.Fatalf("machine_signal with another start time = %+v; want a refusal that says it is another process", refused)
	}
	if err := sleep.Process.Signal(syscall.Signal(0)); err != nil {
		t.Fatalf("the sleep ended after a refused signal: %v", err)
	}

	if sent := signalProcess(app, process.Pid, process.StartedAt, protocol.MachineSignalTerm); !sent.Success {
		t.Fatalf("machine_signal term with the listed start time = %+v; want it sent", sent)
	}
	var exit *exec.ExitError
	if err := sleep.Wait(); !errors.As(err, &exit) || exit.Sys().(syscall.WaitStatus).Signal() != syscall.SIGTERM {
		t.Fatalf("the sleep ended with %v; want SIGTERM", err)
	}
}

func TestAProcessWhoseParentCollectsItLateCountsItsCPUOnce(t *testing.T) {
	shell := fakeagent.Harness(protocol.SessionAgentShell)
	w := newWorld(t, shell)
	app := w.App()
	endEachWindow(w, machinevitals.ProcessWindowTimer)
	setSetting(t, app, "machines_enabled", "true")
	session := w.Spawn(app, shell, w.Path("shop"))
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	listProcesses(app, "", 100000)

	app.TypeLine(session, `perl -e '$| = 1; $SIG{CHLD} = sub { $ended = 1 }; if (!($child = fork)) { $i++ while $i < 1e7; exit }`+
		` select undef, undef, undef, 1 until $ended; print "ended-", 1 + 1, "\n"; <STDIN>; waitpid $child, 0; print "collected-", 1 + 1, "\n"; <STDIN>'`)
	app.AwaitScreen(session, "ended-2")
	w.clock.Advance(time.Second)
	used := sessionGroup(listProcesses(app, "", 100000), session).CpuCores
	app.TypeLine(session, "")
	app.AwaitScreen(session, "collected-2")
	w.clock.Advance(time.Second)
	collected := sessionGroup(listProcesses(app, "", 100000), session)
	if used < 0.05 || protocol.Deref(collected.EndedCpuCores) > used/4 {
		t.Errorf("a process that ended counts %.2f cores until its parent collects it and %.2f cores as ended after; want its CPU counted once, before", used, protocol.Deref(collected.EndedCpuCores))
	}
}

func TestAMachineRecordsItsLoadPerSessionEveryTenSecondsWhileMachinesAreOn(t *testing.T) {
	shell := fakeagent.Harness(protocol.SessionAgentShell)
	w := newWorld(t, shell)
	app := w.App()
	endEachWindow(w, machinevitals.WindowTimer)
	endEachWindow(w, machinevitals.ProcessWindowTimer)
	record := func() {
		w.clock.Advance(10 * time.Second)
		w.awaitTimer(daemon.MachineLoadTimer)
	}

	w.awaitArmed(daemon.MachineLoadTimer)
	if off := readLoad(app, 0); off.Success || !strings.Contains(protocol.Deref(off.Error), "machines_enabled") {
		t.Fatalf("machine_load with the feature off = %+v; want a refusal that names machines_enabled", off)
	}
	setSetting(t, app, "machines_enabled", "true")
	session := w.Spawn(app, shell, w.Path("shop"))
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	record()
	app.TypeLine(session, "sh -c 'i=0; while [ $i -lt 300000 ]; do i=$((i+1)); done'; echo burned-$((1+1))")
	app.AwaitScreen(session, "burned-2")
	record()

	load := recordedLoad(t, app, 0)
	if len(load.AtMs) != 2 || load.AtMs[1]-load.AtMs[0] != 10_000 || load.NowMs != load.AtMs[1] {
		t.Fatalf("after two readings 10 s apart machine_load answers readings at %v, now %d; want both, the last one now", load.AtMs, load.NowMs)
	}
	owned := sessionLoad(load, session)
	if len(owned.CpuCores) != 2 || owned.CpuCores[1] <= owned.CpuCores[0] || len(owned.MemoryMb) != 2 || owned.MemoryMb[1] <= 0 {
		t.Errorf("the session that ran a command before the second reading has %+v; want more CPU in the second and its memory", owned)
	}
	if later := recordedLoad(t, app, load.AtMs[0]); !slices.Equal(later.AtMs, load.AtMs[1:]) || len(sessionLoad(later, session).CpuCores) != 1 {
		t.Errorf("machine_load since the first reading answers readings at %v; want only the second", later.AtMs)
	}

	setSetting(t, app, "machines_enabled", "false")
	record()
	setSetting(t, app, "machines_enabled", "true")
	if load := recordedLoad(t, app, 0); len(load.AtMs) != 0 {
		t.Errorf("after machines_enabled was off for a reading machine_load answers readings at %v; want none kept", load.AtMs)
	}
}

func readLoad(app *testworld.Peer, since int) protocol.MachineLoadResultMessage {
	request := uuid.NewString()
	msg := protocol.MachineLoadMessage{Cmd: protocol.CmdMachineLoad, RequestID: protocol.Ptr(request)}
	if since > 0 {
		msg.SinceMs = protocol.Ptr(since)
	}
	return testworld.Request(app, msg, protocol.EventMachineLoadResult, func(m protocol.MachineLoadResultMessage) bool { return m.RequestID == request })
}

func recordedLoad(t *testing.T, app *testworld.Peer, since int) protocol.MachineLoad {
	t.Helper()
	answer := readLoad(app, since)
	if !answer.Success || answer.Load == nil {
		t.Fatalf("machine_load since %d = %+v; want the recorded load", since, answer)
	}
	return *answer.Load
}

func sessionLoad(load protocol.MachineLoad, session string) protocol.MachineOwnerLoad {
	for _, owned := range load.Owners {
		if owned.Owner != nil && protocol.Deref(owned.Owner.ID) == session {
			return owned
		}
	}
	return protocol.MachineOwnerLoad{}
}

// endEachWindow ends each window named timer as soon as the daemon opens it, until the test ends: a stepped clock
// never lets a measuring window pass on its own.
func endEachWindow(w *world, timer stepclock.Name) {
	ctx, cancel := context.WithCancel(context.Background())
	done := make(chan struct{})
	go func() {
		defer close(done)
		w.clock.FireEach(ctx, timer)
	}()
	w.T.Cleanup(func() {
		cancel()
		<-done
	})
}

func listProcesses(app *testworld.Peer, filter string, limit int) protocol.MachineProcessesResultMessage {
	request := uuid.NewString()
	msg := protocol.MachineProcessesMessage{Cmd: protocol.CmdMachineProcesses, RequestID: protocol.Ptr(request), Sort: protocol.MachineProcessSortMemory, Limit: limit}
	if filter != "" {
		msg.Filter = protocol.Ptr(filter)
	}
	return testworld.Request(app, msg, protocol.EventMachineProcessesResult, func(m protocol.MachineProcessesResultMessage) bool { return m.RequestID == request })
}

func listEachGroup(app *testworld.Peer, each int, expand string) protocol.MachineProcessesResultMessage {
	request := uuid.NewString()
	msg := protocol.MachineProcessesMessage{Cmd: protocol.CmdMachineProcesses, RequestID: protocol.Ptr(request), Sort: protocol.MachineProcessSortMemory, Limit: 100000, Each: protocol.Ptr(each), Expand: protocol.Ptr(expand)}
	return testworld.Request(app, msg, protocol.EventMachineProcessesResult, func(m protocol.MachineProcessesResultMessage) bool { return m.RequestID == request })
}

func signalProcess(app *testworld.Peer, pid int, startedAt string, signal protocol.MachineSignal) protocol.MachineSignalResultMessage {
	request := uuid.NewString()
	msg := protocol.MachineSignalMessage{Cmd: protocol.CmdMachineSignal, RequestID: protocol.Ptr(request), Pid: pid, StartedAt: startedAt, Signal: signal}
	return testworld.Request(app, msg, protocol.EventMachineSignalResult, func(m protocol.MachineSignalResultMessage) bool { return m.RequestID == request })
}

func listedRows(listed protocol.MachineProcessesResultMessage) int {
	rows := 0
	if listed.Processes != nil {
		for _, group := range listed.Processes.Groups {
			rows += len(group.Processes)
		}
	}
	return rows
}

func sessionGroup(listed protocol.MachineProcessesResultMessage, session string) protocol.MachineProcessGroup {
	for _, group := range protocol.Deref(listed.Processes).Groups {
		if group.Owner != nil && protocol.Deref(group.Owner.ID) == session {
			return group
		}
	}
	return protocol.MachineProcessGroup{}
}

func groupOf(listed protocol.MachineProcessesResultMessage, pid int) (protocol.MachineProcessGroup, protocol.MachineProcess, bool) {
	if listed.Processes == nil {
		return protocol.MachineProcessGroup{}, protocol.MachineProcess{}, false
	}
	for _, group := range listed.Processes.Groups {
		for _, process := range group.Processes {
			if process.Pid == pid {
				return group, process, true
			}
		}
	}
	return protocol.MachineProcessGroup{}, protocol.MachineProcess{}, false
}

var startedLine = regexp.MustCompile(`started-2-(\d+)`)

func startedPID(t *testing.T, screen []byte) int {
	t.Helper()
	match := startedLine.FindSubmatch(screen)
	if match == nil {
		t.Fatalf("the shell printed no pid:\n%s", screen)
	}
	pid, _ := strconv.Atoi(string(match[1]))
	return pid
}
