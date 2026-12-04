package main_test

import (
	"os"
	"slices"
	"strconv"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestMachineLsPrintsEveryMachineAndKeepsTheAgentsOfAnOutpostCutOff(t *testing.T) {
	home, outpost := testworld.NewStack(t), testworld.NewStack(t)
	outpost.Vars = append(outpost.Vars, "SHELL=/bin/bash")
	copied := outpost.PassesOf(pausepoint.CopyBatchApplied)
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

	var read protocol.MachinesResult
	for answered := false; !answered; {
		<-copied
		listed := home.Attn("machine", "ls", "--json")
		if listed.Code != 0 {
			t.Fatalf("attn machine ls --json exited %d: %s", listed.Code, listed.Stderr)
		}
		listed.JSON(t, &read)
		answered = len(read.Machines) == 2 && read.Machines[1].Vitals != nil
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
