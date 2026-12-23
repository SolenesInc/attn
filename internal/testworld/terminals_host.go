package testworld

import (
	"context"
	"encoding/base64"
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
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/buildinfo"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/launchcontract"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/ptybackend"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/ptyworker"
	"github.com/victorarias/attn/internal/testworld/fakeptyhost"
)

var fakePTYHostBinary = sync.OnceValues(func() (string, error) {
	return provideBinary("ATTN_FAKE_PTY_HOST_BIN", "fakeptyhost", "github.com/victorarias/attn/scripts/fakeptyhost")
})

// ServePTYHost makes these terminals the PTY host of a daemon program: it returns the environment that has the daemon
// start the fake PTY host, which relays the daemon's PTY host protocol to these terminals. With a clock, the terminals
// hold it from each event they send the daemon until the daemon has applied it, and while an agent takes a prompt.
func (b *Terminals) ServePTYHost(t testing.TB, clock HostClock) []string {
	t.Helper()
	binary, err := fakePTYHostBinary()
	if err != nil {
		t.Fatal(err)
	}
	dir, err := os.MkdirTemp("", "fpty")
	if err != nil {
		t.Fatal(err)
	}
	socket := filepath.Join(dir, "terminals.sock")
	listener, err := net.Listen("unix", socket)
	if err != nil {
		t.Fatal(err)
	}
	server := &terminalsHost{terms: b, clock: clock, listener: listener, sessions: map[harness.TerminalID]*hostedTerminal{}, conns: map[net.Conn]string{}, lifelines: map[string]net.Conn{}}
	b.SetExitHandler(server.exited)
	b.SetStateHandler(server.observed)
	b.mu.Lock()
	b.clock = clock
	b.mu.Unlock()
	server.serving.Add(1)
	go server.accept()
	t.Cleanup(func() {
		server.close()
		_ = os.RemoveAll(dir)
	})
	return []string{"ATTN_PTY_HOST_BINARY=" + binary, fakeptyhost.SocketVar + "=" + socket}
}

type terminalsHost struct {
	terms    *Terminals
	clock    HostClock
	listener net.Listener
	serving  sync.WaitGroup

	mu        sync.Mutex
	closed    bool
	conns     map[net.Conn]string
	lifelines map[string]net.Conn
	sessions  map[harness.TerminalID]*hostedTerminal
	watchers  []*hostConn
}

type hostedTerminal struct {
	host      fakeptyhost.Host
	params    ptyhost.SpawnParams
	committed bool
	exit      *ptybackend.ExitInfo
	probe     *probeChild
	watchers  []*hostConn
	unwatched []func()
}

type hostConn struct {
	server    *terminalsHost
	host      fakeptyhost.Host
	daemonPID int
	conn      net.Conn
	heldMu    sync.Mutex
	watchTag  string
	ended     bool
	held      []func()
	writeMu   sync.Mutex
	enc       *json.Encoder
	selected  harness.TerminalID
	pending   []harness.TerminalID
	stream    ptybackend.Stream
}

func (s *terminalsHost) accept() {
	defer s.serving.Done()
	for {
		conn, err := s.listener.Accept()
		if err != nil {
			return
		}
		s.mu.Lock()
		if s.closed {
			s.mu.Unlock()
			_ = conn.Close()
			return
		}
		s.conns[conn] = ""
		s.serving.Add(1)
		s.mu.Unlock()
		go s.serve(conn)
	}
}

func (s *terminalsHost) close() {
	s.mu.Lock()
	s.closed = true
	conns := make([]net.Conn, 0, len(s.conns))
	for conn := range s.conns {
		conns = append(conns, conn)
	}
	lifelines := make(map[net.Conn]bool, len(s.lifelines))
	for _, lifeline := range s.lifelines {
		lifelines[lifeline] = true
	}
	s.mu.Unlock()
	_ = s.listener.Close()
	for _, conn := range conns {
		if !lifelines[conn] {
			_ = conn.Close()
		}
	}
	for lifeline := range lifelines {
		endLifeline(lifeline)
	}
	s.serving.Wait()
}

func endLifeline(lifeline net.Conn) {
	_ = lifeline.(*net.UnixConn).CloseWrite()
}

func (s *terminalsHost) serve(conn net.Conn) {
	defer s.serving.Done()
	defer func() {
		s.mu.Lock()
		delete(s.conns, conn)
		s.mu.Unlock()
		_ = conn.Close()
	}()
	dec := json.NewDecoder(conn)
	var header fakeptyhost.Header
	if err := dec.Decode(&header); err != nil {
		return
	}
	s.mu.Lock()
	s.conns[conn] = header.Host.SocketPath
	s.mu.Unlock()
	if header.Kind == fakeptyhost.KindLifeline {
		s.mu.Lock()
		s.lifelines[header.Host.SocketPath] = conn
		s.mu.Unlock()
		if json.NewEncoder(conn).Encode(fakeptyhost.Welcome{SnapshotFormat: buildinfo.SnapshotFormat}) == nil {
			_, _ = io.Copy(io.Discard, conn)
		}
		s.mu.Lock()
		unwatched := s.takeUnwatchedLocked(header.Host)
		s.mu.Unlock()
		releaseEach(unwatched)
		return
	}
	c := &hostConn{server: s, host: header.Host, daemonPID: header.DaemonPID, conn: conn, enc: json.NewEncoder(conn)}
	defer c.closed()
	for {
		var req ptyworker.RequestEnvelope
		if err := dec.Decode(&req); err != nil {
			return
		}
		if !c.handle(req) {
			return
		}
	}
}

func (c *hostConn) send(frame any) bool {
	c.writeMu.Lock()
	defer c.writeMu.Unlock()
	return c.enc.Encode(frame) == nil
}

func (c *hostConn) reply(id string, result any) bool {
	data, err := json.Marshal(result)
	if err != nil {
		return c.fail(id, ptyworker.ErrInternal, err.Error())
	}
	return c.send(ptyworker.ResponseEnvelope{Type: "res", ID: id, OK: true, Result: data})
}

func (c *hostConn) fail(id, code, message string) bool {
	return c.send(ptyworker.ResponseEnvelope{Type: "res", ID: id, Error: &ptyworker.RPCError{Code: code, Message: message}})
}

func (c *hostConn) failWith(id string, err error) bool {
	switch {
	case errors.Is(err, pty.ErrSessionNotFound):
		return c.fail(id, ptyworker.ErrSessionNotFound, err.Error())
	case strings.Contains(err.Error(), "has exited"):
		return c.fail(id, ptyworker.ErrSessionNotRunning, err.Error())
	default:
		return c.fail(id, ptyworker.ErrIO, err.Error())
	}
}

func decodeParams[T any](req ptyworker.RequestEnvelope) (T, error) {
	var params T
	if len(req.Params) == 0 {
		return params, nil
	}
	return params, json.Unmarshal(req.Params, &params)
}

func (c *hostConn) handle(req ptyworker.RequestEnvelope) bool {
	if req.Method == ptyworker.MethodHello {
		return c.hello(req)
	}
	if c.enc == nil {
		return false
	}
	ctx := context.Background()
	id := c.selected
	if id == "" {
		id = harness.TerminalID(req.SessionID)
	}
	switch req.Method {
	case ptyhost.MethodHostInfo:
		return c.reply(req.ID, ptyhost.HostInfoResult{HostPID: c.host.PID, SessionIDs: c.server.sessionIDs(c.host), SnapshotFormat: buildinfo.SnapshotFormat, Capabilities: []string{ptyhost.CapabilityProbeChild}})
	case ptyhost.MethodSpawn:
		params, err := decodeParams[ptyhost.SpawnParams](req)
		if err != nil {
			return c.fail(req.ID, ptyworker.ErrBadRequest, err.Error())
		}
		if err := c.server.spawn(ctx, c.host, params); err != nil {
			return c.fail(req.ID, ptyworker.ErrIO, err.Error())
		}
		c.pending = append(c.pending, harness.TerminalID(params.SessionID))
		return c.reply(req.ID, ptyhost.SpawnResult{HostPID: c.host.PID})
	case ptyhost.MethodCommit:
		params, err := decodeParams[ptyhost.CommitParams](req)
		if err != nil {
			return c.fail(req.ID, ptyworker.ErrBadRequest, err.Error())
		}
		if err := c.server.commit(harness.TerminalID(params.SessionID)); err != nil {
			return c.failWith(req.ID, err)
		}
		return c.reply(req.ID, map[string]bool{"ok": true})
	case ptyhost.MethodWatchAll:
		if !c.reply(req.ID, map[string]bool{"ok": true}) {
			return false
		}
		c.server.watchAll(c, req.ID)
		return true
	case ptyhost.MethodShutdown:
		c.server.removeAll(ctx, c.host)
		c.reply(req.ID, map[string]bool{"ok": true})
		c.server.end(c.host)
		return false
	case ptyworker.MethodInfo:
		info, err := c.server.info(ctx, id)
		if err != nil {
			return c.failWith(req.ID, err)
		}
		return c.reply(req.ID, info)
	case ptyworker.MethodHealth:
		if c.server.terms.stalled(id) {
			return c.stalledHealth(ctx, req.ID, id)
		}
		info, err := c.server.info(ctx, id)
		if err != nil {
			return c.failWith(req.ID, err)
		}
		return c.reply(req.ID, map[string]bool{"ok": true, "running": info.Running})
	case ptyworker.MethodScreenSnapshot:
		return c.snapshot(ctx, req.ID, id)
	case ptyworker.MethodReadText:
		params, err := decodeParams[ptyworker.ReadTextParams](req)
		if err != nil {
			return c.fail(req.ID, ptyworker.ErrBadRequest, err.Error())
		}
		text, err := c.server.terms.ReadText(ctx, id, params.Mode, params.Lines)
		if err != nil {
			return c.failWith(req.ID, err)
		}
		return c.reply(req.ID, text)
	case ptyworker.MethodWaitBlock:
		_, err := c.server.terms.WaitBlock(ctx, id, pty.WaitBlockParams{})
		return c.fail(req.ID, ptyworker.ErrBadRequest, err.Error())
	case ptyworker.MethodAttach:
		params, err := decodeParams[ptyworker.AttachParams](req)
		if err != nil {
			return c.fail(req.ID, ptyworker.ErrBadRequest, err.Error())
		}
		return c.attach(ctx, req.ID, id, params)
	case ptyworker.MethodDetach:
		c.detach()
		return c.reply(req.ID, map[string]bool{"ok": true})
	case ptyworker.MethodWatch:
		if !c.reply(req.ID, map[string]bool{"ok": true}) {
			return false
		}
		c.server.watch(c, id)
		return true
	case ptyworker.MethodInput:
		params, err := decodeParams[ptyworker.InputParams](req)
		if err != nil {
			return c.fail(req.ID, ptyworker.ErrBadRequest, err.Error())
		}
		data, err := base64.StdEncoding.DecodeString(params.Data)
		if err != nil {
			return c.fail(req.ID, ptyworker.ErrBadRequest, err.Error())
		}
		if err := c.server.input(ctx, id, data, time.Duration(params.PlaceWithinMs)*time.Millisecond); err != nil {
			return c.failWith(req.ID, err)
		}
		return c.reply(req.ID, map[string]bool{"ok": true})
	case ptyworker.MethodResize:
		params, err := decodeParams[ptyworker.ResizeParams](req)
		if err != nil {
			return c.fail(req.ID, ptyworker.ErrBadRequest, err.Error())
		}
		changed, err := c.server.resize(ctx, id, params)
		if err != nil {
			return c.failWith(req.ID, err)
		}
		return c.reply(req.ID, ptyworker.ResizeResult{OK: true, Changed: &changed, StreamOrdered: new(bool)})
	case ptyworker.MethodSetTheme:
		if _, err := c.server.info(ctx, id); err != nil {
			return c.failWith(req.ID, err)
		}
		return c.reply(req.ID, map[string]bool{"ok": true})
	case ptyworker.MethodSignal:
		params, err := decodeParams[ptyworker.SignalParams](req)
		if err != nil {
			return c.fail(req.ID, ptyworker.ErrBadRequest, err.Error())
		}
		if err := c.server.signal(ctx, id, params.Signal); err != nil {
			return c.failWith(req.ID, err)
		}
		return c.reply(req.ID, map[string]bool{"ok": true})
	case ptyworker.MethodRemove:
		if err := c.server.remove(ctx, id); err != nil {
			return c.failWith(req.ID, err)
		}
		return c.reply(req.ID, map[string]bool{"ok": true})
	case ptyworker.MethodKittyImage:
		return c.fail(req.ID, ptyworker.ErrImageNotFound, "fake terminals draw no images")
	default:
		return c.fail(req.ID, ptyworker.ErrBadRequest, "the fake PTY host does not answer "+req.Method)
	}
}

func (c *hostConn) hello(req ptyworker.RequestEnvelope) bool {
	params, err := decodeParams[ptyworker.HelloParams](req)
	if err != nil {
		return c.fail(req.ID, ptyworker.ErrBadRequest, err.Error())
	}
	if params.RPCMajor != ptyworker.RPCMajor {
		return c.fail(req.ID, ptyworker.ErrUnsupportedVersion, fmt.Sprintf("rpc %d.%d", params.RPCMajor, params.RPCMinor))
	}
	if params.DaemonInstanceID != c.host.DaemonInstanceID || params.ControlToken != c.host.ControlToken {
		c.fail(req.ID, ptyworker.ErrUnauthorized, "control token mismatch")
		return false
	}
	if params.SessionID != "" && !c.server.hosts(c.host, harness.TerminalID(params.SessionID)) {
		c.fail(req.ID, ptyworker.ErrSessionNotFound, "session not found")
		return false
	}
	c.selected = harness.TerminalID(params.SessionID)
	return c.reply(req.ID, ptyworker.HelloResult{
		WorkerVersion: "fake", RPCMajor: ptyworker.RPCMajor, RPCMinor: ptyworker.RPCMinor,
		DaemonInstanceID: params.DaemonInstanceID, SessionID: params.SessionID, SnapshotFormat: buildinfo.SnapshotFormat,
	})
}

func applyingEvent(daemonPID int, event, sessionID string) string {
	return fmt.Sprintf("daemon %d applying %s of terminal %s", daemonPID, event, sessionID)
}

// sendEvent sends evt and, on the connection the daemon watches every terminal on, holds the clock until the daemon's
// receipt says it applied evt or the connection closes.
func (c *hostConn) sendEvent(evt ptyworker.EventEnvelope) {
	c.heldMu.Lock()
	if c.ended {
		c.heldMu.Unlock()
		return
	}
	release := func() {}
	if c.watchTag != "" && c.server.clock != nil {
		release = c.server.clock.HoldUntilReceipt(applyingEvent(c.daemonPID, evt.Event, evt.SessionID), c.daemonPID, c.watchTag)
		c.held = append(c.held, release)
	}
	c.heldMu.Unlock()
	if !c.send(evt) {
		release()
	}
}

func (c *hostConn) closed() {
	c.heldMu.Lock()
	c.ended = true
	held := c.held
	c.held = nil
	c.heldMu.Unlock()
	releaseEach(held)
	c.detach()
	c.server.unwatch(c)
	for _, id := range c.pending {
		c.server.abandon(id)
	}
}

func (c *hostConn) stalledHealth(ctx context.Context, reqID string, id harness.TerminalID) bool {
	alive, err := c.server.terms.SessionLikelyAlive(ctx, id)
	switch {
	case err != nil:
		return c.fail(reqID, ptyworker.ErrIO, err.Error())
	case !alive:
		return c.fail(reqID, ptyworker.ErrSessionNotFound, "session not found")
	default:
		return c.reply(reqID, map[string]bool{"ok": true, "running": true})
	}
}

func (c *hostConn) snapshot(ctx context.Context, reqID string, id harness.TerminalID) bool {
	if probe := c.server.probeOf(id); probe != nil {
		return c.reply(reqID, ptyworker.ScreenSnapshotResult{Cols: probe.cols, Rows: probe.rows, Running: true})
	}
	screen, err := c.server.terms.ScreenSnapshot(ctx, id)
	if err != nil {
		return c.failWith(reqID, err)
	}
	result := ptyworker.ScreenSnapshotResult{Cols: screen.Cols, Rows: screen.Rows, Running: screen.Running}
	if screen.Screen != nil {
		text := screen.Screen.Text
		result.ScreenSnapshot, result.ScreenText = []byte(text), &text
		result.ScreenCols, result.ScreenRows = screen.Screen.Cols, screen.Screen.Rows
	}
	return c.reply(reqID, result)
}

func (c *hostConn) attach(ctx context.Context, reqID string, id harness.TerminalID, params ptyworker.AttachParams) bool {
	c.detach()
	var (
		info   ptybackend.AttachInfo
		stream ptybackend.Stream
		err    error
	)
	if probe := c.server.probeOf(id); probe != nil {
		info, stream = probe.attach()
	} else {
		info, stream, err = c.server.terms.Attach(ctx, id, params.SubscriberID)
	}
	if err != nil {
		return c.failWith(reqID, err)
	}
	c.stream = stream
	if !c.reply(reqID, ptyworker.AttachResult{Cols: info.Cols, Rows: info.Rows, Running: info.Running}) {
		return false
	}
	go c.relayOutput(id, stream)
	return true
}

func (c *hostConn) relayOutput(id harness.TerminalID, stream ptybackend.Stream) {
	for event := range stream.Events() {
		if event.Kind != ptybackend.OutputEventKindOutput {
			continue
		}
		seq := event.Seq
		if !c.send(ptyworker.EventEnvelope{Type: "evt", Event: ptyworker.EventOutput, SessionID: string(id), Seq: &seq, Data: event.Data}) {
			return
		}
	}
	c.writeMu.Lock()
	ended := c.stream == stream
	c.writeMu.Unlock()
	if ended {
		_ = c.conn.Close()
	}
}

func (c *hostConn) detach() {
	c.writeMu.Lock()
	stream := c.stream
	c.stream = nil
	c.writeMu.Unlock()
	if stream != nil {
		_ = stream.Close()
	}
}

func (s *terminalsHost) hosts(host fakeptyhost.Host, id harness.TerminalID) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	hosted := s.sessions[id]
	return hosted != nil && hosted.host.SocketPath == host.SocketPath
}

func (s *terminalsHost) sessionIDs(host fakeptyhost.Host) []string {
	s.mu.Lock()
	defer s.mu.Unlock()
	ids := []string{}
	for id, hosted := range s.sessions {
		if hosted.host.SocketPath == host.SocketPath {
			ids = append(ids, string(id))
		}
	}
	slices.Sort(ids)
	return ids
}

func (s *terminalsHost) spawn(ctx context.Context, host fakeptyhost.Host, params ptyhost.SpawnParams) error {
	id := harness.TerminalID(params.SessionID)
	hosted := &hostedTerminal{host: host, params: params}
	if params.Agent == "probe" && slices.Contains(firstAttempt(params).Args, ptyhost.ProbeChildFlag) {
		hosted.probe = &probeChild{cols: params.Cols, rows: params.Rows}
	}
	s.mu.Lock()
	previous := s.sessions[id]
	s.sessions[id] = hosted
	s.mu.Unlock()
	if previous != nil && previous.host != host && syscall.Kill(previous.host.PID, 0) != nil {
		s.terms.lose(id)
	}
	if hosted.probe != nil {
		return nil
	}
	if err := s.terms.Spawn(ctx, spawnOptionsOf(params)); err != nil {
		s.mu.Lock()
		delete(s.sessions, id)
		s.mu.Unlock()
		return err
	}
	return nil
}

func firstAttempt(params ptyhost.SpawnParams) launchcontract.PreparedLaunchAttempt {
	if len(params.Attempts) == 0 {
		return launchcontract.PreparedLaunchAttempt{}
	}
	return params.Attempts[0]
}

func spawnOptionsOf(params ptyhost.SpawnParams) ptybackend.SpawnOptions {
	attempt := firstAttempt(params)
	return ptybackend.SpawnOptions{
		ID: harness.TerminalID(params.SessionID), CWD: params.CWD, Agent: params.Agent, Label: params.Label,
		Cols: params.Cols, Rows: params.Rows, LifecycleID: params.LifecycleID, TitleSignals: harness.TitleKind(params.TitleSignals),
		YoloMode: params.YoloMode, ApprovalRoute: params.ApprovalRoute, Executable: params.Executable,
		ClaudeExecutable: params.ClaudeExecutable, CodexExecutable: params.CodexExecutable, Model: params.Model,
		Effort: params.Effort, UnattendedLaunch: params.UnattendedLaunch,
		Theme:     pty.TerminalTheme{Foreground: params.Theme.Foreground, Background: params.Theme.Background, Cursor: params.Theme.Cursor, ANSIPalette: params.Theme.ANSIPalette},
		AgentArgv: agentArgvOf(attempt.Args), AgentEnv: attempt.Env,
	}
}

func agentArgvOf(args []string) []string {
	for i := 3; i < len(args); i++ {
		if args[i] == "attn-agent" && args[i-3] == "/bin/sh" && args[i-2] == "-c" {
			return slices.Clone(args[i+1:])
		}
	}
	return slices.Clone(args)
}

func (s *terminalsHost) commit(id harness.TerminalID) error {
	s.mu.Lock()
	hosted := s.sessions[id]
	if hosted == nil {
		s.mu.Unlock()
		return fmt.Errorf("%w: %s", pty.ErrSessionNotFound, id)
	}
	if hosted.committed {
		s.mu.Unlock()
		return nil
	}
	hosted.committed = true
	host, params := hosted.host, hosted.params
	s.mu.Unlock()
	if hosted.probe == nil {
		if err := writeSessionRegistry(host, params); err != nil {
			return err
		}
	}
	s.publishLifecycle(id)
	return nil
}

func writeSessionRegistry(host fakeptyhost.Host, params ptyhost.SpawnParams) error {
	entry := ptyworker.NewRegistryEntry(host.DaemonInstanceID, params.SessionID, host.PID, 0, host.SocketPath, params.Agent, params.CWD, host.ControlToken)
	entry.LaunchParamsRecorded = true
	entry.YoloMode, entry.ApprovalRoute, entry.Executable = params.YoloMode, params.ApprovalRoute, params.Executable
	entry.ClaudeExecutable, entry.CodexExecutable = params.ClaudeExecutable, params.CodexExecutable
	entry.Model, entry.Effort, entry.UnattendedLaunch = params.Model, params.Effort, params.UnattendedLaunch
	return ptyworker.WriteRegistryAtomic(filepath.Join(host.RegistryDir, params.SessionID+".json"), entry)
}

func (s *terminalsHost) abandon(id harness.TerminalID) {
	s.mu.Lock()
	hosted := s.sessions[id]
	if hosted == nil || hosted.committed {
		s.mu.Unlock()
		return
	}
	delete(s.sessions, id)
	s.mu.Unlock()
	if hosted.probe == nil {
		_ = s.terms.Remove(context.Background(), id)
	}
}

func (s *terminalsHost) probeOf(id harness.TerminalID) *probeChild {
	s.mu.Lock()
	defer s.mu.Unlock()
	if hosted := s.sessions[id]; hosted != nil {
		return hosted.probe
	}
	return nil
}

func (s *terminalsHost) info(ctx context.Context, id harness.TerminalID) (ptyworker.InfoResult, error) {
	s.mu.Lock()
	hosted := s.sessions[id]
	s.mu.Unlock()
	if hosted == nil {
		return ptyworker.InfoResult{}, fmt.Errorf("%w: %s", pty.ErrSessionNotFound, id)
	}
	if probe := hosted.probe; probe != nil {
		return ptyworker.InfoResult{Running: true, Agent: hosted.params.Agent, Cols: probe.cols, Rows: probe.rows, WorkerPID: hosted.host.PID}, nil
	}
	if s.terms.stalled(id) {
		return ptyworker.InfoResult{}, fmt.Errorf("terminal %s is temporarily unavailable", id)
	}
	info, err := s.terms.SessionInfo(ctx, id)
	if err != nil {
		return ptyworker.InfoResult{}, err
	}
	result := ptyworker.InfoResult{
		Running: info.Running, Agent: info.Agent, CWD: info.CWD, Cols: info.Cols, Rows: info.Rows, WorkerPID: hosted.host.PID,
	}
	if info.HasLastSignal {
		result.State, result.LastSignalClaim = info.LastSignal.Claim, info.LastSignal.Claim
		result.LastSignalSource, result.LastSignalDetail = string(info.LastSignal.Source), info.LastSignal.Detail
		result.LastSignalAt = info.LastSignal.At.UTC().Format(time.RFC3339Nano)
	}
	s.mu.Lock()
	if exit := hosted.exit; exit != nil {
		code := exit.ExitCode
		result.ExitCode = &code
		if exit.Signal != "" {
			signal := exit.Signal
			result.ExitSignal = &signal
		}
	}
	s.mu.Unlock()
	return result, nil
}

func (s *terminalsHost) input(ctx context.Context, id harness.TerminalID, data []byte, within time.Duration) error {
	if probe := s.probeOf(id); probe != nil {
		probe.input(data)
		return nil
	}
	if within > 0 {
		return s.terms.PlaceInput(ctx, id, data, within)
	}
	return s.terms.Input(ctx, id, data)
}

func (s *terminalsHost) resize(ctx context.Context, id harness.TerminalID, params ptyworker.ResizeParams) (bool, error) {
	if probe := s.probeOf(id); probe != nil {
		return probe.resize(params.Cols, params.Rows), nil
	}
	result, err := s.terms.Resize(ctx, id, params.Cols, params.Rows, params.XPixel, params.YPixel)
	return result.Changed, err
}

func (s *terminalsHost) signal(ctx context.Context, id harness.TerminalID, name string) error {
	if s.probeOf(id) != nil {
		return nil
	}
	signals := map[string]syscall.Signal{"SIGINT": syscall.SIGINT, "SIGHUP": syscall.SIGHUP, "SIGKILL": syscall.SIGKILL, "SIGTERM": syscall.SIGTERM}
	sig, ok := signals[name]
	if !ok {
		return fmt.Errorf("unknown signal %q", name)
	}
	if info, err := s.terms.SessionInfo(ctx, id); err == nil && !info.Running {
		return nil
	}
	return s.terms.Kill(ctx, id, sig)
}

func (s *terminalsHost) remove(ctx context.Context, id harness.TerminalID) error {
	s.mu.Lock()
	hosted := s.sessions[id]
	s.mu.Unlock()
	if hosted == nil {
		return fmt.Errorf("%w: %s", pty.ErrSessionNotFound, id)
	}
	if hosted.probe == nil {
		if err := s.terms.Remove(ctx, id); err != nil {
			return err
		}
		_ = os.Remove(filepath.Join(hosted.host.RegistryDir, string(id)+".json"))
	}
	s.mu.Lock()
	if s.sessions[id] == hosted {
		delete(s.sessions, id)
	}
	unwatched := hosted.unwatched
	hosted.unwatched = nil
	s.mu.Unlock()
	releaseEach(unwatched)
	return nil
}

func (s *terminalsHost) removeAll(ctx context.Context, host fakeptyhost.Host) {
	for _, id := range s.sessionIDs(host) {
		_ = s.remove(ctx, harness.TerminalID(id))
	}
}

func (s *terminalsHost) end(host fakeptyhost.Host) {
	s.mu.Lock()
	lifeline := s.lifelines[host.SocketPath]
	delete(s.lifelines, host.SocketPath)
	var conns []net.Conn
	for conn, socket := range s.conns {
		if socket == host.SocketPath && conn != lifeline {
			conns = append(conns, conn)
		}
	}
	s.mu.Unlock()
	for _, conn := range conns {
		_ = conn.Close()
	}
	if lifeline != nil {
		endLifeline(lifeline)
	}
}

func (s *terminalsHost) exited(info ptybackend.ExitInfo) {
	s.mu.Lock()
	hosted := s.sessions[info.ID]
	if hosted != nil && hosted.params.LifecycleID == info.LifecycleID {
		hosted.exit = &info
	}
	s.mu.Unlock()
	if hosted != nil {
		s.publish(info.ID, s.exitEvent(info))
	}
}

func (s *terminalsHost) observed(id harness.TerminalID, obs pty.Observation) {
	s.publish(id, s.stateEvent(id, obs))
}

func (s *terminalsHost) exitEvent(info ptybackend.ExitInfo) ptyworker.EventEnvelope {
	code := info.ExitCode
	evt := ptyworker.EventEnvelope{Type: "evt", Event: ptyworker.EventExit, SessionID: string(info.ID), ExitCode: &code}
	if info.Signal != "" {
		signal := info.Signal
		evt.ExitSignal = &signal
	}
	s.terms.nameRun(&evt, info.LifecycleID)
	return evt
}

func (s *terminalsHost) stateEvent(id harness.TerminalID, obs pty.Observation) ptyworker.EventEnvelope {
	claim, source, detail, at := obs.Claim, string(obs.Source), obs.Detail, obs.At.UTC().Format(time.RFC3339Nano)
	evt := ptyworker.EventEnvelope{Type: "evt", Event: ptyworker.EventStateChanged, SessionID: string(id), State: &claim, StateSource: &source, StateDetail: &detail, StateObservedAt: &at}
	run, _ := s.terms.RuntimeLifecycle(id)
	s.terms.nameRun(&evt, run)
	return evt
}

func (s *terminalsHost) lifecycleEvents(id harness.TerminalID) []ptyworker.EventEnvelope {
	var events []ptyworker.EventEnvelope
	if info, err := s.terms.SessionInfo(context.Background(), id); err == nil && info.HasLastSignal {
		events = append(events, s.stateEvent(id, info.LastSignal))
	}
	s.mu.Lock()
	if hosted := s.sessions[id]; hosted != nil && hosted.exit != nil {
		events = append(events, s.exitEvent(*hosted.exit))
	}
	s.mu.Unlock()
	return events
}

func (s *terminalsHost) publishLifecycle(id harness.TerminalID) {
	for _, evt := range s.lifecycleEvents(id) {
		s.publish(id, evt)
	}
}

func (s *terminalsHost) publish(id harness.TerminalID, evt ptyworker.EventEnvelope) {
	s.mu.Lock()
	hosted := s.sessions[id]
	if hosted == nil || !hosted.committed {
		s.mu.Unlock()
		return
	}
	var watchers []*hostConn
	for _, watcher := range s.watchers {
		if watcher.host.SocketPath == hosted.host.SocketPath {
			watchers = append(watchers, watcher)
		}
	}
	if len(watchers) == 0 {
		name := fmt.Sprintf("%s of terminal %s, whose host the daemon does not watch yet", evt.Event, id)
		hosted.unwatched = append(hosted.unwatched, holdOn(s.clock, name))
	}
	watchers = append(watchers, hosted.watchers...)
	s.mu.Unlock()
	for _, watcher := range watchers {
		watcher.sendEvent(evt)
	}
}

func (s *terminalsHost) watchAll(c *hostConn, tag string) {
	c.heldMu.Lock()
	c.watchTag = tag
	c.heldMu.Unlock()
	s.mu.Lock()
	unwatched := s.takeUnwatchedLocked(c.host)
	s.mu.Unlock()
	for {
		for _, id := range s.sessionIDs(c.host) {
			for _, evt := range s.lifecycleEvents(harness.TerminalID(id)) {
				c.sendEvent(evt)
			}
		}
		releaseEach(unwatched)
		s.mu.Lock()
		unwatched = s.takeUnwatchedLocked(c.host)
		if len(unwatched) == 0 {
			s.watchers = append(s.watchers, c)
			s.mu.Unlock()
			return
		}
		s.mu.Unlock()
	}
}

// takeUnwatchedLocked takes the holds on what host's terminals reported while no daemon watched it, which the next
// watch replays.
func (s *terminalsHost) takeUnwatchedLocked(host fakeptyhost.Host) []func() {
	var taken []func()
	for _, hosted := range s.sessions {
		if hosted.host.SocketPath == host.SocketPath {
			taken = append(taken, hosted.unwatched...)
			hosted.unwatched = nil
		}
	}
	return taken
}

func releaseEach(releases []func()) {
	for _, release := range releases {
		release()
	}
}

func (s *terminalsHost) watch(c *hostConn, id harness.TerminalID) {
	for _, evt := range s.lifecycleEvents(id) {
		c.send(evt)
	}
	s.mu.Lock()
	if hosted := s.sessions[id]; hosted != nil {
		hosted.watchers = append(hosted.watchers, c)
	}
	s.mu.Unlock()
}

func (s *terminalsHost) unwatch(c *hostConn) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.watchers = slices.DeleteFunc(s.watchers, func(w *hostConn) bool { return w == c })
	for _, hosted := range s.sessions {
		hosted.watchers = slices.DeleteFunc(hosted.watchers, func(w *hostConn) bool { return w == c })
	}
}

type probeChild struct {
	mu     sync.Mutex
	cols   uint16
	rows   uint16
	line   []byte
	stream *terminalStreamOf
}

type terminalStreamOf struct {
	events chan ptybackend.OutputEvent
	once   sync.Once
}

func (s *terminalStreamOf) Events() <-chan ptybackend.OutputEvent { return s.events }

func (s *terminalStreamOf) Close() error {
	s.once.Do(func() { close(s.events) })
	return nil
}

func (p *probeChild) attach() (ptybackend.AttachInfo, ptybackend.Stream) {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.stream = &terminalStreamOf{events: make(chan ptybackend.OutputEvent, 16)}
	return ptybackend.AttachInfo{Cols: p.cols, Rows: p.rows, Running: true}, p.stream
}

func (p *probeChild) resize(cols, rows uint16) bool {
	p.mu.Lock()
	defer p.mu.Unlock()
	changed := p.cols != cols || p.rows != rows
	p.cols, p.rows = cols, rows
	return changed
}

func (p *probeChild) input(data []byte) {
	p.mu.Lock()
	defer p.mu.Unlock()
	for _, b := range data {
		if b != '\r' {
			p.line = append(p.line, b)
			continue
		}
		answer := fmt.Sprintf("ATTN-PROBE %s %dx%d\r\n", p.line, p.cols, p.rows)
		p.line = nil
		if p.stream != nil {
			select {
			case p.stream.events <- ptybackend.OutputEvent{Kind: ptybackend.OutputEventKindOutput, Data: []byte(answer)}:
			default:
			}
		}
	}
}
