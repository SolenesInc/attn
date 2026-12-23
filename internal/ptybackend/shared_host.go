package ptybackend

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/ptyworker"
	"github.com/victorarias/attn/internal/stepclock"
)

type hostIncarnation struct {
	socketPath   string
	controlToken string
}

func incarnationOf(session *workerSession) hostIncarnation {
	return hostIncarnation{socketPath: filepath.Clean(session.SocketPath), controlToken: session.ControlToken}
}

func incarnationOfHost(host ptyhost.HostRegistry) hostIncarnation {
	return hostIncarnation{socketPath: filepath.Clean(host.SocketPath), controlToken: host.ControlToken}
}

func (inc hostIncarnation) endpoint() *workerSession {
	return &workerSession{SocketPath: inc.socketPath, ControlToken: inc.controlToken}
}

type sharedHostControl struct {
	mu          sync.Mutex
	incarnation hostIncarnation
	retired     bool
	conn        net.Conn
	enc         *json.Encoder
	dec         *json.Decoder
}

type sharedHostMonitor struct {
	incarnation hostIncarnation
	stop        chan struct{}
	done        chan struct{}
	stopOnce    sync.Once
	stopping    bool
}

func (b *WorkerBackend) callResultOneShot(ctx context.Context, session *workerSession, method string, params, result any) error {
	conn, err := b.openSharedCall(ctx, session, method, params, result)
	if err != nil {
		return err
	}
	_ = conn.Close()
	return nil
}

func (b *WorkerBackend) openSharedCall(ctx context.Context, session *workerSession, method string, params, result any) (net.Conn, error) {
	rpcCtx, cancel := withDefaultRPCTimeout(ctx)
	defer cancel()
	conn, enc, dec, err := b.connectAuthed(rpcCtx, session)
	if err != nil {
		return nil, err
	}
	if err := b.completeSharedCall(rpcCtx, conn, enc, dec, session, method, params, result); err != nil {
		_ = conn.Close()
		return nil, err
	}
	return conn, nil
}

func (b *WorkerBackend) completeSharedCall(ctx context.Context, conn net.Conn, enc *json.Encoder, dec *json.Decoder, session *workerSession, method string, params, result any) error {
	if err := applyConnDeadline(conn, ctx); err != nil {
		return err
	}
	reqID := b.nextReqID(method)
	if err := writeRequest(enc, reqID, method, params); err != nil {
		return err
	}
	res, err := readMatchingResponse(dec, reqID)
	if err != nil {
		return err
	}
	if !res.OK {
		return b.rpcError(session.SessionID, res.Error)
	}
	if result != nil {
		if err := json.Unmarshal(res.Result, result); err != nil {
			return fmt.Errorf("decode shared PTY host %s result: %w", method, err)
		}
	}
	return conn.SetDeadline(time.Time{})
}

func (b *WorkerBackend) callResultSharedPersistent(ctx context.Context, session *workerSession, method string, params, result any) (bool, error) {
	rpcCtx, cancel := withDefaultRPCTimeout(ctx)
	defer cancel()
	control := b.lockSharedControl(incarnationOf(session))
	defer control.mu.Unlock()

	if err := b.ensureSharedControlLocked(rpcCtx, control); err != nil {
		return false, err
	}
	delivered, err := b.callResultOnSharedControlLocked(rpcCtx, control, session.SessionID, method, params, result)
	if err == nil || delivered || !isRetryablePersistentConnError(err) || rpcCtx.Err() != nil {
		return false, err
	}
	if err := b.ensureSharedControlLocked(rpcCtx, control); err != nil {
		return true, err
	}
	_, err = b.callResultOnSharedControlLocked(rpcCtx, control, session.SessionID, method, params, result)
	return true, err
}

func (b *WorkerBackend) lockSharedControl(inc hostIncarnation) *sharedHostControl {
	for {
		b.sharedControlMu.Lock()
		control := b.sharedControls[inc]
		if control == nil {
			control = &sharedHostControl{incarnation: inc}
			b.sharedControls[inc] = control
		}
		b.sharedControlMu.Unlock()
		control.mu.Lock()
		if !control.retired {
			return control
		}
		control.mu.Unlock()
	}
}

func (b *WorkerBackend) ensureSharedControlLocked(ctx context.Context, control *sharedHostControl) error {
	if control.conn != nil && control.enc != nil && control.dec != nil {
		return nil
	}
	conn, enc, dec, err := b.connectAuthed(ctx, control.incarnation.endpoint())
	if err != nil {
		return err
	}
	if err := conn.SetDeadline(time.Time{}); err != nil {
		_ = conn.Close()
		return err
	}
	control.conn, control.enc, control.dec = conn, enc, dec
	return nil
}

func (b *WorkerBackend) callResultOnSharedControlLocked(ctx context.Context, control *sharedHostControl, sessionID, method string, params, result any) (delivered bool, err error) {
	if control.conn == nil || control.enc == nil || control.dec == nil {
		return false, errors.New("shared PTY host control connection is not initialized")
	}
	conn := control.conn
	if err := applyConnDeadline(conn, ctx); err != nil {
		b.closeSharedControlLocked(control)
		return false, err
	}
	defer func() { _ = conn.SetDeadline(time.Time{}) }()

	reqID := b.nextReqID(method)
	if err := writeRequestForSession(control.enc, reqID, method, sessionID, params); err != nil {
		b.closeSharedControlLocked(control)
		return false, err
	}
	res, err := readMatchingResponse(control.dec, reqID)
	if err != nil {
		b.closeSharedControlLocked(control)
		return true, err
	}
	if !res.OK {
		return true, b.rpcError(sessionID, res.Error)
	}
	if result != nil {
		if err := json.Unmarshal(res.Result, result); err != nil {
			return true, fmt.Errorf("decode shared PTY host %s result: %w", method, err)
		}
	}
	return true, nil
}

func (b *WorkerBackend) closeSharedControlLocked(control *sharedHostControl) {
	if control.conn != nil {
		_ = control.conn.Close()
	}
	control.conn, control.enc, control.dec = nil, nil, nil
}

func (b *WorkerBackend) closeSharedControls() {
	b.sharedControlMu.Lock()
	controls := make([]*sharedHostControl, 0, len(b.sharedControls))
	for _, control := range b.sharedControls {
		controls = append(controls, control)
	}
	b.sharedControls = make(map[hostIncarnation]*sharedHostControl)
	b.sharedControlMu.Unlock()
	for _, control := range controls {
		control.mu.Lock()
		control.retired = true
		b.closeSharedControlLocked(control)
		control.mu.Unlock()
	}
}

func (b *WorkerBackend) closeSharedControl(inc hostIncarnation) {
	b.sharedControlMu.Lock()
	control := b.sharedControls[inc]
	delete(b.sharedControls, inc)
	b.sharedControlMu.Unlock()
	if control == nil {
		return
	}
	control.mu.Lock()
	control.retired = true
	b.closeSharedControlLocked(control)
	control.mu.Unlock()
}

func (b *WorkerBackend) releaseSharedIncarnationIfUnused(inc hostIncarnation) {
	if len(b.sharedHostSessions(inc)) > 0 {
		return
	}
	b.closeSharedControl(inc)
	b.sharedMonitorMu.Lock()
	monitor := b.sharedMonitors[inc]
	released := monitor != nil && b.dropSharedHostMonitorIfUnusedLocked(monitor)
	b.sharedMonitorMu.Unlock()
	if released {
		monitor.stopOnce.Do(func() { close(monitor.stop) })
	}
}

func (b *WorkerBackend) startSharedHostMonitor(session *workerSession) {
	inc := incarnationOf(session)
	b.sharedMonitorMu.Lock()
	if b.sharedStopping {
		b.sharedMonitorMu.Unlock()
		return
	}
	monitor := b.sharedMonitors[inc]
	if monitor != nil {
		if monitor.stopping {
			b.sharedMonitorMu.Unlock()
			return
		}
		b.sharedMonitorMu.Unlock()
		go b.syncSharedSessionLifecycle(session)
		return
	}
	monitor = &sharedHostMonitor{
		incarnation: inc,
		stop:        make(chan struct{}),
		done:        make(chan struct{}),
	}
	b.sharedMonitors[inc] = monitor
	b.sharedMonitorMu.Unlock()
	go b.serveSharedHostMonitor(monitor)
}

func (b *WorkerBackend) serveSharedHostMonitor(monitor *sharedHostMonitor) {
	defer func() {
		b.sharedMonitorMu.Lock()
		if b.sharedMonitors[monitor.incarnation] == monitor {
			delete(b.sharedMonitors, monitor.incarnation)
		}
		b.sharedMonitorMu.Unlock()
		close(monitor.done)
	}()

	var unreachableAt time.Time
	for {
		select {
		case <-monitor.stop:
			return
		default:
		}

		err := b.runSharedHostMonitor(monitor)
		if err == nil {
			return
		}
		select {
		case <-monitor.stop:
			return
		default:
		}

		if b.dropSharedHostMonitorIfUnused(monitor) {
			return
		}
		sessions := b.sharedHostSessions(monitor.incarnation)
		b.cfg.Logf("shared PTY host lifecycle stream disconnected at %s: %v", monitor.incarnation.socketPath, err)
		alive, probeErr := b.sharedHostLikelyAlive(monitor, sessions)
		if !alive {
			b.notifySharedHostLost(monitor.incarnation)
			return
		}
		if probeErr == nil {
			unreachableAt = time.Time{}
		} else if unreachableAt.IsZero() {
			unreachableAt = time.Now()
		} else if time.Since(unreachableAt) >= pollerUnreachableAfter {
			b.cfg.Logf("shared PTY host remained unreachable at %s: %v", monitor.incarnation.socketPath, probeErr)
			b.notifySharedHostLost(monitor.incarnation)
			return
		}

		timer := time.NewTimer(monitorRetryInterval)
		select {
		case <-monitor.stop:
			timer.Stop()
			return
		case <-timer.C:
		}
	}
}

func (b *WorkerBackend) runSharedHostMonitor(monitor *sharedHostMonitor) error {
	callCtx, cancel := withDefaultRPCTimeout(context.Background())
	conn, enc, dec, err := b.connectAuthed(callCtx, monitor.incarnation.endpoint())
	cancel()
	if err != nil {
		return err
	}
	defer conn.Close()

	stopDone := make(chan struct{})
	go func() {
		select {
		case <-monitor.stop:
			_ = conn.Close()
		case <-stopDone:
		}
	}()
	defer close(stopDone)

	pausepoint.At(pausepoint.PtyHostWatchAll)
	watchReqID := b.nextReqID("watch-all")
	if err := writeRequest(enc, watchReqID, ptyhost.MethodWatchAll, map[string]any{}); err != nil {
		return err
	}

	timedOut := make(chan struct{})
	handshakeTimer := time.AfterFunc(watchResponseTimeout, func() {
		close(timedOut)
		_ = conn.Close()
	})
	defer handshakeTimer.Stop()

	for {
		frameType, res, _, err := readFrame(dec)
		if err != nil {
			select {
			case <-monitor.stop:
				return nil
			default:
			}
			select {
			case <-timedOut:
				return fmt.Errorf("watch_all handshake timed out after %s", watchResponseTimeout)
			default:
				return err
			}
		}
		if frameType != "res" || res.ID != watchReqID {
			continue
		}
		if !res.OK {
			return b.rpcError("", res.Error)
		}
		handshakeTimer.Stop()
		break
	}

	for {
		frameType, _, evt, err := readFrame(dec)
		if err != nil {
			select {
			case <-monitor.stop:
				return nil
			default:
				return err
			}
		}
		if frameType == "evt" {
			b.handleSharedLifecycleEvent(monitor.incarnation, evt)
			stepclock.Receipt(watchReqID)
		}
	}
}

func (b *WorkerBackend) closeSharedMonitors() {
	b.sharedMonitorMu.Lock()
	b.sharedStopping = true
	monitors := make([]*sharedHostMonitor, 0, len(b.sharedMonitors))
	for _, monitor := range b.sharedMonitors {
		monitor.stopping = true
		monitors = append(monitors, monitor)
	}
	b.sharedMonitors = make(map[hostIncarnation]*sharedHostMonitor)
	b.sharedMonitorMu.Unlock()
	for _, monitor := range monitors {
		monitor.stopOnce.Do(func() { close(monitor.stop) })
		<-monitor.done
	}
}

func (b *WorkerBackend) dropSharedHostMonitorIfUnused(monitor *sharedHostMonitor) bool {
	b.sharedMonitorMu.Lock()
	defer b.sharedMonitorMu.Unlock()
	return b.dropSharedHostMonitorIfUnusedLocked(monitor)
}

func (b *WorkerBackend) dropSharedHostMonitorIfUnusedLocked(monitor *sharedHostMonitor) bool {
	if b.sharedStopping || monitor.stopping || b.sharedMonitors[monitor.incarnation] != monitor {
		return true
	}
	if len(b.sharedHostSessions(monitor.incarnation)) > 0 {
		return false
	}
	monitor.stopping = true
	delete(b.sharedMonitors, monitor.incarnation)
	return true
}

func (b *WorkerBackend) sharedHostSessions(inc hostIncarnation) []*workerSession {
	b.mu.RLock()
	defer b.mu.RUnlock()
	sessions := make([]*workerSession, 0)
	for _, session := range b.sessions {
		if incarnationOf(session) == inc {
			sessions = append(sessions, session)
		}
	}
	return sessions
}

func (b *WorkerBackend) sharedHostLikelyAlive(monitor *sharedHostMonitor, sessions []*workerSession) (bool, error) {
	for _, session := range sessions {
		if session.WorkerPID > 0 && !pidAlive(session.WorkerPID) {
			return false, nil
		}
	}
	if _, err := os.Stat(monitor.incarnation.socketPath); err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return false, nil
		}
		return true, err
	}
	ctx, cancel := context.WithTimeout(context.Background(), livenessRPCTimeout)
	defer cancel()
	return true, b.probeSharedHost(ctx, monitor.incarnation)
}

func (b *WorkerBackend) handleSharedLifecycleEvent(inc hostIncarnation, evt ptyworker.EventEnvelope) {
	if evt.SessionID == "" {
		return
	}
	b.mu.RLock()
	session := b.sessions[evt.SessionID]
	b.mu.RUnlock()
	if session == nil || incarnationOf(session) != inc || !b.eventOfRun(session, evt) {
		return
	}
	b.handleLifecycleEvent(session, evt)
}

func (b *WorkerBackend) eventOfRun(session *workerSession, evt ptyworker.EventEnvelope) bool {
	if evt.LifecycleID == "" && evt.Event == ptyworker.EventExit {
		return b.hostConfirmsExit(session)
	}
	return evt.LifecycleID == "" || session.LifecycleID == "" || evt.LifecycleID == session.LifecycleID
}

func (b *WorkerBackend) hostConfirmsExit(session *workerSession) bool {
	ctx, cancel := context.WithTimeout(context.Background(), livenessRPCTimeout)
	defer cancel()
	info, err := b.callInfo(ctx, session)
	if err != nil {
		return !errors.Is(err, pty.ErrSessionNotFound)
	}
	return !info.Running
}

func (b *WorkerBackend) syncSharedSessionLifecycle(session *workerSession) {
	ctx, cancel := context.WithTimeout(context.Background(), livenessRPCTimeout)
	info, err := b.callInfo(ctx, session)
	cancel()
	if err != nil {
		return
	}
	b.mu.RLock()
	current := b.sessions[session.SessionID]
	b.mu.RUnlock()
	if current != session {
		return
	}
	if state := info.State; state != "" {
		detail := info.LastSignalDetail
		source := info.LastSignalSource
		observedAt := info.LastSignalAt
		evt := ptyworker.EventEnvelope{
			Event:           ptyworker.EventStateChanged,
			SessionID:       session.SessionID,
			State:           &state,
			StateDetail:     &detail,
			StateSource:     &source,
			StateObservedAt: &observedAt,
		}
		b.handleLifecycleEvent(session, evt)
	}
	if !info.Running {
		exitCode := 0
		if info.ExitCode != nil {
			exitCode = *info.ExitCode
		}
		b.handleLifecycleEvent(session, ptyworker.EventEnvelope{
			Event:      ptyworker.EventExit,
			SessionID:  session.SessionID,
			ExitCode:   &exitCode,
			ExitSignal: info.ExitSignal,
		})
	}
}

func (b *WorkerBackend) notifySharedHostLost(inc hostIncarnation) {
	sessions := b.sharedHostSessions(inc)
	b.closeSharedControl(inc)
	for _, session := range sessions {
		b.notifySharedHostSessionLost(session)
	}
}

func (b *WorkerBackend) notifySharedHostSessionLost(session *workerSession) {
	session.mu.Lock()
	if session.evictionStarted {
		session.mu.Unlock()
		return
	}
	session.evictionStarted = true
	session.mu.Unlock()
	b.evictLostSession(session)
}

func (b *WorkerBackend) Spawn(ctx context.Context, opts SpawnOptions) error {
	if err := opts.Validate(); err != nil {
		return err
	}
	if err := validateSessionID(string(opts.ID)); err != nil {
		return err
	}
	if opts.Cols == 0 {
		opts.Cols = 80
	}
	if opts.Rows == 0 {
		opts.Rows = 24
	}
	if err := b.RequireLaunchableHost(ctx); err != nil {
		return err
	}

	prepared, err := pty.PrepareLaunch(opts.PTY(), b.cfg.Logf)
	if err != nil {
		return err
	}
	params := ptyhost.SpawnParams{
		SessionID:    string(opts.ID),
		Agent:        prepared.Agent,
		CWD:          opts.CWD,
		Label:        opts.Label,
		LifecycleID:  opts.LifecycleID,
		TitleSignals: string(opts.TitleSignals),
		Cols:         opts.Cols,
		Rows:         opts.Rows,
		Theme: ptyworker.SetThemeParams{
			Foreground:  opts.Theme.Foreground,
			Background:  opts.Theme.Background,
			Cursor:      opts.Theme.Cursor,
			ANSIPalette: opts.Theme.ANSIPalette,
		},
		Attempts:         prepared.Attempts,
		YoloMode:         opts.YoloMode,
		ApprovalRoute:    opts.ApprovalRoute,
		Executable:       opts.Executable,
		ClaudeExecutable: opts.ClaudeExecutable,
		CodexExecutable:  opts.CodexExecutable,
		Model:            opts.Model,
		Effort:           opts.Effort,
		UnattendedLaunch: opts.UnattendedLaunch,
	}
	result, err := b.spawnOnSharedHost(ctx, nil, params)
	if err != nil || result == nil {
		prepared.CleanupExcept(-1)
	} else {
		prepared.CleanupExcept(result.AttemptIndex)
	}
	return err
}

func (b *WorkerBackend) RequireLaunchableHost(ctx context.Context) error {
	if b.SharedArtifactReady() {
		return nil
	}
	if err := b.ValidateSharedCandidate(ctx, false); err != nil {
		return fmt.Errorf("%w: %w", ErrSharedHostUnavailable, err)
	}
	return nil
}

func (b *WorkerBackend) spawnOnSharedHost(ctx context.Context, artifact *ptyhost.Artifact, params ptyhost.SpawnParams) (*ptyhost.SpawnResult, error) {
	for attempt := 0; ; attempt++ {
		host, err := b.ensureSharedHost(ctx, artifact)
		if err != nil {
			return nil, err
		}
		session := &workerSession{
			SessionID:    params.SessionID,
			SocketPath:   host.SocketPath,
			RegistryPath: ptyhost.SessionRegistryPath(b.cfg.DataRoot, b.cfg.DaemonInstanceID, params.SessionID),
			ControlToken: host.ControlToken,
			WorkerPID:    host.HostPID,
			LifecycleID:  params.LifecycleID,
		}
		b.mu.Lock()
		if _, exists := b.sessions[params.SessionID]; exists {
			b.mu.Unlock()
			return nil, fmt.Errorf("session %s already exists", params.SessionID)
		}
		b.sessions[params.SessionID] = session
		b.mu.Unlock()

		result, err := b.spawnAndCommit(ctx, host, session, params)
		if err == nil {
			b.startSharedHostMonitor(session)
			b.cfg.Logf("shared PTY host spawn ready: session=%s host_pid=%d child_pid=%d", session.SessionID, session.WorkerPID, result.ChildPID)
			return result, nil
		}
		b.mu.Lock()
		delete(b.sessions, params.SessionID)
		b.mu.Unlock()
		b.releaseSharedIncarnationIfUnused(incarnationOf(session))
		if result != nil || attempt > 0 || !isRetiringSharedHost(err) {
			return result, err
		}
		b.cfg.Logf("shared PTY host %s retired before spawning %s; starting another", host.SocketPath, params.SessionID)
	}
}

func (b *WorkerBackend) spawnAndCommit(ctx context.Context, host ptyhost.HostRegistry, session *workerSession, params ptyhost.SpawnParams) (*ptyhost.SpawnResult, error) {
	inc := incarnationOfHost(host)
	var result ptyhost.SpawnResult
	owner, err := b.openSpawn(ctx, inc.endpoint(), params, &result)
	if err != nil {
		return nil, err
	}
	defer owner.Close()
	b.mu.Lock()
	session.WorkerPID, session.ChildPID = result.HostPID, result.ChildPID
	b.mu.Unlock()
	if err := b.commitSharedSession(ctx, inc, session.SessionID); err != nil {
		return &result, fmt.Errorf("commit shared PTY session: %w", err)
	}
	return &result, nil
}

func (b *WorkerBackend) openSpawn(ctx context.Context, host *workerSession, params ptyhost.SpawnParams, result *ptyhost.SpawnResult) (net.Conn, error) {
	connectCtx, cancel := withDefaultRPCTimeout(ctx)
	defer cancel()
	conn, enc, dec, err := b.connectAuthed(connectCtx, host)
	if err != nil {
		return nil, err
	}
	stopHangingUp := context.AfterFunc(ctx, func() { _ = conn.Close() })
	err = b.completeSharedCall(ctx, conn, enc, dec, host, ptyhost.MethodSpawn, params, result)
	if !stopHangingUp() {
		return nil, ctx.Err()
	}
	if err != nil {
		_ = conn.Close()
		return nil, err
	}
	return conn, nil
}

func (b *WorkerBackend) commitSharedSession(ctx context.Context, inc hostIncarnation, sessionID string) error {
	params := ptyhost.CommitParams{SessionID: sessionID}
	err := b.callSharedHost(ctx, inc, ptyhost.MethodCommit, params, nil)
	if err == nil || errors.Is(err, pty.ErrSessionNotFound) {
		return err
	}
	confirmCtx, cancel := context.WithTimeout(context.WithoutCancel(ctx), defaultRPCTimeout)
	defer cancel()
	return b.callSharedHost(confirmCtx, inc, ptyhost.MethodCommit, params, nil)
}

func isRetiringSharedHost(err error) bool {
	return errors.Is(err, errHostRetired) || errors.Is(err, syscall.ECONNREFUSED) || errors.Is(err, os.ErrNotExist) ||
		isRetryablePersistentConnError(err) || strings.Contains(err.Error(), "host is shutting down")
}

func (b *WorkerBackend) ensureSharedHost(ctx context.Context, artifact *ptyhost.Artifact) (ptyhost.HostRegistry, error) {
	b.hostMu.Lock()
	defer b.hostMu.Unlock()
	if artifact == nil {
		launch, err := b.launchArtifact()
		if err != nil {
			return ptyhost.HostRegistry{}, err
		}
		artifact = &launch
	}
	if host, ok := b.liveSharedHost(ctx, artifact.ID); ok {
		return host, nil
	}
	return b.startSharedHost(ctx, *artifact)
}

func (b *WorkerBackend) liveSharedHost(ctx context.Context, artifactID string) (ptyhost.HostRegistry, bool) {
	paths, _ := filepath.Glob(filepath.Join(ptyhost.HostRegistryDir(b.cfg.DataRoot, b.cfg.DaemonInstanceID), "*.json"))
	for _, path := range paths {
		entry, err := ptyhost.ReadHostRegistry(path)
		if err != nil || entry.ArtifactID != artifactID || b.validateSharedHostEntry(entry) != nil {
			continue
		}
		if !pidAlive(entry.HostPID) {
			_ = os.Remove(path)
			_ = os.Remove(entry.SocketPath)
			continue
		}
		if b.probeSharedHost(ctx, incarnationOfHost(entry)) == nil {
			return entry, true
		}
	}
	return ptyhost.HostRegistry{}, false
}

const sharedHostReadyPollInterval = 100 * time.Millisecond

var (
	errHostNotLaunched = errors.New("shared PTY host could not be launched")
	errHostNotReady    = errors.New("shared PTY host did not become ready")
	errHostRetired     = errors.New("shared PTY host retired before it was reached")
)

type sharedHostLaunch struct {
	cmd          *exec.Cmd
	logFile      *os.File
	incarnation  string
	socketPath   string
	registryPath string
	token        string
}

func (b *WorkerBackend) prepareSharedHostLaunch(artifact ptyhost.Artifact) (sharedHostLaunch, error) {
	incarnation, socketPath, err := b.newSharedHostIncarnation()
	if err != nil {
		return sharedHostLaunch{}, err
	}
	registryPath := ptyhost.HostRegistryPath(b.cfg.DataRoot, b.cfg.DaemonInstanceID, incarnation)
	token, err := randomToken(32)
	if err != nil {
		return sharedHostLaunch{}, err
	}
	args := []string{
		"--daemon-instance-id", b.cfg.DaemonInstanceID,
		"--generation", artifact.ID,
		"--socket-path", socketPath,
		"--registry-dir", ptyhost.RegistryDir(b.cfg.DataRoot, b.cfg.DaemonInstanceID),
		"--host-registry-path", registryPath,
		"--control-token", token,
	}
	if b.cfg.sharedHostIdleTimeout > 0 {
		args = append(args, "--idle-timeout-ms", strconv.FormatInt(b.cfg.sharedHostIdleTimeout.Milliseconds(), 10))
	}
	cmd := exec.Command(artifact.Path, args...)
	logPath := ptyhost.LogPath(b.cfg.DataRoot, b.cfg.DaemonInstanceID)
	if err := os.MkdirAll(filepath.Dir(logPath), 0o700); err != nil {
		return sharedHostLaunch{}, err
	}
	logFile, err := os.OpenFile(logPath, os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0o600)
	if err != nil {
		return sharedHostLaunch{}, fmt.Errorf("open shared PTY host log: %w", err)
	}
	cmd.Stdout, cmd.Stderr = logFile, logFile
	cmd.Env = append(withoutEnvironmentKeys(os.Environ(), "ATTN_PTY_HOST"), "ATTN_PTY_HOST=1")
	return sharedHostLaunch{cmd: cmd, logFile: logFile, incarnation: incarnation, socketPath: socketPath, registryPath: registryPath, token: token}, nil
}

func (b *WorkerBackend) startSharedHost(ctx context.Context, artifact ptyhost.Artifact) (ptyhost.HostRegistry, error) {
	launch, err := b.prepareSharedHostLaunch(artifact)
	if err != nil {
		return ptyhost.HostRegistry{}, fmt.Errorf("%w: %w", errHostNotLaunched, err)
	}
	defer launch.logFile.Close()
	cmd, incarnation, socketPath, registryPath, token := launch.cmd, launch.incarnation, launch.socketPath, launch.registryPath, launch.token
	if err := cmd.Start(); err != nil {
		return ptyhost.HostRegistry{}, fmt.Errorf("start shared PTY host: %w", err)
	}
	pid := cmd.Process.Pid
	exited := make(chan error, 1)
	go func() {
		waitErr := cmd.Wait()
		if waitErr != nil {
			b.cfg.Logf("shared PTY host exited: pid=%d err=%v", pid, waitErr)
		}
		exited <- waitErr
	}()
	b.cfg.Logf("shared PTY host starting: artifact=%s incarnation=%s pid=%d", artifact.ID, incarnation, pid)

	deadline := time.Now().Add(spawnReadyTimeout)
	var lastErr error
	for time.Now().Before(deadline) {
		if err := ctx.Err(); err != nil {
			b.stopSharedHostPID(pid)
			return ptyhost.HostRegistry{}, err
		}
		entry, readErr := ptyhost.ReadHostRegistry(registryPath)
		if readErr == nil && entry.HostPID == pid && entry.ControlToken == token {
			if entry.ArtifactID != artifact.ID || filepath.Clean(entry.SocketPath) != filepath.Clean(socketPath) ||
				b.validateSharedHostEntry(entry) != nil {
				b.stopSharedHostPID(pid)
				return ptyhost.HostRegistry{}, errors.New("shared PTY host registry identity mismatch")
			}
			if probeErr := b.probeSharedHost(ctx, incarnationOfHost(entry)); probeErr == nil {
				return entry, nil
			} else {
				lastErr = probeErr
			}
		} else if readErr != nil {
			lastErr = readErr
		}
		timer := time.NewTimer(sharedHostReadyPollInterval)
		select {
		case <-ctx.Done():
			timer.Stop()
			b.stopSharedHostPID(pid)
			return ptyhost.HostRegistry{}, ctx.Err()
		case waitErr := <-exited:
			timer.Stop()
			if waitErr == nil {
				return ptyhost.HostRegistry{}, errHostRetired
			}
			return ptyhost.HostRegistry{}, fmt.Errorf("shared PTY host exited before ready: %v: %v", waitErr, lastErr)
		case <-timer.C:
		}
	}
	b.stopSharedHostPID(pid)
	return ptyhost.HostRegistry{}, fmt.Errorf("%w: %w", errHostNotReady, lastErr)
}

func (b *WorkerBackend) newSharedHostIncarnation() (incarnation, socketPath string, err error) {
	for range 4 {
		incarnation, err = randomToken(8)
		if err != nil {
			return "", "", err
		}
		socketPath, err = ptyhost.SocketPath(b.cfg.DataRoot, b.cfg.DaemonInstanceID, incarnation)
		if err != nil {
			return "", "", err
		}
		if _, statErr := os.Lstat(socketPath); errors.Is(statErr, os.ErrNotExist) {
			return incarnation, socketPath, nil
		}
	}
	return "", "", errors.New("no free shared PTY host socket path")
}

func (b *WorkerBackend) validateSharedHostEntry(entry ptyhost.HostRegistry) error {
	if entry.DaemonInstanceID != b.cfg.DaemonInstanceID {
		return errors.New("shared PTY host registry identity mismatch")
	}
	return ptyhost.ValidateSocketPath(b.cfg.DataRoot, b.cfg.DaemonInstanceID, entry.SocketPath)
}

func (b *WorkerBackend) stopSharedHostPID(pid int) {
	if pid <= 0 {
		return
	}
	_ = syscall.Kill(pid, syscall.SIGTERM)
}

func (b *WorkerBackend) probeSharedHost(ctx context.Context, inc hostIncarnation) error {
	_, err := b.sharedHostInfo(ctx, inc)
	return err
}

func (b *WorkerBackend) sharedHostInfo(ctx context.Context, inc hostIncarnation) (ptyhost.HostInfoResult, error) {
	var result ptyhost.HostInfoResult
	err := b.callSharedHost(ctx, inc, ptyhost.MethodHostInfo, map[string]any{}, &result)
	return result, err
}

func (b *WorkerBackend) callSharedHost(ctx context.Context, inc hostIncarnation, method string, params, result any) error {
	return b.callResultOneShot(ctx, inc.endpoint(), method, params, result)
}
