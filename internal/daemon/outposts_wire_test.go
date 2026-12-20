package daemon_test

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"path/filepath"
	"slices"
	"strings"
	"sync/atomic"
	"testing"
	"testing/synctest"
	"time"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/bridge/memnet"
	"github.com/victorarias/attn/internal/buildinfo"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/enrollment"
	"github.com/victorarias/attn/internal/outpostbuild"
	"github.com/victorarias/attn/internal/outpostssh"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const farDestination = "far"

// farOutpost is an outpost the test serves: the home reaches it over the world's fake ssh when the world starts its
// daemon as a program, and through a dialer the daemon takes in process otherwise.
type farOutpost struct {
	network *memnet.Listener
	ssh     *testworld.SSH
	resume  func()
}

func startFarOutpost(t *testing.T, w *world, connected func(*bridge.Conn)) *farOutpost {
	t.Helper()
	return startFarOutpostWith(t, w, connected, bridge.Handlers{})
}

func startFarOutpostWith(t *testing.T, w *world, connected func(*bridge.Conn), handlers bridge.Handlers) *farOutpost {
	t.Helper()
	if _, ok := handlers[daemon.BridgeCallRecovery]; !ok {
		handlers[daemon.BridgeCallRecovery] = answerBridgeCall
	}
	if _, ok := handlers[daemon.BridgeCallCopy]; !ok {
		handlers[daemon.BridgeCallCopy] = answerBridgeCall
	}
	o := &farOutpost{}
	if connected == nil {
		connected = func(*bridge.Conn) {}
	}
	build := bridge.Build{Version: buildinfo.Version, SourceFingerprint: buildinfo.SourceFingerprint, ProtocolVersion: protocol.ProtocolVersion}
	var listener net.Listener
	if w.asProgram() {
		w.program()
		o.ssh = w.ssh
		listener = w.ssh.RouteScripted(farDestination).Bridges
		build = testworld.AttnBuild(t)
	} else {
		o.network = memnet.Listen()
		listener = o.network
	}
	self := bridge.Identity{Instance: "default", DaemonID: "d-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", Build: build}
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
	if o.network != nil {
		w.useBridgeDialer(o.dial)
	}
	return o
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

func (o *farOutpost) dial(ctx context.Context, _, _ string) (net.Conn, error) {
	return o.network.Dial(ctx)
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
			inBubble(t, func(t *testing.T, w *world) {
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
				testworld.AwaitSince(app, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
					return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
				})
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
	inBubble(t, func(t *testing.T, w *world) {
		far := startFarOutpost(t, w, nil)
		app := w.App()
		recovered := w.PassesOf(pausepoint.OutpostRecoveryApplied)
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: farDestination})
		testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
			return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
		})
		<-recovered

		mark := len(app.Log())
		far.resetEachLink()
		far.silence()
		w.advance(3 * time.Second)
		got := awaitOutpostUpdate(app, mark, func(o protocol.OutpostInfo) bool { return o.State == protocol.OutpostStateStalled })
		if len(got) != 1 || got[0].State != protocol.OutpostStateStalled || got[0].Reach != protocol.OutpostReachReachable {
			t.Fatalf("after 3s silence: %s", describeOutposts(got))
		}
		w.advance(56 * time.Second)
		if got := updatesAfterConnected(app, mark); len(got) != 1 {
			t.Fatalf("changed reach before 60s: %s", describeOutposts(got))
		}
		w.advance(time.Second)
		got = awaitOutpostUpdate(app, mark, func(o protocol.OutpostInfo) bool { return o.State == protocol.OutpostStateLost })
		if len(got) < 2 || got[1].State != protocol.OutpostStateLost || got[1].Reach != protocol.OutpostReachUnreachable {
			t.Fatalf("after 60s silence: %s", describeOutposts(got))
		}
		w.advance(time.Minute)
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
		w.advance(time.Minute)
		got = awaitOutpostUpdate(app, mark, func(o protocol.OutpostInfo) bool {
			return strings.Contains(protocol.Deref(o.LastError), "Connection refused")
		})
		if len(got) != 1 || got[0].State != protocol.OutpostStateLost || !strings.Contains(protocol.Deref(got[0].LastError), "Connection refused") {
			t.Fatalf("a refused redial published %d updates, want one naming the refusal:\n%s", len(got), describeOutposts(got))
		}
	})
}

// awaitOutpostUpdate waits for an update of the app's one outpost since mark that matches, and answers the updates of it
// since mark that follow the ones still connected.
func awaitOutpostUpdate(app *testworld.Peer, mark int, match func(protocol.OutpostInfo) bool) []protocol.OutpostInfo {
	testworld.AwaitSince(app, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return len(m.Outposts) == 1 && match(m.Outposts[0])
	})
	return updatesAfterConnected(app, mark)
}

func updatesAfterConnected(app *testworld.Peer, mark int) []protocol.OutpostInfo {
	got := outpostUpdates(app, mark)
	for len(got) > 0 && got[0].State == protocol.OutpostStateConnected {
		got = got[1:]
	}
	return got
}

func describeOutposts(rows []protocol.OutpostInfo) string {
	var lines []string
	for _, row := range rows {
		lines = append(lines, string(row.State)+" "+protocol.Deref(row.LastError))
	}
	return strings.Join(lines, "\n")
}

type refusingInstallSSH struct {
	*outpostssh.Client
	probes, installs int
	probing          chan struct{}
	failure          error
}

func (r *refusingInstallSSH) EnsureMaster(context.Context) error            { return nil }
func (r *refusingInstallSSH) ExitMaster(context.Context) error              { return nil }
func (r *refusingInstallSSH) Remove(context.Context, enrollment.Home) error { return nil }
func (r *refusingInstallSSH) Probe(ctx context.Context) (outpostssh.Probe, error) {
	r.probes++
	if r.probing != nil {
		select {
		case <-r.probing:
		case <-ctx.Done():
			return outpostssh.Probe{}, ctx.Err()
		}
	}
	return outpostssh.Probe{Platform: "linux/amd64", Build: &bridge.Build{Version: "earlier", SourceFingerprint: "git:earlier", ProtocolVersion: protocol.ProtocolVersion}}, nil
}
func (r *refusingInstallSSH) Stage(_ context.Context, _ outpostbuild.Binaries, _ bridge.Build, phase func(string)) error {
	r.installs++
	phase("verifying")
	if r.failure != nil {
		return r.failure
	}
	return fmt.Errorf("the outpost refused this install")
}
func (r *refusingInstallSSH) Bridge(context.Context) (net.Conn, error) {
	return nil, fmt.Errorf("cannot bridge a refused install")
}

func TestAnUnpairedOutpostShowsWhyItsInstallFailedAndDoesNotRepeatIt(t *testing.T) {
	inProcess(t, needsDaemonHook)
	inBubble(t, func(t *testing.T, w *world) {
		t.Setenv("ATTN_HARNESS_DATA_DIR", w.Dir)
		t.Setenv("ATTN_HARNESS_OUTPOST_BINARY", "fixture-build")
		cause := "error[E0463]: can't find crate for `core`"
		ssh := &refusingInstallSSH{
			Client:  outpostssh.For("fixture", "unused", "default"),
			failure: fmt.Errorf("build outpost linux/amd64: %w", &outpostbuild.CommandError{Name: "make", Err: errors.New("exit status 2"), Cause: cause, Log: "/data/build.log"}),
		}
		w.daemon.UseOutpostSSH(ssh)
		app := w.App()
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "outpost", Destination: "fixture"})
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
		if outcome := protocol.Deref(row.Update.Outcome); !strings.Contains(outcome, cause) || !strings.Contains(outcome, "full output in /data/build.log") {
			t.Fatalf("outcome %q lost the cause or the log", outcome)
		}
		for _, delay := range []time.Duration{10 * time.Second, 20 * time.Second, 40 * time.Second} {
			w.advance(delay)
		}
		if ssh.installs != 1 || ssh.probes < 4 {
			t.Fatalf("after retries: installs=%d probes=%d, want one install and continued probes", ssh.installs, ssh.probes)
		}
		mark := app.EventCount()
		app.Send(protocol.UpdateOutpostMessage{Cmd: protocol.CmdUpdateOutpost, ID: row.ID})
		testworld.AwaitSince(app, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
			return len(m.Outposts) == 1 && m.Outposts[0].Update != nil && m.Outposts[0].Update.Phase == protocol.OutpostUpdatePhaseFailed
		})
		for _, delay := range []time.Duration{10 * time.Second, 20 * time.Second, 40 * time.Second} {
			w.advance(delay)
		}
		if ssh.installs != 2 || ssh.probes < 8 {
			t.Fatalf("explicit Update and later retries: installs=%d probes=%d, want two installs and continued probes", ssh.installs, ssh.probes)
		}
		t.Logf("Add refused once, probes continued across retries, and explicit Update attempted once more: installs=%d probes=%d", ssh.installs, ssh.probes)
	})
}

func TestAnOutpostUpdateShowsAtOnceAndARepeatedRequestJoinsIt(t *testing.T) {
	inProcess(t, needsDaemonHook)
	inBubble(t, func(t *testing.T, w *world) {
		t.Setenv("ATTN_HARNESS_DATA_DIR", w.Dir)
		t.Setenv("ATTN_HARNESS_OUTPOST_BINARY", "fixture-build")
		ssh := &refusingInstallSSH{Client: outpostssh.For("fixture", "unused", "default"), probing: make(chan struct{})}
		w.daemon.UseOutpostSSH(ssh)
		app := w.App()
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "outpost", Destination: "fixture"})
		row := testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool { return len(m.Outposts) == 1 }).Outposts[0]
		updateThriceWhileProbing := func(moment string, installs int) {
			t.Helper()
			synctest.Wait()
			mark := app.EventCount()
			for range 3 {
				app.Send(protocol.UpdateOutpostMessage{Cmd: protocol.CmdUpdateOutpost, ID: row.ID})
			}
			testworld.AwaitSince(app, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
				return len(m.Outposts) == 1 && m.Outposts[0].Update != nil && m.Outposts[0].Update.Phase == protocol.OutpostUpdatePhaseConnecting
			})
			synctest.Wait()
			close(ssh.probing)
			testworld.AwaitSince(app, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
				return len(m.Outposts) == 1 && m.Outposts[0].Update != nil && m.Outposts[0].Update.Phase == protocol.OutpostUpdatePhaseFailed
			})
			synctest.Wait()
			var phases []string
			for _, update := range outpostUpdates(app, mark) {
				if update.Update != nil && (len(phases) == 0 || phases[len(phases)-1] != string(update.Update.Phase)) {
					phases = append(phases, string(update.Update.Phase))
				}
			}
			if got := strings.Join(phases, " "); got != "connecting verifying failed" || ssh.installs != installs {
				t.Fatalf("three Update requests %s: phases %q, installs %d; want \"connecting verifying failed\" and %d installs", moment, got, ssh.installs, installs)
			}
			t.Logf("three Update requests %s showed connecting before the probe answered and ran one install: phases %q", moment, phases)
		}
		updateThriceWhileProbing("during the Add's first probe", 1)
		ssh.probing = make(chan struct{})
		updateThriceWhileProbing("after the Add's install failed", 2)
	})
}

func TestACallAnOutpostSendsAsItsBridgeOpensWaitsForTheHomeToRecordTheBridge(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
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

type scriptedOutpostSSH struct {
	*outpostssh.Client
	platform    string
	build       bridge.Build
	dial        func(context.Context) (net.Conn, error)
	onStage     func(context.Context) error
	unreachable atomic.Bool
	staged      atomic.Int32
}

func (s *scriptedOutpostSSH) EnsureMaster(context.Context) error {
	if s.unreachable.Load() {
		return &outpostssh.Error{ExitCode: 255, Stderr: "ssh: connect to host " + s.Destination + " port 22: No route to host"}
	}
	return nil
}
func (s *scriptedOutpostSSH) ExitMaster(context.Context) error              { return nil }
func (s *scriptedOutpostSSH) Remove(context.Context, enrollment.Home) error { return nil }
func (s *scriptedOutpostSSH) StopDaemon(context.Context) error              { return nil }
func (s *scriptedOutpostSSH) Switch(context.Context, outpostbuild.Binaries, bridge.Build, bool, *outpostssh.Pusher) error {
	return nil
}
func (s *scriptedOutpostSSH) Probe(context.Context) (outpostssh.Probe, error) {
	return outpostssh.Probe{Platform: s.platform, Build: &s.build}, nil
}
func (s *scriptedOutpostSSH) Bridge(ctx context.Context) (net.Conn, error) {
	return s.dial(ctx)
}
func (s *scriptedOutpostSSH) Stage(ctx context.Context, _ outpostbuild.Binaries, _ bridge.Build, _ func(string)) error {
	s.staged.Add(1)
	if s.onStage != nil {
		return s.onStage(ctx)
	}
	return nil
}

func startNamedFarOutpost(t *testing.T, daemonID string) *farOutpost {
	t.Helper()
	handlers := bridge.Handlers{
		daemon.BridgeCallRecovery: answerBridgeCall,
		daemon.BridgeCallCopy:     answerBridgeCall,
	}
	o := &farOutpost{network: memnet.Listen()}
	self := bridge.Identity{Instance: "default", DaemonID: daemonID, Build: bridge.Build{Version: buildinfo.Version, SourceFingerprint: buildinfo.SourceFingerprint, ProtocolVersion: protocol.ProtocolVersion}}
	ctx, cancel := context.WithCancel(context.Background())
	served := make(chan error, 1)
	go func() {
		served <- bridge.Serve(ctx, o.network, bridge.ServerConfig{
			Self:        func() bridge.Identity { return self },
			HostKeyPath: filepath.Join(t.TempDir(), "bridge_host_key"),
			Handlers:    handlers,
		}, func(*bridge.Conn) {})
	}()
	t.Cleanup(func() {
		cancel()
		<-served
	})
	return o
}

func TestStageFleetFiltersWithoutOutpostsAndPersistsPlatformsAcrossRestart(t *testing.T) {
	inProcess(t, needsScriptedOutpost)
	inBubble(t, func(t *testing.T, w *world) {
		armOutpost := startNamedFarOutpost(t, "d-11111111111111111111111111111111")
		amdOutpost := startNamedFarOutpost(t, "d-22222222222222222222222222222222")
		selfBuild := bridge.Build{Version: buildinfo.Version, SourceFingerprint: buildinfo.SourceFingerprint, ProtocolVersion: protocol.ProtocolVersion}
		const armDest = "arm-box"
		const amdDest = "amd-box"
		remotes := map[string]*scriptedOutpostSSH{
			armDest: {Client: outpostssh.For(armDest, "", "default"), platform: "linux/arm64", build: selfBuild, dial: func(ctx context.Context) (net.Conn, error) { return armOutpost.dial(ctx, "ssh", armDest) }},
			amdDest: {Client: outpostssh.For(amdDest, "", "default"), platform: "linux/amd64", build: selfBuild, dial: func(ctx context.Context) (net.Conn, error) { return amdOutpost.dial(ctx, "ssh", amdDest) }},
		}
		w.useOutpostSSHFor(func(destination string) daemon.OutpostRemote { return remotes[destination] })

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

		remotes[armDest].unreachable.Store(true)
		remotes[amdDest].unreachable.Store(true)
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
	})
}

func TestAFleetStagedWhileTheHomeIsStillStartingKeepsApplyingOnceStartupEnds(t *testing.T) {
	inBubbleHeldAt(t, []string{pausepoint.DaemonStartupRecovery}, func(t *testing.T, w *world, held map[string]*testworld.Pause) {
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
	inProcess(t, needsDaemonHook)
	inBubble(t, func(t *testing.T, w *world) {
		box := startNamedFarOutpost(t, "d-44444444444444444444444444444444")
		selfBuild := bridge.Build{Version: buildinfo.Version, SourceFingerprint: buildinfo.SourceFingerprint, ProtocolVersion: protocol.ProtocolVersion}
		const dest = "100.64.0.10:19428"
		var platform atomic.Pointer[string]
		empty := ""
		platform.Store(&empty)
		remote := &scriptedOutpostSSH{
			Client: outpostssh.For(dest, "", "default"),
			build:  selfBuild,
			dial:   func(ctx context.Context) (net.Conn, error) { return box.dial(ctx, "ssh", dest) },
		}
		w.daemon.UseOutpostSSH(&dynamicPlatformOutpostSSH{scriptedOutpostSSH: remote, platform: &platform})
		app := w.App()
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "unprobed", Destination: dest})
		testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
			return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
		})

		arm := "linux/arm64"
		platform.Store(&arm)
		target, err := json.Marshal(bridge.Build{Version: "2.0.0-probe", SourceFingerprint: "git:2.0.0-probe", ProtocolVersion: protocol.ProtocolVersion})
		if err != nil {
			t.Fatal(err)
		}
		got, err := w.Client().StageFleet(protocol.StageFleetMessage{
			Build:       string(target),
			FromMachine: "m-laptop",
			FromName:    "laptop",
		})
		if err != nil {
			t.Fatalf("StageFleet on unprobed outpost: %v", err)
		}
		if !slices.Equal(got.MissingPlatforms, []string{"linux/arm64"}) {
			t.Fatalf("missing platforms = %v, want [linux/arm64]", got.MissingPlatforms)
		}
	})
}

type dynamicPlatformOutpostSSH struct {
	*scriptedOutpostSSH
	platform *atomic.Pointer[string]
}

func (s *dynamicPlatformOutpostSSH) Probe(context.Context) (outpostssh.Probe, error) {
	return outpostssh.Probe{Platform: *s.platform.Load(), Build: &s.build}, nil
}

func TestStageFleetRefusesASecondRequestWhileStaging(t *testing.T) {
	inProcess(t, needsDaemonHook)
	inBubble(t, func(t *testing.T, w *world) {
		t.Setenv("ATTN_HARNESS_DATA_DIR", w.Dir)
		t.Setenv("ATTN_HARNESS_OUTPOST_BINARY", "fixture-build")
		box := startNamedFarOutpost(t, "d-33333333333333333333333333333333")
		selfBuild := bridge.Build{Version: buildinfo.Version, SourceFingerprint: buildinfo.SourceFingerprint, ProtocolVersion: protocol.ProtocolVersion}
		const dest = "100.64.0.9:19428"
		entered := make(chan struct{}, 2)
		release := make(chan struct{})
		remote := &scriptedOutpostSSH{
			Client:   outpostssh.For(dest, "", "default"),
			platform: "linux/amd64",
			build:    selfBuild,
			dial:     func(ctx context.Context) (net.Conn, error) { return box.dial(ctx, "ssh", dest) },
			onStage: func(ctx context.Context) error {
				entered <- struct{}{}
				select {
				case <-release:
					return nil
				case <-ctx.Done():
					return ctx.Err()
				}
			},
		}
		w.daemon.UseOutpostSSH(remote)
		app := w.App()
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "box", Destination: dest})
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
		<-entered

		second, secondErr := w.Client().StageFleet(msg)
		if secondErr == nil || !strings.Contains(secondErr.Error(), "still staging") {
			t.Fatalf("concurrent StageFleet while first is staging = (%+v, %v), want 'still staging' refusal", second, secondErr)
		}

		close(release)
		got := <-first
		if got.err != nil || got.result == nil || got.result.Run == nil || got.result.Run.Phase != protocol.UpdatePhaseApplying {
			t.Fatalf("first StageFleet = (%+v, %v), want applying run", got.result, got.err)
		}
		if calls := remote.staged.Load(); calls != 1 {
			t.Fatalf("outpost Stage called %d times, want 1", calls)
		}
	})
}
