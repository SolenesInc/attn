// Package harnesshost starts, finds and talks to the harness host: the one process on a machine that runs every
// chat's harness command, holds its pipes for as long as it lives, and writes its journal. The host is the
// attn-pty-host binary run with Flag. Its socket and files change only by addition, because a running host keeps
// them for as long as its agents live.
package harnesshost

import (
	"context"
	"crypto/rand"
	"encoding/hex"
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

	"github.com/victorarias/attn/internal/procreap"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/ptyworker"
)

const Flag = "--harness-host"

const (
	rpcMajor = 1
	rpcMinor = 0

	// The PTY host's defaultRPCTimeout, spawnReadyTimeout and sharedHostReadyPollInterval.
	callTimeout       = 5 * time.Second
	readyTimeout      = 45 * time.Second
	readyPollInterval = 100 * time.Millisecond
)

var (
	// ErrGone: the host no longer runs, so neither do its agents.
	ErrGone = errors.New("harness host is gone")
	// ErrAgentNotFound: the host runs, and the agent does not run on it.
	ErrAgentNotFound = errors.New("harness host has no such agent")
	// ErrAgentStopping: the agent was asked to stop and takes no more lines.
	ErrAgentStopping = errors.New("harness host agent is stopping")

	errShuttingDown = errors.New("harness host is shutting down")
)

func Root(dataRoot, daemonInstanceID string) string {
	return filepath.Join(dataRoot, "harness-hosts", daemonInstanceID)
}

// AgentDir is the folder that holds one agent's journal and exit file.
func AgentDir(dataRoot, daemonInstanceID, agent string) string {
	return filepath.Join(Root(dataRoot, daemonInstanceID), "agents", agent)
}

func JournalPath(agentDir string) string { return filepath.Join(agentDir, "journal") }

func ExitPath(agentDir string) string { return filepath.Join(agentDir, "exit") }

func hostsDir(root string) string { return filepath.Join(root, "hosts") }

func socketDir(root string) string { return filepath.Join(root, "sock") }

type Config struct {
	DataRoot         string
	DaemonInstanceID string
	// Artifact is the attn-pty-host binary new hosts run.
	Artifact ptyhost.Artifact
}

// Agent is one harness command to start.
type Agent struct {
	ID   string
	Argv []string
	Env  []string
	Cwd  string
}

// Exit is what the host wrote in an agent's exit file.
type Exit struct {
	Code   int    `json:"code"`
	Stderr string `json:"stderr"`
}

func ReadExit(agentDir string) (Exit, error) {
	var exit Exit
	data, err := os.ReadFile(ExitPath(agentDir))
	if err != nil {
		return exit, err
	}
	return exit, json.Unmarshal(data, &exit)
}

// Hosts is a daemon's view of its harness hosts: one connection to each, shared by every chat on it.
type Hosts struct {
	cfg Config

	mu   sync.Mutex
	open map[string]*Host
}

func New(cfg Config) *Hosts {
	return &Hosts{cfg: cfg, open: map[string]*Host{}}
}

// Start starts an agent on a host of the configured artifact, starting that host when none runs. Starting an agent
// that already runs on that host returns it as it is.
func (hs *Hosts) Start(ctx context.Context, agent Agent) (*Host, int, error) {
	for attempt := 0; ; attempt++ {
		host, err := hs.ensure(ctx)
		if err != nil {
			return nil, 0, err
		}
		pid, err := host.start(ctx, agent)
		if err == nil {
			return host, pid, nil
		}
		if attempt > 0 || !(errors.Is(err, errShuttingDown) || errors.Is(err, ErrGone)) {
			return nil, 0, err
		}
		hs.drop(host)
	}
}

// Find returns a host by its incarnation, also after a daemon restart. A host that is gone is found too: its calls
// return ErrGone, and its agents' journals can still be read to their end.
func (hs *Hosts) Find(incarnation string) (*Host, error) {
	hs.mu.Lock()
	defer hs.mu.Unlock()
	if host := hs.open[incarnation]; host != nil {
		return host, nil
	}
	if incarnation == "" || filepath.Base(incarnation) != incarnation {
		return nil, fmt.Errorf("invalid harness host incarnation %q", incarnation)
	}
	entry, err := ptyhost.ReadHostRegistry(filepath.Join(hostsDir(hs.root()), incarnation+".json"))
	if errors.Is(err, os.ErrNotExist) {
		return &Host{cfg: hs.cfg, incarnation: incarnation, watchers: map[string]map[*Watch]struct{}{}}, nil
	}
	if err != nil {
		return nil, err
	}
	return hs.adoptLocked(incarnation, entry)
}

// Close closes the daemon's connections. The hosts and their agents run on.
func (hs *Hosts) Close() {
	hs.mu.Lock()
	open := hs.open
	hs.open = map[string]*Host{}
	hs.mu.Unlock()
	for _, host := range open {
		host.close()
	}
}

func (hs *Hosts) root() string { return Root(hs.cfg.DataRoot, hs.cfg.DaemonInstanceID) }

func (hs *Hosts) drop(host *Host) {
	hs.mu.Lock()
	if hs.open[host.incarnation] == host {
		delete(hs.open, host.incarnation)
	}
	hs.mu.Unlock()
	host.close()
}

func (hs *Hosts) ensure(ctx context.Context) (*Host, error) {
	hs.mu.Lock()
	defer hs.mu.Unlock()
	paths, _ := filepath.Glob(filepath.Join(hostsDir(hs.root()), "*.json"))
	for _, path := range paths {
		entry, err := ptyhost.ReadHostRegistry(path)
		if err != nil || entry.ArtifactID != hs.cfg.Artifact.ID {
			continue
		}
		incarnation := strings.TrimSuffix(filepath.Base(path), ".json")
		host, err := hs.adoptLocked(incarnation, entry)
		if err != nil {
			continue
		}
		if !procreap.ProcessAlive(entry.HostPID) {
			delete(hs.open, incarnation)
			_ = os.Remove(path)
			_ = os.Remove(entry.SocketPath)
			continue
		}
		if _, err := host.Info(ctx); err == nil {
			return host, nil
		}
	}
	return hs.startLocked(ctx)
}

func (hs *Hosts) adoptLocked(incarnation string, entry ptyhost.HostRegistry) (*Host, error) {
	if host := hs.open[incarnation]; host != nil {
		return host, nil
	}
	if entry.DaemonInstanceID != hs.cfg.DaemonInstanceID {
		return nil, errors.New("harness host registry names another daemon")
	}
	if err := ptyhost.ValidateSocketPathIn(socketDir(hs.root()), entry.SocketPath); err != nil {
		return nil, err
	}
	host := &Host{cfg: hs.cfg, incarnation: incarnation, entry: entry, watchers: map[string]map[*Watch]struct{}{}}
	hs.open[incarnation] = host
	return host, nil
}

func (hs *Hosts) startLocked(ctx context.Context) (*Host, error) {
	root := hs.root()
	incarnation, err := randomToken(8)
	if err != nil {
		return nil, err
	}
	socketPath, err := ptyhost.SocketPathIn(socketDir(root), incarnation)
	if err != nil {
		return nil, err
	}
	registryPath := filepath.Join(hostsDir(root), incarnation+".json")
	token, err := randomToken(32)
	if err != nil {
		return nil, err
	}
	args := []string{
		Flag,
		"--daemon-instance-id", hs.cfg.DaemonInstanceID,
		"--generation", hs.cfg.Artifact.ID,
		"--socket-path", socketPath,
		"--host-registry-path", registryPath,
		"--control-token", token,
	}
	logPath := filepath.Join(root, "log", "host.log")
	if err := os.MkdirAll(filepath.Dir(logPath), 0o700); err != nil {
		return nil, err
	}
	logFile, err := os.OpenFile(logPath, os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0o600)
	if err != nil {
		return nil, fmt.Errorf("open harness host log: %w", err)
	}
	defer logFile.Close()
	cmd := exec.Command(hs.cfg.Artifact.Path, args...)
	cmd.Stdout, cmd.Stderr = logFile, logFile
	if err := cmd.Start(); err != nil {
		return nil, fmt.Errorf("start harness host: %w", err)
	}
	pid := cmd.Process.Pid
	exited := make(chan error, 1)
	go func() { exited <- cmd.Wait() }()

	deadline := time.NewTimer(readyTimeout)
	defer deadline.Stop()
	tick := time.NewTicker(readyPollInterval)
	defer tick.Stop()
	for {
		if entry, err := ptyhost.ReadHostRegistry(registryPath); err == nil && entry.HostPID == pid && entry.ControlToken == token {
			host, err := hs.adoptLocked(incarnation, entry)
			if err != nil {
				_ = syscall.Kill(pid, syscall.SIGTERM)
				return nil, err
			}
			return host, nil
		}
		select {
		case <-ctx.Done():
			_ = syscall.Kill(pid, syscall.SIGTERM)
			return nil, ctx.Err()
		case err := <-exited:
			return nil, fmt.Errorf("harness host exited before it was ready (%v); see %s", err, logPath)
		case <-deadline.C:
			_ = syscall.Kill(pid, syscall.SIGTERM)
			return nil, fmt.Errorf("harness host was not ready after %s; see %s", readyTimeout, logPath)
		case <-tick.C:
		}
	}
}

// Host is one running harness host.
type Host struct {
	cfg         Config
	incarnation string
	entry       ptyhost.HostRegistry

	watchMu  sync.Mutex
	stream   *rpcConn
	lost     chan struct{}
	watchers map[string]map[*Watch]struct{}
}

// Incarnation names this host for Hosts.Find, also after a daemon restart.
func (h *Host) Incarnation() string { return h.incarnation }

func (h *Host) PID() int { return h.entry.HostPID }

// AgentDir is the folder of an agent on this host's daemon.
func (h *Host) AgentDir(agent string) string {
	return AgentDir(h.cfg.DataRoot, h.cfg.DaemonInstanceID, agent)
}

// Alive reports whether the host process still runs.
func (h *Host) Alive() bool { return procreap.ProcessAlive(h.entry.HostPID) }

type Info struct {
	HostPID int `json:"host_pid"`
}

func (h *Host) Info(ctx context.Context) (Info, error) {
	var info Info
	err := h.call(ctx, "host_info", struct{}{}, &info)
	if err == nil && info.HostPID != h.entry.HostPID {
		return info, errors.New("harness host PID does not match its registry")
	}
	return info, err
}

func (h *Host) start(ctx context.Context, agent Agent) (int, error) {
	var result struct {
		PID int `json:"pid"`
	}
	env := agent.Env
	if env == nil {
		env = []string{}
	}
	err := h.call(ctx, "start", map[string]any{
		"agent": agent.ID,
		"dir":   h.AgentDir(agent.ID),
		"argv":  agent.Argv,
		"env":   env,
		"cwd":   agent.Cwd,
	}, &result)
	return result.PID, err
}

// Write passes line to the agent as number seq. A number at or below one the host already passed is dropped, and
// Write then returns passed false. The host journals the line before the agent reads it.
func (h *Host) Write(ctx context.Context, agent string, seq int64, line string) (passed bool, err error) {
	var result struct {
		Passed bool `json:"passed"`
	}
	err = h.call(ctx, "write", map[string]any{"agent": agent, "seq": seq, "line": line}, &result)
	return result.Passed, err
}

// Stop closes the agent's stdin and asks it and everything it started to end. The journal's last line tells when
// it has.
func (h *Host) Stop(ctx context.Context, agent string) error {
	return h.call(ctx, "stop", map[string]any{"agent": agent}, nil)
}

// Shutdown ends every agent on the host at once, and the host with them.
func (h *Host) Shutdown(ctx context.Context) error {
	return h.call(ctx, "shutdown", struct{}{}, nil)
}

// call dials the host for each call, so a write blocked on one agent's full pipe holds up no other agent.
func (h *Host) call(ctx context.Context, method string, params, result any) error {
	conn, err := h.dial(ctx)
	if err != nil {
		return err
	}
	defer conn.close()
	err = conn.call(ctx, method, params, result)
	var refused *rpcError
	if err != nil && !errors.As(err, &refused) && !h.Alive() {
		return ErrGone
	}
	return err
}

func (h *Host) dial(ctx context.Context) (*rpcConn, error) {
	var dialer net.Dialer
	dialCtx, cancel := context.WithTimeout(ctx, callTimeout)
	defer cancel()
	conn, err := dialer.DialContext(dialCtx, "unix", h.entry.SocketPath)
	if err != nil {
		if !h.Alive() {
			return nil, ErrGone
		}
		return nil, err
	}
	rc := &rpcConn{conn: conn, enc: json.NewEncoder(conn), dec: json.NewDecoder(conn)}
	if err := rc.call(ctx, ptyworker.MethodHello, ptyworker.HelloParams{
		RPCMajor:         rpcMajor,
		RPCMinor:         rpcMinor,
		DaemonInstanceID: h.cfg.DaemonInstanceID,
		ControlToken:     h.entry.ControlToken,
	}, nil); err != nil {
		rc.close()
		return nil, err
	}
	return rc, nil
}

func (h *Host) close() {
	h.watchMu.Lock()
	stream := h.stream
	h.watchMu.Unlock()
	if stream != nil {
		stream.close()
	}
}

// Watch wakes on Wake each time the agent's journal grows or the agent exits. Lost closes when the watch stream to
// the host ends; the watcher then reads what it missed from its own offset and watches again.
type Watch struct {
	Wake <-chan struct{}
	Lost <-chan struct{}

	host  *Host
	agent string
	wake  chan struct{}
}

func (h *Host) Watch(ctx context.Context, agent string) (*Watch, error) {
	h.watchMu.Lock()
	defer h.watchMu.Unlock()
	if h.stream == nil {
		stream, err := h.dial(ctx)
		if err != nil {
			return nil, err
		}
		if err := stream.call(ctx, "watch", struct{}{}, nil); err != nil {
			stream.close()
			return nil, err
		}
		h.stream, h.lost = stream, make(chan struct{})
		go h.readEvents(stream, h.lost)
	}
	wake := make(chan struct{}, 1)
	w := &Watch{Wake: wake, Lost: h.lost, host: h, agent: agent, wake: wake}
	if h.watchers[agent] == nil {
		h.watchers[agent] = map[*Watch]struct{}{}
	}
	h.watchers[agent][w] = struct{}{}
	return w, nil
}

func (w *Watch) Close() {
	h := w.host
	h.watchMu.Lock()
	delete(h.watchers[w.agent], w)
	if len(h.watchers[w.agent]) == 0 {
		delete(h.watchers, w.agent)
	}
	var idle *rpcConn
	if len(h.watchers) == 0 && h.stream != nil {
		idle = h.stream
	}
	h.watchMu.Unlock()
	if idle != nil {
		idle.close()
	}
}

func (h *Host) readEvents(stream *rpcConn, lost chan struct{}) {
	for {
		var event struct {
			Type  string `json:"type"`
			Event string `json:"event"`
			Agent string `json:"agent"`
		}
		if err := stream.dec.Decode(&event); err != nil {
			break
		}
		if event.Type != "evt" {
			continue
		}
		h.watchMu.Lock()
		for w := range h.watchers[event.Agent] {
			select {
			case w.wake <- struct{}{}:
			default:
			}
		}
		h.watchMu.Unlock()
	}
	stream.close()
	h.watchMu.Lock()
	if h.stream == stream {
		h.stream = nil
		h.watchers = map[string]map[*Watch]struct{}{}
	}
	h.watchMu.Unlock()
	close(lost)
}

type rpcConn struct {
	conn net.Conn
	enc  *json.Encoder
	dec  *json.Decoder
	next int
	once sync.Once
}

type rpcError struct{ ptyworker.RPCError }

func (e *rpcError) Error() string { return "harness host: " + e.Code + ": " + e.Message }

func (e *rpcError) Unwrap() error {
	switch e.Code {
	case "agent_not_found":
		return ErrAgentNotFound
	case "agent_stopping":
		return ErrAgentStopping
	case "shutting_down":
		return errShuttingDown
	}
	return nil
}

func (c *rpcConn) call(ctx context.Context, method string, params, result any) error {
	deadline, ok := ctx.Deadline()
	if !ok {
		deadline = time.Now().Add(callTimeout)
	}
	if err := c.conn.SetDeadline(deadline); err != nil {
		return err
	}
	defer c.conn.SetDeadline(time.Time{})
	raw, err := json.Marshal(params)
	if err != nil {
		return err
	}
	c.next++
	id := method + "-" + strconv.Itoa(c.next)
	if err := c.enc.Encode(ptyworker.RequestEnvelope{Type: "req", ID: id, Method: method, Params: raw}); err != nil {
		return err
	}
	for {
		var res ptyworker.ResponseEnvelope
		if err := c.dec.Decode(&res); err != nil {
			return err
		}
		if res.Type != "res" || res.ID != id {
			continue
		}
		if !res.OK {
			if res.Error == nil {
				return &rpcError{ptyworker.RPCError{Code: "unknown", Message: method + " refused"}}
			}
			return &rpcError{*res.Error}
		}
		if result == nil {
			return nil
		}
		return json.Unmarshal(res.Result, result)
	}
}

func (c *rpcConn) close() { c.once.Do(func() { _ = c.conn.Close() }) }

func randomToken(n int) (string, error) {
	buf := make([]byte, n)
	if _, err := rand.Read(buf); err != nil {
		return "", err
	}
	return hex.EncodeToString(buf), nil
}
