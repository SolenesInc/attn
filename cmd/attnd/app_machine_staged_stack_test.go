package main

import (
	"bytes"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// stagedAppMachine is an app machine run from a source install, joined to its home by dialing it, and the home's
// ssh outpost, which reports linux/arm64. All three run the install's old build. Only the app machine reaches the
// home over ssh: nothing routes from the home to the app machine.
type stagedAppMachine struct {
	*sourceInstall
	ssh               *testworld.SSH
	home, box         *testworld.Stack
	homeApp           *testworld.Peer
	laptopRow, boxRow string
	old               string
}

// newStagedAppMachine builds the fleet; arm runs before any daemon starts, to arm the app machine's pause points.
func newStagedAppMachine(t *testing.T, arm func(*stagedAppMachine)) *stagedAppMachine {
	t.Helper()
	laptop := newSourceInstall(t)
	w := &stagedAppMachine{sourceInstall: laptop, ssh: testworld.NewSSH(t), home: testworld.NewStack(t), box: testworld.NewStack(t), old: filepath.Join(laptop.tree, "bin", "attn")}
	for _, s := range []*testworld.Stack{w.home, w.box} {
		s.RunFrom(w.old)
	}
	for _, s := range []*testworld.Stack{w.home, w.box} {
		s.Vars = append(s.Vars, "SHELL=/bin/bash")
	}
	for _, s := range []*testworld.Stack{laptop.stack, w.home, w.box} {
		w.ssh.Use(s.World)
	}
	laptop.stack.InstallsOnOutposts(laptop.target, "")
	laptop.expectRestart()
	arm(w)
	for _, s := range []*testworld.Stack{w.home, w.box, laptop.stack} {
		s.Start()
	}
	laptop.stack.FreeWSPort()
	w.ssh.Route("home", w.home)
	w.ssh.Route("box", w.box)
	w.ssh.MachineCommand(w.box, "uname", "echo Linux aarch64")
	w.homeApp = w.home.App()
	if joined := requireAttn(t, laptop.stack, "enrollment", "join", "--name", "laptop", "home"); !strings.Contains(joined, "(bridged)") {
		t.Fatalf("the app machine joined its home without a bridge: %s", joined)
	}
	w.laptopRow = awaitOutpost(w.homeApp, func(row protocol.OutpostInfo) bool {
		return row.Name == "laptop" && row.State == protocol.OutpostStateConnected
	}).ID
	w.homeApp.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "box", Destination: "box"})
	w.boxRow = awaitOutpost(w.homeApp, func(row protocol.OutpostInfo) bool {
		return row.Name == "box" && row.State == protocol.OutpostStateConnected
	}).ID
	t.Cleanup(func() {
		if t.Failed() {
			for _, s := range []*testworld.Stack{laptop.stack, w.home, w.box} {
				s.LogDaemonTail()
			}
		}
	})
	return w
}

func requireAttn(t *testing.T, s *testworld.Stack, args ...string) string {
	t.Helper()
	result := s.Attn(args...)
	if result.Code != 0 {
		t.Fatalf("attn %v exited %d: %s", args, result.Code, result.Stderr)
	}
	return result.Stdout
}

type fleetShell struct {
	id, pidPath string
	before      []byte
}

// spawnShells starts a shell on the home, its outpost and the app machine, each from the home's app.
func (w *stagedAppMachine) spawnShells(t *testing.T) []fleetShell {
	t.Helper()
	var shells []fleetShell
	for _, on := range []struct {
		stack *testworld.Stack
		host  string
	}{{w.home, ""}, {w.box, w.boxRow}, {w.stack, w.laptopRow}} {
		host := on.host
		id := w.home.Spawn(w.homeApp, fakeagent.Harness(protocol.SessionAgentShell), on.stack.Path("shell"), func(m *protocol.SpawnSessionMessage) {
			if host != "" {
				m.Host = &host
			}
		})
		shell := fleetShell{id: id, pidPath: on.stack.Path("shell.pid")}
		shell.before = shellPID(t, w.homeApp, id, shell.pidPath, "before")
		shells = append(shells, shell)
	}
	return shells
}

func (w *stagedAppMachine) requireSameShells(t *testing.T, app *testworld.Peer, shells []fleetShell) {
	t.Helper()
	for _, shell := range shells {
		if after := shellPID(t, app, shell.id, shell.pidPath, "after"); !bytes.Equal(after, shell.before) {
			t.Fatalf("shell %s changed pid across the update: %s -> %s", shell.id, shell.before, after)
		}
	}
}

// requireStagedNotSwitched checks the home and its outpost hold the new build staged beside their old one, and the
// home still answers on its old build.
func (w *stagedAppMachine) requireStagedNotSwitched(t *testing.T) {
	t.Helper()
	if version := homeVersion(t, w.home); version != "1.0.0" {
		t.Fatalf("the home answered on %s while it staged", version)
	}
	for name, s := range map[string]*testworld.Stack{"home": w.home, "outpost": w.box} {
		install := w.ssh.InstallPath(s)
		if !bytes.Equal(fileBytes(t, install), fileBytes(t, w.old)) {
			t.Fatalf("the %s switched before every machine staged", name)
		}
		if staged, err := filepath.Glob(filepath.Join(filepath.Dir(install), ".attnd-install-*")); err != nil || len(staged) != 1 {
			t.Fatalf("staged attnd on the %s: %v %v", name, staged, err)
		}
	}
	if held, _ := filepath.Glob(filepath.Join(w.home.Dir, "outpost-builds", "*", "arm64", "attnd")); len(held) != 1 {
		t.Fatalf("the home's cache holds no linux/arm64 build after stage-fleet named it: %v", held)
	}
}

// requireFleetSwitched checks every machine runs the new build and the home's outpost and app machine are connected
// on it, then returns the home's fleet run.
func (w *stagedAppMachine) requireFleetSwitched(t *testing.T, app *testworld.Peer) protocol.UpdateRun {
	t.Helper()
	fleet := finalRun(app)
	if fleet.InstallKind != "fleet" || fleet.Phase != protocol.UpdatePhaseDone {
		t.Fatalf("the home's fleet run: %s %s %q %+v", fleet.InstallKind, fleet.Phase, protocol.Deref(fleet.Outcome), fleet.Outposts)
	}
	for _, row := range fleet.Outposts {
		if row.State != protocol.UpdateOutpostStateDone {
			t.Fatalf("the home's fleet run left %s %s: %+v", protocol.Deref(row.Role), row.Name, row)
		}
	}
	for _, name := range []string{"laptop", "box"} {
		awaitOutpost(app, func(row protocol.OutpostInfo) bool {
			return row.Name == name && row.State == protocol.OutpostStateConnected && strings.Contains(protocol.Deref(row.Build), "2.0.0")
		})
	}
	if version := homeVersion(t, w.home); version != "2.0.0" {
		t.Fatalf("the home runs %s after the update", version)
	}
	for name, path := range map[string]string{"home": w.ssh.InstallPath(w.home), "outpost": w.ssh.InstallPath(w.box), "app machine": filepath.Join(w.tree, "bin", "attn")} {
		if !bytes.Equal(fileBytes(t, path), fileBytes(t, w.target)) {
			t.Fatalf("the %s's attn at %s is not the new build", name, path)
		}
	}
	return fleet
}

func (w *stagedAppMachine) awaitOwnRestart() {
	resume := w.finished.Take()
	w.stack.AwaitDaemonReplaced()
	resume()
}

func TestAStagedTreeOnAnAppMachineStagesItsHomeAndTheHomesOutpostBeforeAnyMachineSwitches(t *testing.T) {
	var staged *testworld.Pause
	w := newStagedAppMachine(t, func(w *stagedAppMachine) { staged = w.stack.PauseAt(pausepoint.UpdateOutpostsStaged) })
	shells := w.spawnShells(t)

	update := startStagedUpdate(w.sourceInstall, stagedCheckout(t, w.sourceInstall))
	release := staged.Take()
	w.requireStagedNotSwitched(t)
	rows := w.home.App().Initial.Outposts
	for _, name := range []string{"laptop", "box"} {
		at := slices.IndexFunc(rows, func(row protocol.OutpostInfo) bool { return row.Name == name })
		if at < 0 || rows[at].State != protocol.OutpostStateConnected || !strings.Contains(protocol.Deref(rows[at].Build), "1.0.0") {
			t.Fatalf("%s is not connected on the old build while the fleet staged: %+v", name, rows)
		}
	}
	release()

	w.awaitOwnRestart()
	redial := w.stack.FireTimers(bridge.RetryTimer)
	w.home.AwaitDaemonReplaced()
	result := update.Wait()
	redial()
	if result.Code != 0 || !strings.Contains(result.Stdout, "Update run: done") || !strings.Contains(result.Stdout, "runs it too") {
		t.Fatalf("update start on the app machine: %+v", result)
	}
	w.box.AwaitDaemonReplaced()
	app := w.home.App()
	fleet := w.requireFleetSwitched(t, app)
	w.requireSameShells(t, app, shells)
	t.Logf("update start printed:\n%s\nthe home's run: %s", result.Stdout, protocol.Deref(fleet.Outcome))
}

// The home runs the build the app machine cross-built for it, outside any app tree and away from its checkout, so
// only the app machine can build main for the fleet, whichever app the user presses Update in.
func TestUpdateFromAnyAppAtAHomeTheAppMachineBuiltForBuildsMainThereAndBringsTheHomeAndItsOutpostToIt(t *testing.T) {
	for _, from := range []struct {
		name string
		app  func(*stagedAppMachine) *testworld.Peer
	}{
		{"the app the app machine relays", func(w *stagedAppMachine) *testworld.Peer { return w.stack.App() }},
		{"an app at the home", func(w *stagedAppMachine) *testworld.Peer { return w.homeApp }},
	} {
		t.Run(from.name, func(t *testing.T) {
			w := newStagedAppMachine(t, func(*stagedAppMachine) {})
			shells := w.spawnShells(t)
			requester := shells[0].id
			requestUpdateBecause(t, w.home, requester, "needs main")

			run := startUpdate(t, from.app(w))
			if run.InstallKind != "source" {
				t.Fatalf("Update started a %s run, want the app machine's source run", run.InstallKind)
			}
			w.awaitOwnRestart()
			redial := w.stack.FireTimers(bridge.RetryTimer)
			w.home.AwaitDaemonReplaced()
			own := finalRun(w.stack.MachineApp())
			redial()
			if own.Phase != protocol.UpdatePhaseDone || !strings.Contains(protocol.Deref(own.Outcome), "runs it too") {
				t.Fatalf("the app machine's run: %s %q %+v", own.Phase, protocol.Deref(own.Outcome), own.Outposts)
			}
			if built := string(fileBytes(t, w.built)); !strings.Contains(built, w.originHead) {
				t.Fatalf("the app machine built %q, want origin's main %s", built, w.originHead)
			}
			w.box.AwaitDaemonReplaced()
			app := w.home.App()
			fleet := w.requireFleetSwitched(t, app)
			w.requireSameShells(t, app, shells)
			if !slices.Contains(fleet.Requesters, requester) {
				t.Fatalf("the home's run left out the agent that asked for the update: %v", fleet.Requesters)
			}
			if inbox := inboxText(t, w.home, requester); !strings.Contains(inbox, "attn update finished") {
				t.Fatalf("the agent that asked heard nothing of the update: %s", inbox)
			}
		})
	}
}

func TestAnAppMachineThatInstalledWithItsHomeAwayStagesTheHomesOutpostBeforeTheHomeSwitches(t *testing.T) {
	var homeStaged *testworld.Pause
	w := newStagedAppMachine(t, func(w *stagedAppMachine) { homeStaged = w.stack.PauseAt(pausepoint.HomeUpdateStaged) })
	shells := w.spawnShells(t)
	heard := updateStatus(t, w.stack)
	w.ssh.Fail("home", "ssh: connect to host home port 22: Connection refused")
	away := updateStatus(t, w.stack)
	if !slices.Equal(away.FleetPlatforms, heard.FleetPlatforms) || !slices.Contains(away.FleetPlatforms, "linux/arm64") || protocol.Deref(away.Outpost) != "laptop" {
		t.Fatalf("the app machine's fleet with its home away: %v as %q, heard %v", away.FleetPlatforms, protocol.Deref(away.Outpost), heard.FleetPlatforms)
	}

	update := startStagedUpdate(w.sourceInstall, stagedCheckout(t, w.sourceInstall))
	w.awaitOwnRestart()
	result := update.Wait()
	if result.Code != 0 || !strings.Contains(result.Stdout, "Update run: done") || !strings.Contains(result.Stdout, ": skipped (unreachable)") {
		t.Fatalf("update start with the home away: %+v", result)
	}

	w.ssh.Restore("home")
	redial := w.stack.FireTimers(bridge.RetryTimer)
	release := homeStaged.Take()
	w.requireStagedNotSwitched(t)
	run := w.home.App().Initial.UpdateRun
	if run == nil || run.InstallKind != "fleet" || run.Phase != protocol.UpdatePhaseApplying {
		t.Fatalf("the home's run while its outpost staged: %+v", run)
	}
	for _, row := range run.Outposts {
		if row.Name == "box" && row.State != protocol.UpdateOutpostStateStaged {
			t.Fatalf("the outpost before the home switched: %+v", row)
		}
	}
	release()
	w.home.AwaitDaemonReplaced()
	w.box.AwaitDaemonReplaced()
	app := w.home.App()
	w.requireFleetSwitched(t, app)
	redial()
	w.requireSameShells(t, app, shells)
	t.Logf("update start printed:\n%s", result.Stdout)
}
