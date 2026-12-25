package main_test

import (
	"context"
	"os"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/testworld"
)

func TestMachineLsPrintsEveryMachineAndKeepsTheAgentsOfAnOutpostCutOff(t *testing.T) {
	t.Parallel()
	home, outpost := testworld.NewStack(t), testworld.NewStack(t)
	home.Vars = append(home.Vars, machinevitals.EnvVitals+"=")
	outpost.Vars = append(outpost.Vars, "SHELL=/bin/bash", machinevitals.EnvVitals+"=")
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	app := pair.App
	defer home.FireTimers(machinevitals.WindowTimer)()
	defer outpost.FireTimers(machinevitals.WindowTimer)()

	if off := home.Attn("machine", "ls"); off.Code == 0 || !strings.Contains(off.Stderr, "machines_enabled") {
		t.Fatalf("attn machine ls with the feature off = %+v; want a refusal that names machines_enabled", off)
	}
	requireStdout(t, home.Attn("settings", "set", "machines_enabled", "true"), "true")
	shop := outpost.Path("shop")
	if err := os.MkdirAll(shop, 0o755); err != nil {
		t.Fatal(err)
	}
	home.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), shop, func(m *protocol.SpawnSessionMessage) { m.Host = &pair.Host })
	desk := home.Path("desk")
	if err := os.MkdirAll(desk, 0o755); err != nil {
		t.Fatal(err)
	}
	stopped := home.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), desk)

	var read protocol.MachinesResult
	first := home.Attn("machine", "ls", "--json")
	if first.Code != 0 {
		t.Fatalf("attn machine ls --json exited %d: %s", first.Code, first.Stderr)
	}
	first.JSON(t, &read)
	if len(read.Machines) != 2 || read.Machines[1].Vitals == nil {
		t.Fatalf("right after machines_enabled turned on, attn machine ls read %+v; want the outpost's vitals", read.Machines)
	}

	terminal := app.Terminal(stopped)
	home.Stop()
	killTerminalHost(t, home.Dir, terminal)
	home.Start()
	app = home.App()
	outpostStateOnConnect(app, "outpost", protocol.OutpostStateConnected)
	if s := initialSession(t, app, stopped); s.State != protocol.SessionStateRecoverable {
		t.Fatalf("the home's shell whose terminal was killed came back %s, want recoverable", s.State)
	}
	listed := home.Attn("machine", "ls", "--json")
	if listed.Code != 0 {
		t.Fatalf("attn machine ls --json after the home restarted exited %d: %s", listed.Code, listed.Stderr)
	}
	listed.JSON(t, &read)
	if live := []int{read.Machines[0].Agents.Live, read.Machines[1].Agents.Live}; live[0] != 0 || live[1] != 1 {
		t.Errorf("live agents after the home's shell stopped = %v; want 0 at the home and 1 on the outpost", live)
	}
	shown := home.Attn("machine", "ls")
	if shown.Code != 0 {
		t.Fatalf("attn machine ls exited %d: %s", shown.Code, shown.Stderr)
	}
	for _, machine := range read.Machines {
		if machine.Health == protocol.MachineHealthUnreachable {
			t.Errorf("%s reads unreachable while its bridge is up: %s", machine.Name, protocol.Deref(machine.Reason))
		}
		requireMachineLine(t, shown.Stdout, machine.Name, fmtCores(machine))
		if health := healthShown(shown.Stdout, machine.Name); !slices.Contains([]string{"ok", "busy", "strained"}, health) {
			t.Errorf("attn machine ls shows %s's health as %q; want ok, busy or strained while its bridge is up", machine.Name, health)
		}
	}
	t.Logf("attn machine ls:\n%s", shown.Stdout)

	pair.Disconnect()
	outpostReachSince(app, 0, "outpost", protocol.OutpostReachUnreachable)
	cut := home.Attn("machine", "ls")
	if cut.Code != 0 {
		t.Fatalf("attn machine ls after the bridge was cut exited %d: %s", cut.Code, cut.Stderr)
	}
	requireMachineLine(t, cut.Stdout, "outpost", "unreachable", "the bridge is down", "   1   ")
	t.Logf("attn machine ls after the bridge was cut:\n%s", cut.Stdout)
}

func TestMachinePsListsAnOutpostShellsProcessUnderItsSession(t *testing.T) {
	t.Parallel()
	home, outpost := testworld.NewStack(t), testworld.NewStack(t)
	outpost.Vars = append(outpost.Vars, "SHELL=/bin/bash")
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	app := pair.App
	for _, window := range []stepclock.Name{machinevitals.ProcessWindowTimer, machinevitals.WindowTimer} {
		go outpost.Clock().FireEach(t.Context(), window)
	}

	if off := home.Attn("machine", "ps", "outpost"); off.Code == 0 || !strings.Contains(off.Stderr, "machines_enabled") {
		t.Fatalf("attn machine ps with the feature off = %+v; want a refusal that names machines_enabled", off)
	}
	requireStdout(t, home.Attn("settings", "set", "machines_enabled", "true"), "true")
	shop := outpost.Path("shop")
	if err := os.MkdirAll(shop, 0o755); err != nil {
		t.Fatal(err)
	}
	session := home.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), shop, func(m *protocol.SpawnSessionMessage) { m.Host = &pair.Host })
	app.TypeLine(session, "sh -c 'echo started-$((1+1))-$$; exec sleep 31339'")
	app.AwaitScreen(session, "started-2-")

	listed := home.Attn("machine", "ps", "outpost", "--filter", "31339", "--json")
	if listed.Code != 0 {
		t.Fatalf("attn machine ps outpost --json exited %d: %s", listed.Code, listed.Stderr)
	}
	var processes protocol.MachineProcesses
	listed.JSON(t, &processes)
	i := slices.IndexFunc(processes.Groups, func(g protocol.MachineProcessGroup) bool {
		return g.Owner != nil && g.Owner.Kind == protocol.MachineProcessOwnerKindSession && protocol.Deref(g.Owner.ID) == session
	})
	if i < 0 {
		t.Fatalf("attn machine ps outpost --filter 31339 = %+v; want the shell's process under the session %s", processes, session)
	}
	group := processes.Groups[i]
	if group.Count != 1 || group.Processes[0].Memory == nil || group.Memory != *group.Processes[0].Memory {
		t.Errorf("the group's totals are %d processes and %d bytes; want those of its one process, %v bytes", group.Count, group.Memory, group.Processes[0].Memory)
	}
	shown := home.Attn("machine", "ps", "outpost", "--filter", "31339")
	if shown.Code != 0 || !strings.Contains(shown.Stdout, group.Owner.Name+" (session)") || !strings.Contains(shown.Stdout, "sleep 31339") {
		t.Fatalf("attn machine ps outpost --filter 31339 printed (exit %d):\n%s%s\nwant the session's line and the sleep under it", shown.Code, shown.Stdout, shown.Stderr)
	}
	t.Logf("attn machine ps outpost --filter 31339:\n%s", shown.Stdout)

	ctx, cancel := context.WithTimeout(t.Context(), fakeagent.HangGuard)
	defer cancel()
	armings := outpost.Clock().Armings()
	outpost.Advance(10 * time.Second)
	if !outpost.Clock().AwaitArmedSince(ctx, daemon.MachineLoadTimer, armings) {
		t.Fatalf("the outpost took no reading of its load within %s", fakeagent.HangGuard)
	}
	recorded := testworld.Request(app, protocol.MachineLoadMessage{Cmd: protocol.CmdMachineLoad, Host: pair.Host, RequestID: protocol.Ptr("load")}, protocol.EventMachineLoadResult, func(m protocol.MachineLoadResultMessage) bool { return m.RequestID == "load" })
	if !slices.ContainsFunc(protocol.Deref(recorded.Load).Owners, func(o protocol.MachineOwnerLoad) bool {
		return o.Owner != nil && protocol.Deref(o.Owner.ID) == session && o.MemoryMb[0] > 0
	}) {
		t.Errorf("machine_load of the outpost after a reading = %+v (%s); want the session %s with its memory", recorded, protocol.Deref(recorded.Error), session)
	}
}

func fmtCores(machine protocol.MachineReading) string {
	return " of " + strconv.Itoa(machine.Vitals.Capacity.Cores) + " "
}

func healthShown(table, name string) string {
	for line := range strings.Lines(table) {
		if fields := strings.Fields(line); len(fields) > 1 && fields[0] == name {
			return fields[1]
		}
	}
	return ""
}

func requireMachineLine(t *testing.T, table, name string, want ...string) {
	t.Helper()
	for line := range strings.Lines(table) {
		if !strings.HasPrefix(line, name+" ") {
			continue
		}
		for _, w := range want {
			if !strings.Contains(line, w) {
				t.Errorf("the line for %s is %q; want it to hold %q", name, line, w)
			}
		}
		return
	}
	t.Errorf("attn machine ls printed no line for %s:\n%s", name, table)
}
