package main_test

import (
	"encoding/json"
	"os"
	"strconv"
	"strings"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/procwait"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

type reverseWorld struct {
	t            *testing.T
	ssh          *testworld.SSH
	home, laptop *testworld.Stack
	app          *testworld.Peer
	name         string
	homeName     string
}

func newReverseWorld(t *testing.T, opts ...testworld.StackOption) *reverseWorld {
	t.Helper()
	return newReverseWorldWith(t, func(*reverseWorld) {}, opts...)
}

func newReverseWorldWith(t *testing.T, prepare func(*reverseWorld), opts ...testworld.StackOption) *reverseWorld {
	t.Helper()
	w := &reverseWorld{t: t, ssh: testworld.NewSSH(t), home: testworld.NewStack(t, opts...), laptop: testworld.NewStack(t, opts...)}
	prepare(w)
	for _, s := range []*testworld.Stack{w.home, w.laptop} {
		w.ssh.Use(s.World)
		s.Vars = append(s.Vars, "SHELL=/bin/bash")
		s.Start()
	}
	w.ssh.Route("home", w.home)
	w.app = w.home.App()
	w.name = "laptop"
	homeName, err := os.Hostname()
	if err != nil {
		t.Fatal(err)
	}
	w.homeName = homeName
	t.Cleanup(func() {
		if t.Failed() {
			for _, s := range []*testworld.Stack{w.home, w.laptop} {
				s.LogDaemonTail()
			}
		}
	})
	return w
}

func (w *reverseWorld) join() protocol.OutpostInfo {
	w.t.Helper()
	mark := w.app.EventCount()
	requireStdout(w.t, w.laptop.Attn("enrollment", "join", "--name", w.name, "home"), "dial:       home (bridged)")
	return outpostStateSince(w.app, w.name, protocol.OutpostStateConnected, mark)
}

func (w *reverseWorld) status() string {
	w.t.Helper()
	result := w.laptop.Attn("enrollment", "status")
	if result.Code != 0 {
		w.t.Fatalf("enrollment status exited %d: %s", result.Code, result.Stderr)
	}
	return result.Stdout
}

func lastHomeUnreachable(t *testing.T, p *testworld.Peer) protocol.HomeUnreachableMessage {
	t.Helper()
	log := p.Log()
	for i := len(log) - 1; i >= 0; i-- {
		var told protocol.HomeUnreachableMessage
		if json.Unmarshal(log[i], &told) == nil && told.Event == protocol.EventHomeUnreachable {
			return told
		}
	}
	t.Fatal("the app has no home_unreachable")
	return protocol.HomeUnreachableMessage{}
}

// awaitHomeDial waits, as an app on s sees it, until s's dial to its home reads state. While s cannot reach its home
// it answers the app with home_unreachable and closes the connection at the next change, so the app connects again;
// once s is its own home again, the app reads s's own settings.
func awaitHomeDial(t *testing.T, s *testworld.Stack, state string) *testworld.Peer {
	t.Helper()
	for {
		p := s.ConnectApp()
		first := testworld.AwaitEvent(p, "initial_state or home_unreachable", func(e protocol.WebSocketEvent) bool {
			return e.Event == protocol.EventInitialState || e.Event == protocol.EventHomeUnreachable
		})
		if first.Event == protocol.EventInitialState {
			if first.Settings["outpost_state"] != state {
				testworld.Await(p, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
					return m.Settings["outpost_state"] == state
				})
			}
			return p
		}
		if told := lastHomeUnreachable(t, p); told.State == state {
			return p
		}
		p.Closed()
		p.Close()
	}
}

func pidOf(t *testing.T, path string) string {
	t.Helper()
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	return strings.TrimSpace(string(data))
}

func TestAReverseOutpostDialsItsHomeAndRedialsAfterEitherRestarts(t *testing.T) {
	var redialed <-chan struct{}
	w := newReverseWorldWith(t, func(w *reverseWorld) { redialed = w.laptop.PassesOf(pausepoint.HomeBridged) }, testworld.WithAgents(fakeagent.Claude))
	box := testworld.NewStack(t)
	box.Vars = append(box.Vars, "SHELL=/bin/bash")
	box.Start()
	w.ssh.Route("box", box)

	row := w.join()
	<-redialed
	if row.DaemonID == nil || row.HostKeyFingerprint == nil {
		t.Fatalf("the joined machine's row is not pinned: %+v", row)
	}
	w.app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "box", Destination: "box"})
	boxRow := outpostState(w.app, "box", protocol.OutpostStateConnected)
	if !protocol.Deref(row.DialsHome) || protocol.Deref(boxRow.DialsHome) {
		t.Fatalf("dials_home is %v on the machine that dialed and %v on the outpost the home dials; want true and absent", protocol.Deref(row.DialsHome), protocol.Deref(boxRow.DialsHome))
	}
	second := testworld.NewStack(t)
	w.ssh.Use(second.World)
	second.Start()
	for _, taken := range []struct{ name, refusal string }{
		{"LAPTOP", "already has the name \"laptop\""},
		{"Home", "is reserved for the home"},
		{"", "already has the name"},
	} {
		args := []string{"enrollment", "join", "home"}
		if taken.name != "" {
			args = []string{"enrollment", "join", "--name", taken.name, "home"}
		}
		refused := second.Attn(args...)
		if refused.Code == 0 || !strings.Contains(refused.Stderr, taken.refusal) || !strings.Contains(refused.Stderr, "--name") {
			t.Fatalf("join as %q: exit %d, %s%s; want a refusal saying %s and how to pick another name", taken.name, refused.Code, refused.Stdout, refused.Stderr, taken.refusal)
		}
		t.Logf("join as %q: %s", taken.name, strings.TrimSpace(refused.Stderr))
	}
	requireStdout(t, second.Attn("enrollment", "join", "--name", "second", "home"), "dial:       home (bridged)")
	testworld.Await(w.app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		for _, r := range m.Outposts {
			if r.ID != row.ID && r.Name == "second" && r.State == protocol.OutpostStateConnected {
				return true
			}
		}
		return false
	})
	t.Log("a second machine joined the same home by dialing it")
	third := testworld.NewStack(t)
	w.ssh.Use(third.World)
	third.Start()
	intoOutpost := third.Attn("enrollment", "join", "box")
	if intoOutpost.Code == 0 || !strings.Contains(intoOutpost.Stderr, "so no machine can dial it as its home") {
		t.Fatalf("join into an outpost: exit %d, %s%s", intoOutpost.Code, intoOutpost.Stdout, intoOutpost.Stderr)
	}
	w.ssh.Route("third", third)
	intoItself := third.Attn("enrollment", "join", "third")
	if intoItself.Code == 0 || !strings.Contains(intoItself.Stderr, "this machine's own daemon") {
		t.Fatalf("join into itself: exit %d, %s%s", intoItself.Code, intoItself.Stdout, intoItself.Stderr)
	}
	requireLines(t, "status after a refused self-join", third.Attn("enrollment", "status").Stdout, "enrollment: home")
	t.Log("an outpost refuses a machine that dials it, and a machine refuses to join itself")
	for _, refused := range []struct {
		action  string
		command any
	}{
		{"update", protocol.UpdateOutpostMessage{Cmd: protocol.CmdUpdateOutpost, ID: row.ID}},
		{"re-pair", protocol.RepairOutpostMessage{Cmd: protocol.CmdRepairOutpost, ID: row.ID}},
	} {
		w.app.Send(refused.command)
		if got := protocol.Deref(testworld.Refused(w.app).Error); !strings.Contains(got, "dials this home, so the home cannot "+refused.action) {
			t.Fatalf("%s of a machine that dials the home: %q", refused.action, got)
		}
	}
	w.app.Send(protocol.ConnectOutpostInTerminalMessage{Cmd: protocol.CmdConnectOutpostInTerminal, ID: row.ID, RequestID: "connect-reverse"})
	connect := testworld.Await(w.app, protocol.EventProfileActionResult, func(m protocol.ProfileActionResultMessage) bool { return m.RequestID == "connect-reverse" })
	if connect.Success || !strings.Contains(protocol.Deref(connect.Error), "so the home cannot open ssh to") {
		t.Fatalf("connect in a terminal to a machine that dials the home: %+v", connect)
	}

	shellHarness := fakeagent.Harness(protocol.SessionAgentShell)
	shell := w.home.Spawn(w.app, shellHarness, w.laptop.Path("shell"), func(m *protocol.SpawnSessionMessage) { m.Host = &row.ID })
	boxShell := w.home.Spawn(w.app, shellHarness, box.Path("shell"), func(m *protocol.SpawnSessionMessage) { m.Host = &boxRow.ID })
	pidPath, boxPidPath := w.laptop.Path("shell.pid"), box.Path("shell.pid")
	w.app.TypeLine(shell, "echo $$ > "+pidPath+"; echo laptop-$((1+1))")
	w.app.TypeLine(boxShell, "echo $$ > "+boxPidPath+"; echo box-$((2+2))")
	w.app.AwaitScreen(shell, "laptop-2")
	w.app.AwaitScreen(boxShell, "box-4")
	before := pidOf(t, pidPath)
	t.Logf("the home bridges the machine that dialed it (%s) and the outpost it dials (%s) at once, and starts terminals on both", row.ID, boxRow.ID)
	caller := w.home.Spawn(w.app, fakeagent.Claude, w.home.Path("caller"))
	run := func(args ...string) testworld.Result {
		got := w.home.Run(testworld.Invocation{Session: caller, Args: args})
		if got.Code != 0 {
			t.Fatalf("attn %s: exited %d, stdout %q, stderr %q; want a terminal on %s", strings.Join(args, " "), got.Code, got.Stdout, got.Stderr, w.name)
		}
		return got
	}
	var opened protocol.TerminalOpenResult
	run("terminal", "open", "--host", w.name, "--json").JSON(t, &opened)
	awaitMachineNotebook(t, w.app, row.ID, protocol.OutpostNotebookStateInSync)
	var delegation delegated
	run("delegate", "--brief", "Work on the laptop", "--model", "opus", "--cwd", w.laptop.Path("shell"), "--host", w.name).JSON(t, &delegation)
	for way, id := range map[string]string{"attn terminal open --host": string(opened.SessionID), "attn delegate --host": delegation.SessionID} {
		if got := testworld.AwaitSession(w.app, id, func(protocol.Session) bool { return true }); protocol.Deref(got.Host) != row.ID {
			t.Fatalf("%s started session %s on host %q, want the machine that dials the home %s", way, id, protocol.Deref(got.Host), row.ID)
		}
	}
	t.Log("attn terminal open --host and attn delegate --host start terminals on the machine that dials the home")
	requireLines(t, "status while bridged", w.status(), "dial:       home (bridged)")

	w.home.Stop()
	w.home.Start()
	w.app = w.home.App()
	for _, r := range w.app.Initial.Outposts {
		if r.ID == row.ID && r.State == protocol.OutpostStateConnecting {
			t.Fatalf("after the home restarts, the row of a machine that has not dialed yet says connecting: %+v", r)
		}
	}
	mark := w.app.EventCount()
	stopRetries := w.laptop.FireTimers(bridge.RetryTimer)
	outpostStateSince(w.app, w.name, protocol.OutpostStateConnected, mark)
	stopRetries()
	<-redialed
	requireLines(t, "status after the home restarted", w.status(), "dial:       home (bridged)")
	w.app.TypeLine(shell, "echo $$ > "+pidPath+"; echo after-home-$((3+3))")
	w.app.AwaitScreen(shell, "after-home-6")
	if got := pidOf(t, pidPath); got != before {
		t.Fatalf("the shell changed pid across the home's restart: %s -> %s", before, got)
	}
	t.Log("the machine redialed after the home restarted, with its shell alive")

	mark = w.app.EventCount()
	w.laptop.Stop()
	outpostStateSince(w.app, w.name, protocol.OutpostStateLost, mark)
	mark = w.app.EventCount()
	w.laptop.Start()
	outpostStateSince(w.app, w.name, protocol.OutpostStateConnected, mark)
	w.app = w.home.App()
	w.app.TypeLine(shell, "echo $$ > "+pidPath+"; echo after-laptop-$((4+4))")
	w.app.AwaitScreen(shell, "after-laptop-8")
	if got := pidOf(t, pidPath); got != before {
		t.Fatalf("the shell changed pid across the machine's own restart: %s -> %s", before, got)
	}
	w.app.TypeLine(boxShell, "echo box-still-$((5+5))")
	w.app.AwaitScreen(boxShell, "box-still-10")
	t.Log("the machine dialed again when its own daemon restarted, with its shell alive; the ssh outpost stayed bridged")

	w.laptop.Advance(bridge.ReconnectInterval)
	mark = w.app.EventCount()
	w.ssh.ExitMaster(w.laptop, protocol.Deref(row.DaemonID))
	outpostStateSince(w.app, w.name, protocol.OutpostStateConnected, mark)
	w.app = w.home.App()
	w.app.TypeLine(shell, "echo relinked-$((6+6))")
	w.app.AwaitScreen(shell, "relinked-12")
	t.Log("a link that had been up redials as soon as it drops, without waiting out a retry")
}

func TestAReverseOutpostShowsItsDialAndBothWaysOutEndIt(t *testing.T) {
	w := newReverseWorld(t)
	row := w.join()
	requireLines(t, "status while bridged", w.status(), "dial:       home (bridged)", "enrolled to ")

	w.ssh.Fail("home", "ssh: connect to host home port 22: No route to host")
	w.ssh.ExitMaster(w.laptop, protocol.Deref(row.DaemonID))
	awaitHomeDial(t, w.laptop, "dialing")
	unreachable := w.status()
	requireLines(t, "status while the home is unreachable", unreachable, "dial:       home (dialing)", "last error: ")
	t.Logf("unreachable home:\n%s", unreachable)

	w.ssh.Fail("home", "victor@home: Permission denied (publickey).")
	stopRetries := w.laptop.FireTimers(bridge.RetryTimer)
	awaitHomeDial(t, w.laptop, "refused")
	stopRetries()
	requireLines(t, "status while ssh refuses", w.status(), "dial:       home (refused)", "Permission denied")

	mark := w.app.EventCount()
	w.ssh.Restore("home")
	stopRetries = w.laptop.FireTimers(bridge.RetryTimer)
	outpostStateSince(w.app, w.name, protocol.OutpostStateConnected, mark)
	stopRetries()

	mark = w.app.EventCount()
	var enrolled enrollmentJSON
	w.laptop.Attn("enrollment", "status", "--json").JSON(t, &enrolled)
	if enrolled.MachineID == "" || enrolled.HomeMachineID == "" {
		t.Fatalf("status while enrolled = %+v, want machine_id and home_machine_id", enrolled)
	}
	requireStdout(t, w.laptop.Attn("enrollment", "leave"), "no longer enrolled")
	outpostStateSince(w.app, w.name, protocol.OutpostStateLost, mark)
	left := w.status()
	requireLines(t, "status after leave", left, "enrollment: home")
	if strings.Contains(left, "dial:") {
		t.Fatalf("the machine still dials after leave:\n%s", left)
	}
	var afterLeave enrollmentJSON
	w.laptop.Attn("enrollment", "status", "--json").JSON(t, &afterLeave)
	if afterLeave.MachineID != enrolled.MachineID || afterLeave.HomeMachineID != "" {
		t.Fatalf("status after leave = %+v, want machine_id=%q and empty home_machine_id", afterLeave, enrolled.MachineID)
	}
	t.Log("leave on the machine ended the bridge and the dialing")

	row = w.join()
	w.app.Send(protocol.RemoveOutpostMessage{Cmd: protocol.CmdRemoveOutpost, ID: row.ID})
	testworld.Await(w.app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool { return len(m.Outposts) == 0 })
	stopRetries = w.laptop.FireTimers(bridge.RetryTimer)
	awaitHomeDial(t, w.laptop, "off")
	stopRetries()
	removed := w.status()
	requireLines(t, "status after remove at the home", removed, "enrollment: home")
	if strings.Contains(removed, "dial:") {
		t.Fatalf("the machine still dials after the home removed it:\n%s", removed)
	}
	var afterRemove enrollmentJSON
	w.laptop.Attn("enrollment", "status", "--json").JSON(t, &afterRemove)
	if afterRemove.MachineID != enrolled.MachineID || afterRemove.HomeMachineID != "" {
		t.Fatalf("status after home removal = %+v, want machine_id=%q and empty home_machine_id", afterRemove, enrolled.MachineID)
	}
	t.Log("remove at the home ended the bridge, and the machine stopped dialing and left on the refusal")
}

func TestAMachineRemovedWhileOutOfReachKeepsItsShellUntilItDialsAgainThenLeavesAndStopsIt(t *testing.T) {
	w := newReverseWorld(t)
	row := w.join()
	shell := w.home.Spawn(w.app, fakeagent.Harness(protocol.SessionAgentShell), w.laptop.Path("shell"), func(m *protocol.SpawnSessionMessage) { m.Host = &row.ID })
	pidPath := w.laptop.Path("shell.pid")
	w.app.TypeLine(shell, "echo $$ > "+pidPath+"; echo up-$((1+1))")
	w.app.AwaitScreen(shell, "up-2")
	pid, err := strconv.Atoi(pidOf(t, pidPath))
	if err != nil {
		t.Fatal(err)
	}

	mark := w.app.EventCount()
	w.ssh.Fail("home", "ssh: connect to host home port 22: No route to host")
	w.ssh.ExitMaster(w.laptop, protocol.Deref(row.DaemonID))
	outpostStateSince(w.app, w.name, protocol.OutpostStateLost, mark)
	w.app.Send(protocol.RemoveOutpostMessage{Cmd: protocol.CmdRemoveOutpost, ID: row.ID})
	testworld.Await(w.app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool { return len(m.Outposts) == 0 })
	if err := syscall.Kill(pid, 0); err != nil {
		t.Fatalf("the shell on the machine stopped while the home could not reach it: %v", err)
	}
	t.Log("the home removed the machine it could not reach, and the machine's shell kept running")

	w.ssh.Restore("home")
	stopRetries := w.laptop.FireTimers(bridge.RetryTimer)
	awaitHomeDial(t, w.laptop, "off")
	stopRetries()
	if exited, err := procwait.Exited(pid, fakeagent.HangGuard); err != nil || !exited {
		t.Fatalf("the shell %d the home started on the machine still runs after the machine left on its next dial: exited=%v err=%v", pid, exited, err)
	}
	t.Log("the machine's next dial was refused, and it left the home and stopped the shell the home had started there")
}

func TestJoinRefusesWhileTheMachineHasOpenSessionsAndLeaveBringsItsOwnHomeBack(t *testing.T) {
	w := newReverseWorld(t, testworld.WithAgents(fakeagent.Claude))
	box := testworld.NewStack(t)
	box.Start()
	w.ssh.Route("box", box)
	lp := w.laptop.App()
	lp.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "box", Destination: "box"})
	boxID := outpostState(lp, "box", protocol.OutpostStateConnected).ID
	onBox := box.App()
	for action, command := range map[string]any{
		"add":    protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "other", Destination: "other"},
		"remove": protocol.RemoveOutpostMessage{Cmd: protocol.CmdRemoveOutpost, ID: boxID},
		"repair": protocol.RepairOutpostMessage{Cmd: protocol.CmdRepairOutpost, ID: boxID},
		"update": protocol.UpdateOutpostMessage{Cmd: protocol.CmdUpdateOutpost, ID: boxID},
	} {
		onBox.Send(command)
		if refused := testworld.Refused(onBox); !strings.Contains(protocol.Deref(refused.Error), "this machine is an outpost; "+action+" an outpost at its home") {
			t.Fatalf("%s on an outpost answered %q, want a refusal that sends it to its home", action, protocol.Deref(refused.Error))
		}
	}
	t.Log("an outpost refuses outpost commands and names its home as the place for them")
	var seed struct {
		ID string `json:"id"`
	}
	w.laptop.Attn("seed", "plant", "The laptop's own seed", "--json").JSON(t, &seed)
	requireStdout(t, w.laptop.Attn("settings", "set", "garden_v2_enabled", "true"), "true")
	spawned, desktop, tile := w.laptop.RequestSpawn(lp, fakeagent.Claude, w.laptop.Path("own"))
	if !spawned.Success {
		t.Fatalf("spawn on the laptop: %s", protocol.Deref(spawned.Error))
	}
	own := string(spawned.ID)

	refused := w.laptop.Attn("enrollment", "join", "--name", w.name, "home")
	if refused.Code == 0 {
		t.Fatalf("join succeeded with an open session of the machine's own home: %s", refused.Stdout)
	}
	requireLines(t, "join refused by an open session", refused.Stderr, "open session", own, "close them")
	t.Logf("join refused: %s", strings.TrimSpace(refused.Stderr))
	if rows := w.home.App().Initial.Outposts; len(rows) != 0 {
		t.Fatalf("a refused join left rows at the home: %+v", rows)
	}

	lp.Send(protocol.DesktopCloseTileMessage{Cmd: protocol.CmdDesktopCloseTile, RequestID: "close-own", DesktopID: desktop, TileID: tile})
	testworld.Await(lp, protocol.EventSessionClosed, func(e protocol.WebSocketEvent) bool {
		return e.SessionLedgerEntry != nil && string(e.SessionLedgerEntry.ID) == own
	})
	closedBefore := w.laptop.Attn("session", "list", "--closed")
	seedBefore := w.laptop.Attn("seed", "show", seed.ID)
	requireStdout(t, closedBefore, shortID(own))
	requireStdout(t, seedBefore, "The laptop's own seed")
	requireStdout(t, w.laptop.Attn("settings", "get", "garden_v2_enabled"), "true")

	var ownHome enrollmentJSON
	w.laptop.Attn("enrollment", "status", "--json").JSON(t, &ownHome)
	boxApp := box.App()
	mark := boxApp.EventCount()
	if boxApp.Initial.Settings["outpost_state"] != "bridged" {
		mark = awaitOutpostSettingSince(boxApp, mark, "bridged")
	}
	w.join()
	t.Log("after its session closed, the machine joined the home")
	awaitOutpostSettingSince(boxApp, mark, "off")
	dialed := w.ssh.MasterAttemptsTo("box")
	t.Log("while enrolled, the machine stops bridging its own outpost")
	homeMark := w.app.EventCount()
	w.laptop.Stop()
	w.laptop.Start()
	outpostStateSince(w.app, w.name, protocol.OutpostStateConnected, homeMark)
	if again := w.ssh.MasterAttemptsTo("box"); again != dialed {
		t.Fatalf("the enrolled machine dialed its own outpost %d more times, after its restart", again-dialed)
	}
	left := boxApp.EventCount()
	requireStdout(t, w.laptop.Attn("enrollment", "leave"), "no longer enrolled")
	var back enrollmentJSON
	w.laptop.Attn("enrollment", "status", "--json").JSON(t, &back)
	if !back.IsHome || back.HomeID != ownHome.HomeID {
		t.Fatalf("after leave the machine is %+v, want its own home %s again", back, ownHome.HomeID)
	}
	stopRetries := w.laptop.FireTimers(bridge.RetryTimer)
	awaitOutpostSettingSince(boxApp, left, "bridged")
	stopRetries()
	t.Log("after leave, the machine bridges its own outpost again")

	closedAfter := w.laptop.Attn("session", "list", "--closed")
	requireStdout(t, closedAfter, shortID(own))
	if rowOf(closedAfter.Stdout, own) != rowOf(closedBefore.Stdout, own) {
		t.Fatalf("the machine's closed session reads differently after leave:\nbefore %q\nafter  %q", rowOf(closedBefore.Stdout, own), rowOf(closedAfter.Stdout, own))
	}
	seedAfter := w.laptop.Attn("seed", "show", seed.ID)
	requireStdout(t, seedAfter, "The laptop's own seed")
	requireStdout(t, w.laptop.Attn("settings", "get", "garden_v2_enabled"), "true")
	t.Log("after leave, the machine's own closed session, seed and setting read as they did before the join")
}

func TestAJoinRefusedForItsBuildLeavesOnceTheHomeRemovesIt(t *testing.T) {
	w := newReverseWorldWith(t, func(w *reverseWorld) { w.home.RunFrom(testworld.AttnUpdateBinary(t, "home-build", "source", "")) })
	lp := w.laptop.App()
	machine := w.laptop.MachineApp()
	var ownHome enrollmentJSON
	w.laptop.Attn("enrollment", "status", "--json").JSON(t, &ownHome)
	refused := w.laptop.Attn("enrollment", "join", "--name", w.name, "home")
	if refused.Code == 0 || !strings.Contains(refused.Stderr, "build") {
		t.Fatalf("a join across builds: exit %d, %s%s", refused.Code, refused.Stdout, refused.Stderr)
	}
	lp.Closed()
	reconnected := awaitHomeDial(t, w.laptop, "refused")
	if told := lastHomeUnreachable(t, reconnected); protocol.Deref(told.Refusal) != "build" {
		t.Fatalf("reconnected app saw %+v, want build refusal", told)
	}
	row := outpostState(w.app, w.name, protocol.OutpostStateRefused)
	testworld.Await(machine, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool { return m.Settings["outpost_state"] == "refused" })
	requireLines(t, "status after a join refused for its build", w.status(), "dial:       home (refused)", "enrolled to ")
	t.Logf("join refused for its build: %s", strings.TrimSpace(refused.Stderr))

	removed := machine.EventCount()
	w.app.Send(protocol.RemoveOutpostMessage{Cmd: protocol.CmdRemoveOutpost, ID: row.ID})
	testworld.Await(w.app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool { return len(m.Outposts) == 0 })
	stopRetries := w.laptop.FireTimers(bridge.RetryTimer)
	testworld.AwaitSince(machine, removed, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
		return m.Settings["outpost_state"] == "off" && m.Settings["outpost_home"] == ""
	})
	stopRetries()
	if rows := w.home.App().Initial.Outposts; len(rows) != 0 {
		t.Fatalf("the machine joined again after the home removed it: %+v", rows)
	}
	if left := w.status(); strings.Contains(left, "dial:") {
		t.Fatalf("the machine still dials after the home removed it:\n%s", left)
	}
	var back enrollmentJSON
	w.laptop.Attn("enrollment", "status", "--json").JSON(t, &back)
	if !back.IsHome || back.HomeID != ownHome.HomeID {
		t.Fatalf("after it left on the removal the machine is %+v, want its own home %s again", back, ownHome.HomeID)
	}
	t.Log("after the home removed the machine its first join recorded, the machine's next dial was a redial, and it left")
}

func TestRepointingHomeDialToMovedHomeOnDifferentBuildKeepsNewDestination(t *testing.T) {
	w := newReverseWorld(t)
	w.join()

	w.home.Stop()
	w.home.RunFrom(testworld.AttnUpdateBinary(t, "moved-home-build", "source", ""))
	w.home.Start()
	w.ssh.Route("home-new", w.home)
	w.ssh.Fail("home", "ssh: connect to host home port 22: No route to host")

	refused := w.laptop.Attn("enrollment", "join", "home-new")
	if refused.Code == 0 || !strings.Contains(refused.Stderr, "build") || strings.Contains(refused.Stderr, "did not take it") {
		t.Fatalf("repointing dial across builds: exit %d, %s%s", refused.Code, refused.Stdout, refused.Stderr)
	}
	reconnected := awaitHomeDial(t, w.laptop, "refused")
	if told := lastHomeUnreachable(t, reconnected); protocol.Deref(told.Refusal) != "build" {
		t.Fatalf("app after repointing saw %+v, want build refusal", told)
	}
	requireLines(t, "status after repointing across builds", w.status(), "dial:       home-new (refused)")

	w.laptop.AwaitTimer(bridge.RetryTimer)
	oldAttempts := w.ssh.MasterAttemptsTo("home")
	machine := w.laptop.MachineApp()
	machineMark := machine.EventCount()
	w.home.Stop()
	w.home.RunFrom(testworld.AttnBinary(t))
	w.ssh.InstallBinary(w.home, testworld.AttnBinary(t))
	w.home.Start()
	w.app = w.home.App()
	mark := w.app.EventCount()
	w.laptop.FirePending(bridge.RetryTimer)
	outpostStateSince(w.app, w.name, protocol.OutpostStateConnected, mark)
	awaitOutpostSettingSince(machine, machineMark, "bridged")
	if got := w.ssh.MasterAttemptsTo("home"); got != oldAttempts {
		t.Fatalf("live dialer reverted to old destination home (%d -> %d attempts)", oldAttempts, got)
	}
	requireLines(t, "status after home matches build again", w.status(), "dial:       home-new (bridged)")
}

// awaitOutpostSettingSince waits until the app on an outpost reads its home bridge as state, from event mark on, and
// returns the event count after that read.
func awaitOutpostSettingSince(p *testworld.Peer, mark int, state string) int {
	p.T.Helper()
	testworld.AwaitSince(p, mark, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
		return m.Settings["outpost_state"] == state
	})
	return p.EventCount()
}
