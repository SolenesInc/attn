package daemon_test

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"testing"
	"testing/synctest"
	"time"

	"golang.org/x/crypto/ssh"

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

var outpostAddress = &net.TCPAddr{IP: net.IPv4(100, 64, 0, 7), Port: 19428}

type outpostLink int

const (
	linkUp outpostLink = iota
	linkResets
	linkRefused
)

type farOutpost struct {
	network *memnet.Listener
	link    atomic.Int32
	port    atomic.Int32
	failure atomic.Pointer[outpostssh.Error]
	workers sync.WaitGroup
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
	o := &farOutpost{network: memnet.Listen()}
	if connected == nil {
		connected = func(*bridge.Conn) {}
	}
	o.port.Store(50000)
	self := bridge.Identity{Instance: "default", DaemonID: "d-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", Build: bridge.Build{Version: buildinfo.Version, SourceFingerprint: buildinfo.SourceFingerprint, ProtocolVersion: protocol.ProtocolVersion}}
	ctx, cancel := context.WithCancel(context.Background())
	served := make(chan error, 1)
	go func() {
		served <- bridge.Serve(ctx, o.network, bridge.ServerConfig{
			Self:        func() bridge.Identity { return self },
			HostKeyPath: filepath.Join(t.TempDir(), "bridge_host_key"),
			Handlers:    handlers,
		}, connected)
	}()
	t.Cleanup(func() {
		cancel()
		<-served
		o.workers.Wait()
	})
	w.useBridgeDialer(o.dial)
	return o
}

func answerBridgeCall(_ *bridge.Conn, incoming ssh.NewChannel) {
	bridge.Answer(incoming, func(context.Context, []byte) (any, error) { return struct{}{}, nil })
}

func (o *farOutpost) dial(ctx context.Context, network, _ string) (net.Conn, error) {
	if failure := o.failure.Load(); failure != nil {
		return nil, failure
	}
	local := &net.TCPAddr{IP: net.IPv4(127, 0, 0, 1), Port: int(o.port.Add(1))}
	switch outpostLink(o.link.Load()) {
	case linkRefused:
		return nil, &net.OpError{Op: "dial", Net: "tcp", Addr: outpostAddress, Err: os.NewSyscallError("connect", syscall.ECONNREFUSED)}
	case linkResets:
		home, _ := net.Pipe()
		return &tcpConn{Conn: home, local: local, reset: true}, nil
	}
	conn, err := o.network.Dial(ctx)
	if err != nil {
		return nil, err
	}
	return &tcpConn{Conn: conn, local: local}, nil
}

type tcpConn struct {
	net.Conn
	local  *net.TCPAddr
	remote *net.TCPAddr
	reset  bool
}

func (c *tcpConn) LocalAddr() net.Addr { return c.local }
func (c *tcpConn) RemoteAddr() net.Addr {
	if c.remote != nil {
		return c.remote
	}
	return outpostAddress
}

func (c *tcpConn) Read(data []byte) (int, error) {
	if c.reset {
		return 0, c.fail("read", os.NewSyscallError("read", syscall.ECONNRESET))
	}
	n, err := c.Conn.Read(data)
	return n, c.fail("read", err)
}

func (c *tcpConn) Write(data []byte) (int, error) {
	if c.reset {
		return 0, c.fail("write", os.NewSyscallError("write", syscall.ECONNRESET))
	}
	n, err := c.Conn.Write(data)
	return n, c.fail("write", err)
}

func (c *tcpConn) fail(op string, err error) error {
	if err == nil || err == io.EOF {
		return err
	}
	return &net.OpError{Op: op, Net: "tcp", Source: c.LocalAddr(), Addr: c.RemoteAddr(), Err: err}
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
	refusal := &outpostssh.Error{ExitCode: 255, Stderr: "Permission denied (publickey)."}
	for _, tc := range []struct {
		name    string
		state   protocol.OutpostState
		failure *outpostssh.Error
		delays  []int
	}{
		{name: "lost", state: protocol.OutpostStateLost, delays: []int{2, 4, 8, 16, 32, 64, 128, 128}},
		{name: "refused", state: protocol.OutpostStateRefused, failure: refusal, delays: []int{10, 20, 40, 80, 128, 128}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			inBubble(t, func(t *testing.T, w *world) {
				far := startFarOutpost(t, w, nil)
				far.link.Store(int32(linkRefused))
				far.failure.Store(tc.failure)
				attempts := make(chan time.Time, 1)
				w.daemon.UseBridgeDialer(func(ctx context.Context, network, address string) (net.Conn, error) {
					select {
					case attempts <- time.Now():
					case <-ctx.Done():
						return nil, ctx.Err()
					}
					return far.dial(ctx, network, address)
				})
				app := w.App()
				app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: outpostAddress.String()})
				row := testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
					return len(m.Outposts) == 1 && m.Outposts[0].State == tc.state
				}).Outposts[0]
				var last time.Time
				takeAttempt := func(want time.Time) {
					t.Helper()
					select {
					case at := <-attempts:
						if !at.Equal(want) {
							t.Fatalf("redial at %s, want %s", at, want)
						}
						last = at
					default:
						t.Fatalf("no redial at %s", want)
					}
				}
				noAttempt := func() {
					t.Helper()
					select {
					case at := <-attempts:
						t.Fatalf("unexpected redial after %s", at.Sub(last))
					default:
					}
				}
				w.advance(0)
				takeAttempt(time.Now())
				waits := func(seconds ...int) {
					t.Helper()
					for _, seconds := range seconds {
						delay := time.Duration(seconds) * time.Second
						want := last.Add(delay)
						w.advance(delay - time.Nanosecond)
						noAttempt()
						w.advance(time.Nanosecond)
						takeAttempt(want)
					}
				}
				waits(tc.delays...)

				far.link.Store(int32(linkUp))
				far.failure.Store(nil)
				mark := app.EventCount()
				waits(128)
				testworld.AwaitSince(app, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
					return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
				})
				far.link.Store(int32(linkRefused))
				far.failure.Store(tc.failure)
				far.network.Cut(true)
				mark = app.EventCount()
				w.advance(bridge.LostAfter)
				testworld.AwaitSince(app, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
					return len(m.Outposts) == 1 && m.Outposts[0].State == tc.state
				})
				takeAttempt(time.Now())
				waits(tc.delays[:3]...)

				now := time.Now()
				app.Send(protocol.RepairOutpostMessage{Cmd: protocol.CmdRepairOutpost, ID: row.ID})
				w.advance(0)
				takeAttempt(now)
				waits(tc.delays[:3]...)
				if tc.failure == nil {
					far.failure.Store(refusal)
				} else {
					far.failure.Store(nil)
				}
				waits(tc.delays[3:5]...)
				far.failure.Store(tc.failure)
				waits(tc.delays[5:]...)
				t.Logf("%s waits %v seconds; connection and Re-pair reset them; changing failure kinds preserves backoff", tc.name, tc.delays)
			})
		})
	}
}

func TestAnUnreachableOutpostPublishesOnlyWhenItsFailureChanges(t *testing.T) {
	for _, tc := range []struct {
		name    string
		link    outpostLink
		failing []string
	}{
		{name: "accepts and never speaks SSH", link: linkUp, failing: []string{"", "no frame for 1m0s"}},
		{name: "resets every connection", link: linkResets, failing: []string{"", "no frame for 1m0s", "connection reset by peer"}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			prepared := prepareWorld(t)
			inPreparedBubble(t, prepared, func(t *testing.T, w *world) {
				far := startFarOutpost(t, w, nil)
				app := w.App()
				app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: outpostAddress.String()})
				testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
					return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
				})
				w.advance(time.Second)

				mark := len(app.Log())
				far.network.Cut(true)
				far.link.Store(int32(tc.link))
				w.advance(3 * time.Second)
				got := outpostUpdates(app, mark)
				if len(got) != 1 || got[0].State != protocol.OutpostStateStalled || got[0].Reach != protocol.OutpostReachReachable {
					t.Fatalf("after 3s silence: %s", describeOutposts(got))
				}
				w.advance(56 * time.Second)
				if got := outpostUpdates(app, mark); len(got) != 1 {
					t.Fatalf("changed reach before 60s: %s", describeOutposts(got))
				}
				w.advance(time.Second)
				got = outpostUpdates(app, mark)
				if len(got) < 2 || got[1].State != protocol.OutpostStateLost || got[1].Reach != protocol.OutpostReachUnreachable {
					t.Fatalf("after 60s silence: %s", describeOutposts(got))
				}
				w.advance(time.Minute)
				got = outpostUpdates(app, mark)
				if len(got) != len(tc.failing) {
					t.Fatalf("a minute unreachable published %d outpost updates, want %d:\n%s", len(got), len(tc.failing), describeOutposts(got))
				}
				for i, want := range tc.failing {
					wantState := protocol.OutpostStateLost
					if i == 0 {
						wantState = protocol.OutpostStateStalled
					}
					if got[i].State != wantState || !strings.Contains(protocol.Deref(got[i].LastError), want) {
						t.Fatalf("update %d is %s %q, want %s naming %q:\n%s", i, got[i].State, protocol.Deref(got[i].LastError), wantState, want, describeOutposts(got))
					}
				}

				mark = len(app.Log())
				far.link.Store(int32(linkRefused))
				w.advance(time.Minute)
				got = outpostUpdates(app, mark)
				if len(got) != 1 || got[0].State != protocol.OutpostStateLost || !strings.Contains(protocol.Deref(got[0].LastError), "connection refused") {
					t.Fatalf("a refused redial published %d updates, want one naming the refusal:\n%s", len(got), describeOutposts(got))
				}
			})
		})
	}
}

func TestARefusedOutpostPublishesWhenItsRefusalChanges(t *testing.T) {
	prepared := prepareWorld(t)
	inPreparedBubble(t, prepared, func(t *testing.T, w *world) {
		far := startFarOutpost(t, w, nil)
		far.failure.Store(&outpostssh.Error{ExitCode: 255, Stderr: "Permission denied (publickey)."})
		app := w.App()
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: outpostAddress.String()})
		testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
			return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateRefused && strings.Contains(protocol.Deref(m.Outposts[0].LastError), "Permission denied")
		})
		w.advance(time.Second)
		mark := len(app.Log())
		w.advance(time.Minute)
		if got := outpostUpdates(app, mark); len(got) != 0 {
			t.Fatalf("refusing the same way for a minute published %d updates, want none:\n%s", len(got), describeOutposts(got))
		}

		far.failure.Store(&outpostssh.Error{ExitCode: 255, Stderr: "Host key verification failed."})
		mark = len(app.Log())
		w.advance(time.Minute)
		got := outpostUpdates(app, mark)
		if len(got) != 1 || got[0].State != protocol.OutpostStateRefused || !strings.Contains(protocol.Deref(got[0].LastError), "Host key verification failed") {
			t.Fatalf("a key the outpost does not accept published %d updates, want one naming it:\n%s", len(got), describeOutposts(got))
		}

		far.failure.Store(nil)
		w.advance(128 * time.Second)
		testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
			return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected && m.Outposts[0].LastError == nil
		})
	})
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

func TestAnUnpairedOutpostDoesNotRepeatARefusedInstall(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		t.Setenv("ATTN_HARNESS_DATA_DIR", w.Dir)
		t.Setenv("ATTN_HARNESS_OUTPOST_BINARY", "fixture-build")
		ssh := &refusingInstallSSH{Client: outpostssh.For("fixture", "unused", "default")}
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
		if !strings.Contains(protocol.Deref(row.Update.Outcome), "the outpost refused this install") {
			t.Fatalf("refusal reason lost: %+v", row.Update)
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

func TestAFailedBuildStepGivesTheUpdateItsCause(t *testing.T) {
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
		row := testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
			return len(m.Outposts) == 1 && m.Outposts[0].Update != nil && m.Outposts[0].Update.Phase == protocol.OutpostUpdatePhaseFailed
		}).Outposts[0]
		if got := protocol.Deref(row.Update.Cause); got != cause {
			t.Fatalf("update cause = %q, want %q (outcome %q)", got, cause, protocol.Deref(row.Update.Outcome))
		}
		if outcome := protocol.Deref(row.Update.Outcome); !strings.Contains(outcome, cause) || !strings.Contains(outcome, "full output in /data/build.log") {
			t.Fatalf("outcome %q lost the cause or the log", outcome)
		}
	})
}

func TestAnOutpostUpdateShowsAtOnceAndARepeatedRequestJoinsIt(t *testing.T) {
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
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: outpostAddress.String()})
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
	o.port.Store(50000)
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
		o.workers.Wait()
	})
	return o
}

func TestStageFleetFiltersWithoutOutpostsAndPersistsPlatformsAcrossRestart(t *testing.T) {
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

func TestStageFleetProbesOutpostWhosePlatformIsUnrecorded(t *testing.T) {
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
