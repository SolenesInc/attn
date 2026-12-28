package daemon_test

import (
	"bytes"
	"context"
	"database/sql"
	"encoding/json"
	"fmt"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const farDestination = "far"

// farOutpost is an outpost the test serves: the home reaches it over the world's fake ssh.
type farOutpost struct {
	ssh    *testworld.SSH
	resume func()
}

func startFarOutpost(t *testing.T, w *world, connected func(*bridge.Conn)) *farOutpost {
	t.Helper()
	return startFarOutpostWith(t, w, connected, bridge.Handlers{})
}

func startFarOutpostWith(t *testing.T, w *world, connected func(*bridge.Conn), handlers bridge.Handlers) *farOutpost {
	t.Helper()
	w.program()
	o := &farOutpost{ssh: w.ssh}
	serveOutpostBridge(t, w.ssh.RouteScripted(farDestination).Bridges, bridge.Identity{Instance: "default", DaemonID: "d-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", Build: testworld.AttnBuild(t)}, handlers, connected)
	return o
}

// startScriptedOutpost has destination answer the world's fake ssh as a scripted machine whose bridge the test serves
// as daemonID, on the build of the home's attnd.
func startScriptedOutpost(t *testing.T, w *world, destination, daemonID string) *testworld.ScriptedMachine {
	t.Helper()
	w.program()
	machine := w.ssh.RouteScripted(destination)
	serveOutpostBridge(t, machine.Bridges, bridge.Identity{Instance: "default", DaemonID: daemonID, Build: testworld.AttnBuild(t)}, bridge.Handlers{}, nil)
	return machine
}

func serveOutpostBridge(t *testing.T, listener net.Listener, self bridge.Identity, handlers bridge.Handlers, connected func(*bridge.Conn)) {
	t.Helper()
	if _, ok := handlers[daemon.BridgeCallRecovery]; !ok {
		handlers[daemon.BridgeCallRecovery] = answerBridgeCall
	}
	if _, ok := handlers[daemon.BridgeCallCopy]; !ok {
		handlers[daemon.BridgeCallCopy] = answerBridgeCall
	}
	if connected == nil {
		connected = func(*bridge.Conn) {}
	}
	ctx, cancel := context.WithCancel(context.Background())
	served := make(chan error, 1)
	go func() {
		served <- bridge.Serve(ctx, listener, bridge.ServerConfig{
			Self:        func() bridge.Identity { return self },
			HostKeyPath: filepath.Join(t.TempDir(), "bridge_host_key"),
			Handlers:    handlers,
		}, connected)
	}()
	t.Cleanup(func() {
		cancel()
		<-served
	})
}

// refuse has the outpost refuse each new link, as a host with nothing listening on its ssh port does.
func (o *farOutpost) refuse() {
	o.ssh.Fail(farDestination, "ssh: connect to host far port 22: Connection refused")
}

// refuseAuth has the outpost refuse each new link's key, so the home stops treating it as lost.
func (o *farOutpost) refuseAuth() {
	o.ssh.Fail(farDestination, "far: Permission denied (publickey).")
}

// resetEachLink has the outpost reset each new link before it says anything.
func (o *farOutpost) resetEachLink() {
	o.ssh.Fail(farDestination, "kex_exchange_identification: read: Connection reset by peer")
}

// accept has the outpost take new links again.
func (o *farOutpost) accept() {
	o.ssh.Restore(farDestination)
}

// silence holds what the open links carry in both directions until mend.
func (o *farOutpost) silence() {
	o.resume = o.ssh.Pause(farDestination)
}

func (o *farOutpost) mend() {
	o.resume()
}

func answerBridgeCall(_ *bridge.Conn, incoming bridge.NewChannel) {
	bridge.Answer(incoming, func(context.Context, []byte) (any, error) { return struct{}{}, nil })
}

func outpostUpdates(app *testworld.Peer, from int) []protocol.OutpostInfo {
	var rows []protocol.OutpostInfo
	for _, raw := range app.Log()[from:] {
		var m protocol.OutpostsUpdatedMessage
		if json.Unmarshal(raw, &m) != nil || m.Event != protocol.EventOutpostsUpdated {
			continue
		}
		if len(m.Outposts) != 1 {
			continue
		}
		rows = append(rows, m.Outposts[0])
	}
	return rows
}

func TestAnAppEndsWithTheNewestOutpostsListWhenTwoChangesOverlap(t *testing.T) {
	w := newWorld(t)
	app, other := w.App(), w.App()
	routingOn(t, app)
	testworld.Request(other, protocol.TaskListMessage{Cmd: protocol.CmdTaskList, RequestID: protocol.Ptr("connected")}, protocol.EventTaskListResult, func(r protocol.TaskListResultMessage) bool { return r.RequestID == "connected" })
	built := w.PauseAt(pausepoint.OutpostsListBuilt)
	mark, firstChange := len(app.Log()), uuid.NewString()
	app.Send(protocol.SetMachineGroupsMessage{Cmd: protocol.CmdSetMachineGroups, RequestID: firstChange, Machine: "home", Groups: []string{"older"}})
	built.Await()
	if set := setGroups(other, "home", "newer"); !set.Success {
		t.Fatalf("grouping the home while a list is being sent: %s", protocol.Deref(set.Error))
	}
	built.Release()
	testworld.AwaitSince(app, mark, protocol.EventRoutingResult, func(r protocol.RoutingResultMessage) bool { return r.RequestID == firstChange })
	testworld.AwaitSince(app, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return slices.Equal(m.HomeGroups, []string{"newer"})
	})
	requireLastHomeGroups(t, app, "newer")
}

func requireLastHomeGroups(t *testing.T, app *testworld.Peer, want string) {
	t.Helper()
	var shown [][]string
	for _, raw := range app.Log() {
		var list protocol.OutpostsUpdatedMessage
		if json.Unmarshal(raw, &list) == nil && (list.Event == protocol.EventOutpostsUpdated || list.Event == protocol.EventInitialState) {
			shown = append(shown, list.HomeGroups)
		}
	}
	if last := shown[len(shown)-1]; !slices.Equal(last, []string{want}) {
		t.Fatalf("the app was sent the home's groups %v in turn, so it keeps showing %v; want %s last", shown, last, want)
	}
}

func TestAnAppThatConnectsDuringAChangeEndsWithTheNewestOutpostsList(t *testing.T) {
	w := newWorld(t)
	other := w.App()
	routingOn(t, other)
	built := w.PauseAt(pausepoint.DaemonInitialStateBuilt)
	app := w.ConnectApp()
	built.Await()
	if set := setGroups(other, "home", "newer"); !set.Success {
		t.Fatalf("grouping the home while an app connects: %s", protocol.Deref(set.Error))
	}
	mark := app.EventCount()
	built.Release()
	first := testworld.AwaitSince[protocol.InitialStateMessage](app, mark, protocol.EventInitialState, nil)
	if len(first.HomeGroups) != 0 {
		t.Fatalf("the held first screen shows groups %v, want the empty list it was built with", first.HomeGroups)
	}
	testworld.AwaitSince(app, 0, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return slices.Equal(m.HomeGroups, []string{"newer"})
	})
	requireLastHomeGroups(t, app, "newer")
}

func TestOutpostRedialsBackOffAndStartFreshAfterRecoveryOrAnExplicitRetry(t *testing.T) {
	for _, tc := range []struct {
		name   string
		state  protocol.OutpostState
		fail   func(*farOutpost)
		other  func(*farOutpost)
		delays []int
	}{
		{name: "lost", state: protocol.OutpostStateLost, fail: (*farOutpost).refuse, other: (*farOutpost).refuseAuth, delays: []int{2, 4, 8, 16, 32, 64, 128, 128}},
		{name: "refused", state: protocol.OutpostStateRefused, fail: (*farOutpost).refuseAuth, other: (*farOutpost).refuse, delays: []int{10, 20, 40, 80, 128, 128}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			inWorld(t, func(t *testing.T, w *world) {
				far := startFarOutpost(t, w, nil)
				tc.fail(far)
				attempts := 0
				awaitFailedAttempt := func(armings uint64, what string) {
					t.Helper()
					w.awaitArmedSince(bridge.RetryTimer, armings)
					attempts++
					if got := w.ssh.CommandsTo(farDestination); got != attempts {
						t.Fatalf("%s the home had run %d ssh commands on far, want %d", what, got, attempts)
					}
				}
				waits := func(seconds ...int) {
					t.Helper()
					for _, seconds := range seconds {
						delay := time.Duration(seconds) * time.Second
						w.advance(delay - time.Nanosecond)
						if got := w.ssh.CommandsTo(farDestination); got != attempts {
							t.Fatalf("redialed %ds after the last attempt, before its %ds wait ended", seconds, seconds)
						}
						armings := w.clock.Armings()
						w.advance(time.Nanosecond)
						awaitFailedAttempt(armings, fmt.Sprintf("%ds after the last attempt", seconds))
					}
				}
				app := w.App()
				armings := w.clock.Armings()
				app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: farDestination})
				row := testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
					return len(m.Outposts) == 1 && m.Outposts[0].State == tc.state
				}).Outposts[0]
				awaitFailedAttempt(armings, "as the outpost was added")
				waits(tc.delays...)

				far.accept()
				mark := app.EventCount()
				w.advance(128*time.Second - time.Nanosecond)
				if got := w.ssh.CommandsTo(farDestination); got != attempts {
					t.Fatalf("redialed the recovered outpost before its 128s wait ended")
				}
				w.advance(time.Nanosecond)
				row = testworld.AwaitSince(app, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
					return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
				}).Outposts[0]
				tc.fail(far)
				far.silence()
				mark = app.EventCount()
				armings = w.clock.Armings()
				w.advance(bridge.LostAfter)
				testworld.AwaitSince(app, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
					return len(m.Outposts) == 1 && m.Outposts[0].State == tc.state
				})
				w.awaitArmedSince(bridge.RetryTimer, armings)
				attempts = w.ssh.CommandsTo(farDestination)
				waits(tc.delays[:3]...)

				armings = w.clock.Armings()
				app.Send(protocol.RepairOutpostMessage{Cmd: protocol.CmdRepairOutpost, ID: row.ID})
				w.advance(0)
				awaitFailedAttempt(armings, "on Re-pair")
				waits(tc.delays[:3]...)
				tc.other(far)
				waits(tc.delays[3:5]...)
				tc.fail(far)
				waits(tc.delays[5:]...)
				t.Logf("%s waits %v seconds; connection and Re-pair reset them; changing failure kinds preserves backoff", tc.name, tc.delays)
			})
		})
	}
}

func TestAnUnreachableOutpostPublishesOnlyWhenItsFailureChanges(t *testing.T) {
	failing := []string{"", "no frame for 1m0s", "Connection reset by peer"}
	inWorld(t, func(t *testing.T, w *world) {
		far := startFarOutpost(t, w, nil)
		app := w.App()
		recovered := w.PassesOf(pausepoint.OutpostRecoveryApplied)
		updated := w.PassesOf(pausepoint.OutpostUpdateShown)
		notebookFailed := w.PassesOf(pausepoint.NotebookErrorShown)
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: farDestination})
		testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
			if len(m.Outposts) != 1 {
				return false
			}
			o := m.Outposts[0]
			return o.State == protocol.OutpostStateConnected &&
				o.Update != nil && o.Update.Phase == protocol.OutpostUpdatePhaseDone &&
				o.Notebook != nil && o.Notebook.State == protocol.OutpostNotebookStateError
		})
		<-recovered
		<-updated
		<-notebookFailed
		app.Sync()

		mark := len(app.Log())
		far.silence()
		w.advance(3 * time.Second)
		got := awaitOutpostUpdate(app, mark, func(o protocol.OutpostInfo) bool { return o.State == protocol.OutpostStateStalled })
		if len(got) != 1 || got[0].State != protocol.OutpostStateStalled || got[0].Reach != protocol.OutpostReachReachable {
			t.Fatalf("after 3s silence: %s", describeOutposts(got))
		}
		w.advance(56 * time.Second)
		if got := outpostUpdates(app, mark); len(got) != 1 {
			t.Fatalf("changed reach before 60s: %s", describeOutposts(got))
		}
		armings := w.clock.Armings()
		w.advance(time.Second)
		got = awaitOutpostUpdate(app, mark, func(o protocol.OutpostInfo) bool { return o.State == protocol.OutpostStateLost })
		if len(got) < 2 || got[1].State != protocol.OutpostStateLost || got[1].Reach != protocol.OutpostReachUnreachable {
			t.Fatalf("after 60s silence: %s", describeOutposts(got))
		}
		far.resetEachLink()
		w.awaitArmedSince(bridge.RetryTimer, armings)
		for _, delay := range []time.Duration{2 * time.Second, 4 * time.Second, 8 * time.Second, 16 * time.Second} {
			armings = w.clock.Armings()
			w.advance(delay)
			w.awaitArmedSince(bridge.RetryTimer, armings)
		}
		w.advance(30 * time.Second)
		got = awaitOutpostUpdate(app, mark, func(o protocol.OutpostInfo) bool {
			return strings.Contains(protocol.Deref(o.LastError), failing[len(failing)-1])
		})
		if len(got) != len(failing) {
			t.Fatalf("a minute unreachable published %d outpost updates, want %d:\n%s", len(got), len(failing), describeOutposts(got))
		}
		for i, want := range failing {
			wantState := protocol.OutpostStateLost
			if i == 0 {
				wantState = protocol.OutpostStateStalled
			}
			if got[i].State != wantState || !strings.Contains(protocol.Deref(got[i].LastError), want) {
				t.Fatalf("update %d is %s %q, want %s naming %q:\n%s", i, got[i].State, protocol.Deref(got[i].LastError), wantState, want, describeOutposts(got))
			}
		}

		mark = len(app.Log())
		far.refuse()
		armings = w.clock.Armings()
		w.advance(2 * time.Second)
		w.awaitArmedSince(bridge.RetryTimer, armings)
		app.Sync()
		got = awaitOutpostUpdate(app, mark, func(o protocol.OutpostInfo) bool {
			return strings.Contains(protocol.Deref(o.LastError), "Connection refused")
		})
		if len(got) != 1 || got[0].State != protocol.OutpostStateLost || !strings.Contains(protocol.Deref(got[0].LastError), "Connection refused") {
			t.Fatalf("a refused redial published %d updates, want one naming the refusal:\n%s", len(got), describeOutposts(got))
		}
	})
}

// awaitOutpostUpdate waits for an update of the app's one outpost since mark that matches, and answers every update of
// it since mark.
func awaitOutpostUpdate(app *testworld.Peer, mark int, match func(protocol.OutpostInfo) bool) []protocol.OutpostInfo {
	testworld.AwaitSince(app, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return len(m.Outposts) == 1 && match(m.Outposts[0])
	})
	return outpostUpdates(app, mark)
}

func describeOutposts(rows []protocol.OutpostInfo) string {
	var lines []string
	for _, row := range rows {
		lines = append(lines, string(row.State)+"/"+string(row.Reach)+" "+protocol.Deref(row.LastError))
	}
	return strings.Join(lines, "\n")
}

func TestAnUnpairedOutpostShowsWhyItsInstallFailedAndDoesNotRepeatIt(t *testing.T) {
	cause := "error[E0463]: can't find crate for `core`"
	builds := filepath.Join(t.TempDir(), "builds")
	const version = "2.0.0-outpost-build-failure"
	home := testworld.AttnSourceBinaryIn(t, version, checkoutWhoseOutpostBuildFails(t, version, cause, builds))
	w := &world{World: prepareWorld(t)}
	w.program().RunFrom(home)
	w.Vars = append(w.Vars, "ATTN_HARNESS_OUTPOST_BINARY=")
	tools := t.TempDir()
	if err := fakeagent.WriteExecutable(filepath.Join(tools, "cargo"), []byte("#!/bin/sh\nexit 0\n"), 0o700); err != nil {
		t.Fatal(err)
	}
	w.PutOnPath(tools)
	probes := filepath.Join(t.TempDir(), "probes")
	w.ssh.RouteScripted("outpost").Command("uname", "echo probed >> '"+probes+"'\necho Linux x86_64")
	w.start()
	app := w.App()
	armings := w.clock.Armings()
	app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "outpost", Destination: "outpost"})
	var row protocol.OutpostInfo
	testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		if len(m.Outposts) != 1 {
			return false
		}
		row = m.Outposts[0]
		return row.State == protocol.OutpostStateRefused && row.Update != nil && row.Update.Phase == protocol.OutpostUpdatePhaseFailed
	})
	if got := protocol.Deref(row.Update.Cause); got != cause {
		t.Fatalf("update cause = %q, want %q (outcome %q)", got, cause, protocol.Deref(row.Update.Outcome))
	}
	if outcome := protocol.Deref(row.Update.Outcome); !strings.Contains(outcome, cause) || !strings.Contains(outcome, "full output in ") {
		t.Fatalf("outcome %q lost the cause or the log", outcome)
	}
	w.awaitArmedSince(bridge.RetryTimer, armings)
	retries := func() {
		t.Helper()
		for _, delay := range []time.Duration{10 * time.Second, 20 * time.Second, 40 * time.Second} {
			armings := w.clock.Armings()
			w.advance(delay)
			w.awaitArmedSince(bridge.RetryTimer, armings)
		}
	}
	retries()
	if built, probed := linesIn(t, builds), linesIn(t, probes); built != 1 || probed < 4 {
		t.Fatalf("after retries: builds=%d probes=%d, want one build and continued probes", built, probed)
	}
	mark := app.EventCount()
	armings = w.clock.Armings()
	app.Send(protocol.UpdateOutpostMessage{Cmd: protocol.CmdUpdateOutpost, ID: row.ID})
	testworld.AwaitSince(app, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return len(m.Outposts) == 1 && m.Outposts[0].Update != nil && m.Outposts[0].Update.Phase == protocol.OutpostUpdatePhaseFailed
	})
	w.awaitArmedSince(bridge.RetryTimer, armings)
	retries()
	built, probed := linesIn(t, builds), linesIn(t, probes)
	if built != 2 || probed < 8 {
		t.Fatalf("explicit Update and later retries: builds=%d probes=%d, want two builds and continued probes", built, probed)
	}
	t.Logf("Add refused once, probes continued across retries, and explicit Update attempted once more: builds=%d probes=%d", built, probed)
}

// checkoutWhoseOutpostBuildFails is a home's source checkout, tagged tag, whose outpost build prints cause and fails,
// adding a line to builds each time it runs.
func checkoutWhoseOutpostBuildFails(t *testing.T, tag, cause, builds string) string {
	t.Helper()
	repo := t.TempDir()
	files := map[string]string{
		"cause.txt": cause + "\n",
		"Makefile":  "build-linux-amd64 build-linux-arm64:\n\t@echo build >> '" + builds + "'; cat cause.txt; exit 2\n",
	}
	for name, body := range files {
		if err := os.WriteFile(filepath.Join(repo, name), []byte(body), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	for _, args := range [][]string{{"init", "-q"}, {"add", "Makefile", "cause.txt"}, {"-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "an outpost build that fails"}, {"tag", tag}} {
		if output, err := exec.Command("git", append([]string{"-C", repo}, args...)...).CombinedOutput(); err != nil {
			t.Fatalf("git %v: %v\n%s", args, err, output)
		}
	}
	return repo
}

func linesIn(t *testing.T, path string) int {
	t.Helper()
	data, err := os.ReadFile(path)
	if os.IsNotExist(err) {
		return 0
	}
	if err != nil {
		t.Fatal(err)
	}
	return bytes.Count(data, []byte("\n"))
}

func TestAnOutpostUpdateShowsAtOnceAndARepeatedRequestJoinsIt(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		endEachWindow(w, machinevitals.WindowTimer)
		installs := filepath.Join(t.TempDir(), "installs")
		sendingShown, verifyingShown := filepath.Join(t.TempDir(), "sending-shown"), filepath.Join(t.TempDir(), "verifying-shown")
		for _, shown := range []string{sendingShown, verifyingShown} {
			if err := syscall.Mkfifo(shown, 0o600); err != nil {
				t.Fatal(err)
			}
		}
		machine := w.ssh.RouteScripted("outpost")
		machine.Build(bridge.Build{Version: "earlier", SourceFingerprint: "git:earlier", ProtocolVersion: protocol.ProtocolVersion})
		machine.Command("attnd", "[ \"$1\" = _outpost-install ] && { echo install >> '"+installs+"'; read _ < '"+sendingShown+"'; echo verifying; read _ < '"+verifyingShown+"'; echo 'the outpost refused this install' >&2; exit 1; }\nexit 0")
		probing := w.ssh.Pause("outpost")
		app := w.App()
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "outpost", Destination: "outpost"})
		row := testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool { return len(m.Outposts) == 1 }).Outposts[0]
		updateThriceWhileProbing := func(moment string, installed int) {
			t.Helper()
			mark := app.EventCount()
			for range 3 {
				app.Send(protocol.UpdateOutpostMessage{Cmd: protocol.CmdUpdateOutpost, ID: row.ID})
			}
			testworld.AwaitSince(app, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
				return len(m.Outposts) == 1 && m.Outposts[0].Update != nil && m.Outposts[0].Update.Phase == protocol.OutpostUpdatePhaseConnecting
			})
			w.ssh.AwaitPausedRequest("outpost")
			readMachines(t, app)
			probing()
			awaitPhase := func(phase protocol.OutpostUpdatePhase) {
				t.Helper()
				testworld.AwaitSince(app, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
					return len(m.Outposts) == 1 && m.Outposts[0].Update != nil && m.Outposts[0].Update.Phase == phase
				})
			}
			letInstallGoOn := func(shown string) {
				t.Helper()
				if err := os.WriteFile(shown, []byte("\n"), 0o600); err != nil {
					t.Fatal(err)
				}
			}
			awaitPhase(protocol.OutpostUpdatePhaseSending)
			letInstallGoOn(sendingShown)
			awaitPhase(protocol.OutpostUpdatePhaseVerifying)
			letInstallGoOn(verifyingShown)
			awaitPhase(protocol.OutpostUpdatePhaseFailed)
			var phases []string
			for _, update := range outpostUpdates(app, mark) {
				if update.Update != nil && (len(phases) == 0 || phases[len(phases)-1] != string(update.Update.Phase)) {
					phases = append(phases, string(update.Update.Phase))
				}
			}
			if got := strings.Join(phases, " "); got != "connecting sending verifying failed" || linesIn(t, installs) != installed {
				t.Fatalf("three Update requests %s: phases %q, installs %d; want \"connecting sending verifying failed\" and %d installs", moment, got, linesIn(t, installs), installed)
			}
			t.Logf("three Update requests %s showed connecting before the probe answered and ran one install: phases %q", moment, phases)
		}
		updateThriceWhileProbing("during the Add's first probe", 1)
		probing = w.ssh.Pause("outpost")
		updateThriceWhileProbing("after the Add's install failed", 2)
	})
}

// readMachines reads the machines over app, which the home answers after every command app sent before it.
func readMachines(t *testing.T, app *testworld.Peer) {
	t.Helper()
	id := uuid.NewString()
	testworld.Request(app, protocol.MachinesReadMessage{Cmd: protocol.CmdMachinesRead, RequestID: id},
		protocol.EventMachinesReadResult, func(r protocol.MachinesReadResultMessage) bool { return r.RequestID == id })
}

func TestACallAnOutpostSendsAsItsBridgeOpensWaitsForTheHomeToRecordTheBridge(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		opened := make(chan *bridge.Conn, 1)
		startFarOutpost(t, w, func(conn *bridge.Conn) { opened <- conn })
		dialed := w.PauseAt(pausepoint.OutpostBridgeDialed)
		app := w.App()
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: farDestination})
		dialed.Await()
		conn := <-opened

		answered := make(chan error, 1)
		go func() {
			answered <- conn.Call(context.Background(), daemon.BridgeCall, protocol.AgentCatalogMessage{Cmd: protocol.CmdAgentCatalog}, nil)
		}()
		w.advance(0)
		select {
		case err := <-answered:
			t.Fatalf("the home answered before it recorded the bridge: %v", err)
		default:
		}

		dialed.Release()
		if err := <-answered; err != nil {
			t.Errorf("a call sent as the bridge opened = %v, want it answered", err)
		}
	})
}

func TestStageFleetFiltersWithoutOutpostsAndPersistsPlatformsAcrossRestart(t *testing.T) {
	w := &world{World: prepareWorld(t)}
	const armDest = "arm-box"
	const amdDest = "amd-box"
	startScriptedOutpost(t, w, armDest, "d-11111111111111111111111111111111").Command("uname", "echo Linux aarch64")
	startScriptedOutpost(t, w, amdDest, "d-22222222222222222222222222222222")
	w.Vars = append(w.Vars, "ATTN_HARNESS_OUTPOST_BINARY=")
	w.start()

	app := w.App()
	app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "arm-box", Destination: armDest})
	app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "amd-box", Destination: amdDest})
	testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		connected := 0
		for _, row := range m.Outposts {
			if row.State == protocol.OutpostStateConnected {
				connected++
			}
		}
		return connected == 2
	})

	target, err := json.Marshal(bridge.Build{Version: "2.0.0-fleet", SourceFingerprint: "git:2.0.0-fleet", ProtocolVersion: protocol.ProtocolVersion})
	if err != nil {
		t.Fatal(err)
	}
	withoutArm, err := w.Client().StageFleet(protocol.StageFleetMessage{
		Build:           string(target),
		FromMachine:     "m-laptop",
		FromName:        "laptop",
		WithoutOutposts: []string{"arm-box"},
	})
	if err != nil {
		t.Fatalf("StageFleet --without arm-box: %v", err)
	}
	if !slices.Equal(withoutArm.MissingPlatforms, []string{"linux/amd64"}) {
		t.Fatalf("missing platforms with --without arm-box = %v, want [linux/amd64]", withoutArm.MissingPlatforms)
	}

	w.ssh.Fail(armDest, "ssh: connect to host arm-box port 22: No route to host")
	w.ssh.Fail(amdDest, "ssh: connect to host amd-box port 22: No route to host")
	w.restart()

	status, err := w.Client().UpdateStatus()
	if err != nil {
		t.Fatalf("UpdateStatus after restart: %v", err)
	}
	for _, want := range []string{"linux/amd64", "linux/arm64"} {
		if !slices.Contains(status.FleetPlatforms, want) {
			t.Fatalf("FleetPlatforms after restart = %v, missing persisted %s", status.FleetPlatforms, want)
		}
	}

	allMissing, err := w.Client().StageFleet(protocol.StageFleetMessage{
		Build:       string(target),
		FromMachine: "m-laptop",
		FromName:    "laptop",
	})
	if err != nil {
		t.Fatalf("StageFleet after restart: %v", err)
	}
	if !slices.Equal(allMissing.MissingPlatforms, []string{"linux/amd64", "linux/arm64"}) {
		t.Fatalf("missing platforms after restart = %v, want [linux/amd64 linux/arm64]", allMissing.MissingPlatforms)
	}

	withoutAmd, err := w.Client().StageFleet(protocol.StageFleetMessage{
		Build:           string(target),
		FromMachine:     "m-laptop",
		FromName:        "laptop",
		WithoutOutposts: []string{"amd-box"},
	})
	if err != nil {
		t.Fatalf("StageFleet --without amd-box after restart: %v", err)
	}
	if !slices.Equal(withoutAmd.MissingPlatforms, []string{"linux/arm64"}) {
		t.Fatalf("missing platforms with --without amd-box after restart = %v, want [linux/arm64]", withoutAmd.MissingPlatforms)
	}

	withoutBoth, err := w.Client().StageFleet(protocol.StageFleetMessage{
		Build:           string(target),
		FromMachine:     "m-laptop",
		FromName:        "laptop",
		WithoutOutposts: []string{"arm-box", "amd-box"},
	})
	if err != nil {
		t.Fatalf("StageFleet --without both: %v", err)
	}
	if len(withoutBoth.MissingPlatforms) != 0 || withoutBoth.Run == nil || withoutBoth.Run.Phase != protocol.UpdatePhaseApplying {
		t.Fatalf("StageFleet --without both = %+v, want applying run with no missing platforms", withoutBoth)
	}
}

func TestAFleetStagedWhileTheHomeIsStillStartingKeepsApplyingOnceStartupEnds(t *testing.T) {
	inWorldHeldAt(t, []string{pausepoint.DaemonStartupRecovery}, func(t *testing.T, w *world, held map[string]*testworld.Pause) {
		startup := held[pausepoint.DaemonStartupRecovery]
		startup.Await()
		target, err := json.Marshal(bridge.Build{Version: "2.0.0-early", SourceFingerprint: "git:2.0.0-early", ProtocolVersion: protocol.ProtocolVersion})
		if err != nil {
			t.Fatal(err)
		}
		staged, err := w.Client().StageFleet(protocol.StageFleetMessage{Build: string(target), FromMachine: "m-laptop", FromName: "laptop"})
		if err != nil {
			t.Fatalf("StageFleet while the home is starting: %v", err)
		}
		if staged.Run == nil || staged.Run.Phase != protocol.UpdatePhaseApplying {
			t.Fatalf("StageFleet while the home is starting = %+v, want an applying run", staged)
		}

		startup.Release()
		w.advance(0)

		status, err := w.Client().UpdateStatus()
		if err != nil {
			t.Fatalf("UpdateStatus once the home started: %v", err)
		}
		if status.Run == nil || status.Run.ID != staged.Run.ID || status.Run.Phase != protocol.UpdatePhaseApplying {
			t.Fatalf("run once the home started = %+v, want run %s still applying", status.Run, staged.Run.ID)
		}
	})
}

func TestStageFleetProbesOutpostWhosePlatformIsUnrecorded(t *testing.T) {
	w := &world{World: prepareWorld(t)}
	startScriptedOutpost(t, w, "arm-box", "d-44444444444444444444444444444444").Command("uname", "echo Linux aarch64")
	w.Vars = append(w.Vars, "ATTN_HARNESS_OUTPOST_BINARY=")
	w.start()
	app := w.App()
	app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "arm-box", Destination: "arm-box"})
	testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
	})

	w.ssh.Fail("arm-box", "ssh: connect to host arm-box port 22: No route to host")
	w.stop()
	forgetOutpostPlatforms(t, w)
	w.start()
	status, err := w.Client().UpdateStatus()
	if err != nil {
		t.Fatalf("UpdateStatus with the outpost's platform unrecorded: %v", err)
	}
	if slices.Contains(status.FleetPlatforms, "linux/arm64") {
		t.Fatalf("FleetPlatforms before the probe = %v, want no linux/arm64", status.FleetPlatforms)
	}

	w.ssh.Restore("arm-box")
	target, err := json.Marshal(bridge.Build{Version: "2.0.0-probe", SourceFingerprint: "git:2.0.0-probe", ProtocolVersion: protocol.ProtocolVersion})
	if err != nil {
		t.Fatal(err)
	}
	got, err := w.Client().StageFleet(protocol.StageFleetMessage{Build: string(target), FromMachine: "m-laptop", FromName: "laptop"})
	if err != nil {
		t.Fatalf("StageFleet with an unprobed outpost: %v", err)
	}
	if !slices.Equal(got.MissingPlatforms, []string{"linux/arm64"}) {
		t.Fatalf("missing platforms = %v, want [linux/arm64]", got.MissingPlatforms)
	}
}

// forgetOutpostPlatforms leaves the stopped world's outposts as a home that paired them before attn recorded platforms
// left them.
func forgetOutpostPlatforms(t *testing.T, w *world) {
	t.Helper()
	db, err := sql.Open("sqlite3", filepath.Join(w.Dir, "home.db"))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec("UPDATE machines SET platform = NULL"); err != nil {
		t.Fatal(err)
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}
}

func TestStageFleetRefusesASecondRequestWhileStaging(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		staging := filepath.Join(t.TempDir(), "staging")
		if err := syscall.Mkfifo(staging, 0o600); err != nil {
			t.Fatal(err)
		}
		stages := filepath.Join(t.TempDir(), "stages")
		startScriptedOutpost(t, w, "box", "d-33333333333333333333333333333333").Command("attnd", "[ \"$1\" = _outpost-install ] && { echo stage >> '"+stages+"'; read -r _ < '"+staging+"'; }\nexit 0")
		app := w.App()
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "box", Destination: "box"})
		testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
			return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
		})

		target, err := json.Marshal(bridge.Build{Version: "2.0.0-race", SourceFingerprint: "git:2.0.0-race", ProtocolVersion: protocol.ProtocolVersion})
		if err != nil {
			t.Fatal(err)
		}
		msg := protocol.StageFleetMessage{Build: string(target), FromMachine: "m-laptop", FromName: "laptop"}

		type outcome struct {
			result *protocol.StageFleetResult
			err    error
		}
		first := make(chan outcome, 1)
		go func() {
			res, err := w.Client().StageFleet(msg)
			first <- outcome{res, err}
		}()
		release := openWhenRead(t, staging)

		second, secondErr := w.Client().StageFleet(msg)
		if secondErr == nil || !strings.Contains(secondErr.Error(), "still staging") {
			t.Fatalf("concurrent StageFleet while first is staging = (%+v, %v), want 'still staging' refusal", second, secondErr)
		}

		if _, err := release.WriteString("\n"); err != nil {
			t.Fatal(err)
		}
		release.Close()
		got := <-first
		if got.err != nil || got.result == nil || got.result.Run == nil || got.result.Run.Phase != protocol.UpdatePhaseApplying {
			t.Fatalf("first StageFleet = (%+v, %v), want applying run", got.result, got.err)
		}
		if staged := linesIn(t, stages); staged != 1 {
			t.Fatalf("the outpost staged %d times, want 1", staged)
		}
	})
}

// openWhenRead opens the FIFO at path for writing, which returns once a process opens it to read.
func openWhenRead(t *testing.T, path string) *os.File {
	t.Helper()
	opened := make(chan *os.File, 1)
	go func() {
		writer, err := os.OpenFile(path, os.O_WRONLY, 0)
		if err != nil {
			t.Error(err)
		}
		opened <- writer
	}()
	select {
	case writer := <-opened:
		if writer == nil {
			t.FailNow()
		}
		return writer
	case <-time.After(fakeagent.HangGuard):
		t.Fatalf("nothing opened %s to read within %s", path, fakeagent.HangGuard)
		return nil
	}
}
