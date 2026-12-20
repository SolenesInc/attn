package daemon

import (
	"context"
	"errors"
	"net"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/attndoc"
	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/bridge/memnet"
	"github.com/victorarias/attn/internal/enrollment"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/livedoc"
	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/outpostbuild"
	"github.com/victorarias/attn/internal/outpostssh"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/ptybackend"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/testworld"
)

type WireDaemon struct {
	d       *Daemon
	stopped chan error
}

func AgentAttributionSpans(ops []attndoc.Op) [][2]int {
	var sidecar blockSidecarState
	updateSidecarForOps(&sidecar, ops, livedoc.Edit{ID: "e1", Author: livedoc.Author{Kind: livedoc.AuthorAgent}})
	spans := make([][2]int, len(sidecar.Spans))
	for i, s := range sidecar.Spans {
		spans[i] = [2]int{s.Start, s.End}
	}
	return spans
}

func (w *WireDaemon) Harnesses() []harness.Harness { return w.d.harnesses() }

const ModuleProgramLineMax = moduleProgramLineMax

func StartWireDaemonWithTerminals(socketPath string, unix, ws, diag net.Listener, terminals *testworld.Terminals, nativeWatch bool, clock *stepclock.Clock, gardenClock func() time.Time, bridgeDialer func(context.Context, string, string) (net.Conn, error), outpostSSH func(string) OutpostRemote) (*WireDaemon, error) {
	d := New(socketPath)
	d.outpost.listen = func(string, string) (net.Listener, error) { return memnet.Listen(), nil }
	if outpostSSH != nil {
		d.outposts.remote = func(row store.Machine) outpostRemote { return outpostSSH(row.Destination) }
	} else if bridgeDialer != nil {
		d.outposts.remote = func(row store.Machine) outpostRemote {
			return &wireOutpostSSH{Client: outpostssh.For(row.Destination, "", "default"), dial: bridgeDialer, build: d.bridgeIdentity().Build}
		}
	}
	d.notebookSyncWatch = nativeWatch
	d.clock = clock
	d.vitals = machinevitals.New(clock)
	if gardenClock != nil {
		d.gardenNow = gardenClock
	}
	d.harnessHostBinary = os.Getenv("ATTN_TEST_PTY_HOST")
	switch onHost := os.Getenv("ATTN_TEST_WIRE_ON_PTY_HOST") != ""; {
	case terminals != nil:
		d.ptyBackend = terminals
	case os.Getenv("ATTN_PTY_HOST_BINARY") != "":
	case onHost && nativeWatch:
		shared, err := ptybackend.NewSharedHost(ptybackend.WorkerBackendConfig{
			DataRoot:         filepath.Dir(socketPath),
			DaemonInstanceID: "wire-shared-host",
			BinaryPath:       os.Getenv("ATTN_TEST_PTY_HOST"),
			Logf:             d.logf,
		})
		if err != nil {
			return nil, err
		}
		d.ptyBackend = shared
	default:
		d.ptyBackend = testworld.NewInProcessPTY(pty.NewManagerWithClock(d.logf, clock))
	}
	if terminals != nil || !nativeWatch {
		d.listenAgentSocket = listenAgentSocketInMemory
		if terminals != nil {
			d.listenAgentSocket = terminals.ListenAgentSocket
		}
		d.fsWatch = func(*stepclock.Clock, string, string, func([]string)) (*notebook.Watcher, error) { return nil, nil }
		d.folderWatch = func(*stepclock.Clock, string, func(), func(error)) *notebook.FolderWatcher { return nil }
	}
	d.listener = unix
	d.httpListener = ws
	d.diagListener = diag
	w := &WireDaemon{d: d, stopped: make(chan error, 1)}
	go func() { w.stopped <- d.Start() }()
	select {
	case <-d.Started():
		return w, nil
	case err := <-w.stopped:
		if d.store == nil {
			return nil, err
		}
		return nil, errors.Join(err, d.store.Close())
	}
}

func listenAgentSocketInMemory(string) (net.Listener, error) { return memnet.Listen(), nil }

func (w *WireDaemon) ReopenWithZeroAdmission(session protocol.SessionID) error {
	_, err := w.d.reopenSessionRuntime(sessionReopenPlan{SessionID: session})
	return err
}

func (w *WireDaemon) ReopenWithAnotherSessionsAdmission(session, other protocol.SessionID) error {
	admission, err := w.d.admitSessionDirectory(context.Background(), other, "")
	if err != nil {
		return err
	}
	_, err = w.d.reopenSessionRuntime(sessionReopenPlan{SessionID: session, Start: admission})
	return err
}

func (w *WireDaemon) Stop() error {
	w.d.Stop()
	return errors.Join(<-w.stopped, w.d.store.Close())
}

func (w *WireDaemon) RefuseDatabaseCommits() func() {
	return w.d.store.RefuseCommits()
}

func (w *WireDaemon) RefuseSessionDirectoryReads() func() {
	return w.d.store.RefuseSessionDirectoryReads()
}

func (w *WireDaemon) UseFileStat(stat func(string) (os.FileInfo, error)) {
	w.d.recentFileStat = stat
}

type OutpostRemote = outpostRemote

func (w *WireDaemon) UseOutpostSSH(remote outpostRemote) {
	w.d.outposts.remote = func(store.Machine) outpostRemote { return remote }
}

func (w *WireDaemon) UseOutpostSSHFor(factory func(destination string) OutpostRemote) {
	w.d.outposts.remote = func(row store.Machine) outpostRemote { return factory(row.Destination) }
}

const BridgeCall = bridgeCall

const (
	BracketedPasteGrace      = bracketedPasteGrace
	BracketedPasteGraceTimer = bracketedPasteGraceTimer
)
const BridgeCallRecovery = bridgeCallRecovery
const BridgeCallCopy = bridgeCallCopy

const AutomationScheduleTick = defaultAutomationScheduleInterval

const (
	BackupInterval = backupInterval
	BackupTimer    = backupTimer
)

func (w *WireDaemon) UseBridgeDialer(dial func(ctx context.Context, network, address string) (net.Conn, error)) {
	w.d.outposts.remote = func(row store.Machine) outpostRemote {
		return &wireOutpostSSH{Client: outpostssh.For(row.Destination, "", "default"), dial: dial, build: w.d.bridgeIdentity().Build}
	}
}

type wireOutpostSSH struct {
	*outpostssh.Client
	dial  func(context.Context, string, string) (net.Conn, error)
	build bridge.Build
}

func (s *wireOutpostSSH) EnsureMaster(context.Context) error { return nil }
func (s *wireOutpostSSH) ExitMaster(context.Context) error   { return nil }
func (s *wireOutpostSSH) Probe(context.Context) (outpostssh.Probe, error) {
	return outpostssh.Probe{Platform: "linux/amd64", Build: &s.build}, nil
}
func (s *wireOutpostSSH) Bridge(ctx context.Context) (net.Conn, error) {
	return s.dial(ctx, "ssh", s.Destination)
}
func (s *wireOutpostSSH) Stage(context.Context, outpostbuild.Binaries, bridge.Build, func(string)) error {
	return nil
}
func (s *wireOutpostSSH) Switch(context.Context, outpostbuild.Binaries, bridge.Build, bool, *outpostssh.Pusher) error {
	return nil
}
func (s *wireOutpostSSH) StopDaemon(context.Context) error              { return nil }
func (s *wireOutpostSSH) Remove(context.Context, enrollment.Home) error { return nil }

func UseShippedPasteGap(t testing.TB) {
	sessionmonitor.SubmitDelay = shippedSessionInputSubmitDelay
	t.Cleanup(func() { sessionmonitor.SubmitDelay = 0 })
}

func ShortenInputPlacementWindow(t testing.TB) {
	shipped := sessionmonitor.InputPlacementWindow
	sessionmonitor.InputPlacementWindow = 200 * time.Millisecond
	t.Cleanup(func() { sessionmonitor.InputPlacementWindow = shipped })
}

func (w *WireDaemon) ServeHomeGateway(phone HomeGatewayPhone, stream HomeGatewayStream) error {
	return w.d.ServeHomeGateway(phone, stream)
}

func (w *WireDaemon) MonitorLastAssistant(ctx context.Context, session protocol.SessionID) (string, error) {
	answer, err := Call[protocol.MonitorLastAssistantResult](ctx, w.d.router(), protocol.MonitorLastAssistantMessage{Cmd: protocol.CmdMonitorLastAssistant, SessionID: session})
	return answer.Text, err
}
