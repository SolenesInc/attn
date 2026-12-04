package daemonctl

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/buildinfo"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/launchenv"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
)

const (
	stopTimeout            = 5 * time.Second
	readyFDEnv             = "ATTN_DAEMON_READY_FD"
	harnessWSListenerFDEnv = "ATTN_HARNESS_WS_LISTENER_FD"
	startupTimeout         = 60 * time.Second
	// A tripwire for a daemon that stays silent. A resumed daemon answered within 397 ms under a CPU
	// quota, and a healthy daemon on a loaded CI runner took 7 s to bring up a shell (run 42555759849).
	healthTimeout = 15 * time.Second
)

var errDaemonAlreadyRunning = errors.New("daemon already running")
var errDaemonLockReleased = errors.New("daemon lock released without a live daemon")
var errDaemonStartupTimeout = errors.New("daemon startup tripwire expired")
var errHealthUnanswered = fmt.Errorf("no health answer within %s", healthTimeout)

const HealthTimer stepclock.Name = "daemonctl-health"

type StartupSignal struct {
	writer *os.File
}

type daemonProcess struct {
	ready io.ReadCloser
}

type EnsureResult struct {
	Status string `json:"status"`
	Reason string `json:"reason,omitempty"`
}

type healthResponse struct {
	Status            string `json:"status"`
	Protocol          string `json:"protocol"`
	Version           string `json:"version"`
	SourceFingerprint string `json:"source_fingerprint"`
	Instance          string `json:"instance"`
	DataDir           string `json:"data_dir"`
	SocketPath        string `json:"socket_path"`
	Port              string `json:"port"`
}

func Ensure(ctx context.Context, binaryPath string) (EnsureResult, error) {
	if ctx == nil {
		ctx = context.Background()
	}
	ctx, cancel := context.WithTimeoutCause(ctx, startupTimeout, errDaemonStartupTimeout)
	defer cancel()
	return ensureWithTripwire(ctx, binaryPath, ensure, matchingDaemonIsLive)
}

func ensure(ctx context.Context, binaryPath string) (EnsureResult, error) {
	if strings.TrimSpace(binaryPath) == "" {
		return EnsureResult{}, fmt.Errorf("missing binary path")
	}
	if err := config.ValidateDaemonIsolation(config.SocketPath()); err != nil {
		return EnsureResult{}, err
	}
	release, err := acquireEnsureLock(ctx)
	if err != nil {
		return EnsureResult{}, err
	}
	defer release()

	if !isSocketLive(config.SocketPath()) {
		pausepoint.At(pausepoint.EnsureFoundNoListener)
		contended, err := startDaemon(ctx, binaryPath)
		if err != nil {
			return EnsureResult{}, err
		}
		if contended {
			return EnsureResult{Status: "already_running"}, nil
		}
		return EnsureResult{Status: "started"}, nil
	}

	health, err := fetchHealth(ctx)
	if err != nil {
		pidBytes, pidErr := os.ReadFile(config.PIDPath())
		pid := strings.TrimSpace(string(pidBytes))
		if pidErr != nil {
			pid = fmt.Sprintf("unavailable (%v)", pidErr)
		}
		command := "attn"
		if instance := config.InstanceLabel(); instance != "default" {
			command = "ATTN_INSTANCE=" + instance + " attn"
		}
		return EnsureResult{}, fmt.Errorf("daemon pid %s did not answer health (health_timeout=%s); left running; retry, or restart with `%s daemon stop` then `%s daemon ensure` in the same environment: %w", pid, healthTimeout, command, command, err)
	}
	if daemonMatchesCurrentBinary(health) {
		if !daemonIsReady(health) {
			ticker := time.NewTicker(100 * time.Millisecond)
			defer ticker.Stop()
			if err := waitForMatchingDaemon(ctx, ticker.C, fetchHealth, func() bool {
				return isSocketLive(config.SocketPath())
			}, pidLockAvailable); err != nil {
				if !errors.Is(err, errDaemonLockReleased) {
					return EnsureResult{}, err
				}
				contended, startErr := startDaemon(ctx, binaryPath)
				if startErr != nil {
					return EnsureResult{}, startErr
				}
				if contended {
					return EnsureResult{Status: "already_running"}, nil
				}
				return EnsureResult{Status: "started"}, nil
			}
		}
		return EnsureResult{Status: "already_running"}, nil
	}

	reason := mismatchReason(health)
	if err := stopRunningDaemon(ctx, reason); err != nil {
		return EnsureResult{}, err
	}
	contended, err := startDaemon(ctx, binaryPath)
	if err != nil {
		return EnsureResult{}, err
	}
	if contended {
		return EnsureResult{Status: "already_running"}, nil
	}
	return EnsureResult{Status: "restarted", Reason: reason}, nil
}

func ensureWithTripwire(
	ctx context.Context,
	binaryPath string,
	run func(context.Context, string) (EnsureResult, error),
	reconcile func(context.Context) bool,
) (EnsureResult, error) {
	result, err := run(ctx, binaryPath)
	if err == nil || !errors.Is(context.Cause(ctx), errDaemonStartupTimeout) {
		return result, err
	}
	if reconcile(context.Background()) {
		return EnsureResult{Status: "already_running"}, nil
	}
	return EnsureResult{}, fmt.Errorf("daemon startup wait exceeded %s; inspect %s", startupTimeout, config.LogPath())
}

func acquireEnsureLock(ctx context.Context) (func(), error) {
	lockPath := config.PIDPath() + ".ensure"
	if err := os.MkdirAll(filepath.Dir(lockPath), 0700); err != nil {
		return nil, fmt.Errorf("create daemon data directory: %w", err)
	}
	lockFile, err := os.OpenFile(lockPath, os.O_RDWR|os.O_CREATE, 0644)
	if err != nil {
		return nil, fmt.Errorf("open daemon ensure lock: %w", err)
	}
	result := make(chan error, 1)
	go func() {
		result <- syscall.Flock(int(lockFile.Fd()), syscall.LOCK_EX)
	}()
	select {
	case err := <-result:
		if err != nil {
			lockFile.Close()
			return nil, fmt.Errorf("acquire daemon ensure lock: %w", err)
		}
		return func() {
			_ = syscall.Flock(int(lockFile.Fd()), syscall.LOCK_UN)
			_ = lockFile.Close()
		}, nil
	case <-ctx.Done():
		go func() {
			if <-result == nil {
				_ = syscall.Flock(int(lockFile.Fd()), syscall.LOCK_UN)
			}
			_ = lockFile.Close()
		}()
		return nil, ctx.Err()
	}
}

func daemonMatchesCurrentBinary(health healthResponse) bool {
	if !instanceMatchesCurrent(health) {
		return false
	}
	currentFingerprint := normalizedFingerprint(buildinfo.SourceFingerprint)
	if currentFingerprint != "" {
		return normalizedFingerprint(health.SourceFingerprint) == currentFingerprint
	}
	return strings.TrimSpace(health.Protocol) == protocol.ProtocolVersion
}

func daemonIsReady(health healthResponse) bool {
	return strings.TrimSpace(health.Status) == "ok"
}

func instanceMatchesCurrent(health healthResponse) bool {
	expected := config.InstanceLabel()
	reported := strings.TrimSpace(health.Instance)
	if reported == "" {
		reported = "default"
	}
	return reported == expected
}

func mismatchReason(health healthResponse) string {
	if !instanceMatchesCurrent(health) {
		return "instance_mismatch"
	}
	currentFingerprint := normalizedFingerprint(buildinfo.SourceFingerprint)
	runningFingerprint := normalizedFingerprint(health.SourceFingerprint)
	if currentFingerprint == "" {
		return "protocol_mismatch"
	}
	if runningFingerprint == "" {
		return "source_fingerprint_missing"
	}
	return "source_fingerprint_mismatch"
}

func normalizedFingerprint(value string) string {
	trimmed := strings.TrimSpace(value)
	if trimmed == "" || trimmed == "unknown" {
		return ""
	}
	return trimmed
}

func spawnDaemon(binaryPath string) (daemonProcess, error) {
	reader, writer, err := os.Pipe()
	if err != nil {
		return daemonProcess{}, fmt.Errorf("create daemon readiness pipe: %w", err)
	}
	cmd := exec.Command(binaryPath, "daemon")
	cmd.SysProcAttr = &syscall.SysProcAttr{Setsid: true}
	cmd.Env = append(BirthEnv(os.Environ()),
		"ATTN_WRAPPER_PATH="+launchenv.AttnBeside(binaryPath),
		fmt.Sprintf("%s=%d", readyFDEnv, 3),
	)
	cmd.ExtraFiles = []*os.File{writer}
	if rawFD := os.Getenv(harnessWSListenerFDEnv); rawFD != "" {
		if os.Getenv("ATTN_HARNESS_DATA_DIR") == "" {
			reader.Close()
			writer.Close()
			return daemonProcess{}, fmt.Errorf("ATTN_HARNESS_WS_LISTENER_FD requires ATTN_HARNESS_DATA_DIR")
		}
		fd, err := strconv.Atoi(rawFD)
		if err != nil {
			reader.Close()
			writer.Close()
			return daemonProcess{}, fmt.Errorf("invalid ATTN_HARNESS_WS_LISTENER_FD %q: %w", rawFD, err)
		}
		duplicate, err := syscall.Dup(fd)
		if err != nil {
			reader.Close()
			writer.Close()
			return daemonProcess{}, fmt.Errorf("duplicate harness WebSocket listener: %w", err)
		}
		syscall.CloseOnExec(duplicate)
		file := os.NewFile(uintptr(duplicate), "harness-websocket-listener")
		defer file.Close()
		cmd.ExtraFiles = append(cmd.ExtraFiles, file)
		cmd.Env = append(cmd.Env, harnessWSListenerFDEnv+"=4")
	}
	if rawFD := os.Getenv("ATTN_HARNESS_LIFELINE_FD"); rawFD != "" {
		if os.Getenv("ATTN_HARNESS_DATA_DIR") == "" {
			reader.Close()
			writer.Close()
			return daemonProcess{}, fmt.Errorf("ATTN_HARNESS_LIFELINE_FD requires ATTN_HARNESS_DATA_DIR")
		}
		fd, err := strconv.Atoi(rawFD)
		if err != nil {
			reader.Close()
			writer.Close()
			return daemonProcess{}, err
		}
		duplicate, err := syscall.Dup(fd)
		if err != nil {
			reader.Close()
			writer.Close()
			return daemonProcess{}, err
		}
		syscall.CloseOnExec(duplicate)
		file := os.NewFile(uintptr(duplicate), "harness-lifeline")
		defer file.Close()
		cmd.Env = append(cmd.Env, fmt.Sprintf("ATTN_HARNESS_LIFELINE_FD=%d", 3+len(cmd.ExtraFiles)))
		cmd.ExtraFiles = append(cmd.ExtraFiles, file)
	}

	if err := cmd.Start(); err != nil {
		reader.Close()
		writer.Close()
		return daemonProcess{}, fmt.Errorf("start daemon: %w", err)
	}
	writer.Close()
	go cmd.Wait()
	return daemonProcess{ready: reader}, nil
}

func TakeStartupSignal() (StartupSignal, error) {
	raw := strings.TrimSpace(os.Getenv(readyFDEnv))
	if raw == "" {
		return StartupSignal{}, nil
	}
	os.Unsetenv(readyFDEnv)
	fd, err := strconvAtoi(raw)
	if err != nil || fd < 3 {
		return StartupSignal{}, fmt.Errorf("invalid daemon readiness fd %q", raw)
	}
	syscall.CloseOnExec(fd)
	return StartupSignal{writer: os.NewFile(uintptr(fd), "daemon-ready")}, nil
}

func (s StartupSignal) Ready() error {
	return s.finish("ready\n")
}

func (s StartupSignal) Failed(err error) {
	if err != nil {
		_ = s.finish("error:" + err.Error() + "\n")
	}
}

func (s StartupSignal) AlreadyRunning() {
	_ = s.finish("already-running\n")
}

func (s StartupSignal) finish(message string) error {
	if s.writer == nil {
		return nil
	}
	defer s.writer.Close()
	_, err := io.WriteString(s.writer, message)
	return err
}

func (p daemonProcess) waitForReady(ctx context.Context) error {
	result := make(chan error, 1)
	go func() {
		message, err := bufio.NewReader(p.ready).ReadString('\n')
		if err == nil {
			switch text := strings.TrimSuffix(message, "\n"); {
			case text == "ready":
			case text == "already-running":
				err = errDaemonAlreadyRunning
			case strings.HasPrefix(text, "error:"):
				err = fmt.Errorf("daemon startup failed: %s", strings.TrimPrefix(text, "error:"))
			default:
				err = fmt.Errorf("daemon exited before signaling readiness")
			}
		}
		result <- err
	}()
	select {
	case err := <-result:
		return err
	case <-ctx.Done():
		p.ready.Close()
		return fmt.Errorf("wait for daemon readiness: %w", ctx.Err())
	}
}

func waitForSpawnedDaemon(ctx context.Context, process daemonProcess) (bool, error) {
	err := process.waitForReady(ctx)
	if !errors.Is(err, errDaemonAlreadyRunning) {
		return false, err
	}
	ticker := time.NewTicker(100 * time.Millisecond)
	defer ticker.Stop()
	if err := waitForMatchingDaemon(ctx, ticker.C, fetchHealth, func() bool {
		return isSocketLive(config.SocketPath())
	}, pidLockAvailable); err != nil {
		return false, err
	}
	return true, nil
}

func startDaemon(ctx context.Context, binaryPath string) (bool, error) {
	if unit, ok := installedHomeUnit(); ok {
		return false, startHomeUnit(ctx, unit)
	}
	for {
		process, err := spawnDaemon(binaryPath)
		if err != nil {
			return false, err
		}
		contended, err := waitForSpawnedDaemon(ctx, process)
		if !errors.Is(err, errDaemonLockReleased) {
			return contended, err
		}
		if matchingDaemonIsLive(ctx) {
			return true, nil
		}
	}
}

func pidLockAvailable() (bool, error) {
	lockFile, err := os.OpenFile(config.PIDPath(), os.O_RDWR|os.O_CREATE, 0644)
	if err != nil {
		return false, fmt.Errorf("open daemon pid lock: %w", err)
	}
	defer lockFile.Close()
	if err := syscall.Flock(int(lockFile.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
		if errors.Is(err, syscall.EWOULDBLOCK) {
			return false, nil
		}
		return false, fmt.Errorf("probe daemon pid lock: %w", err)
	}
	_ = syscall.Flock(int(lockFile.Fd()), syscall.LOCK_UN)
	return true, nil
}

func waitForMatchingDaemon(
	ctx context.Context,
	retry <-chan time.Time,
	fetch func(context.Context) (healthResponse, error),
	socketLive func() bool,
	lockAvailable func() (bool, error),
) error {
	for {
		health, err := fetch(ctx)
		if err == nil {
			if !daemonMatchesCurrentBinary(health) {
				return fmt.Errorf("competing daemon does not match current binary")
			}
			if daemonIsReady(health) && socketLive() {
				return nil
			}
			if daemonIsReady(health) {
				return fmt.Errorf("competing daemon is missing its Unix listener")
			}
		} else {
			available, lockErr := lockAvailable()
			if lockErr != nil {
				return lockErr
			}
			if available {
				return errDaemonLockReleased
			}
		}
		select {
		case <-ctx.Done():
			return fmt.Errorf("wait for competing daemon readiness: %w", ctx.Err())
		case <-retry:
		}
	}
}

func matchingDaemonIsLive(ctx context.Context) bool {
	if !isSocketLive(config.SocketPath()) {
		return false
	}
	health, err := fetchHealth(ctx)
	return err == nil && daemonMatchesCurrentBinary(health) && daemonIsReady(health) && isSocketLive(config.SocketPath())
}

func stopRunningDaemon(ctx context.Context, reason string) error {
	pidPath := config.PIDPath()
	pidBytes, err := os.ReadFile(pidPath)
	if err != nil {
		return fmt.Errorf("read daemon pid file: %w", err)
	}
	pidText := strings.TrimSpace(string(pidBytes))
	if pidText == "" {
		return fmt.Errorf("daemon pid file is empty")
	}
	pid, err := strconvAtoi(pidText)
	if err != nil || pid <= 0 {
		return fmt.Errorf("parse daemon pid %q: %w", pidText, err)
	}
	if pid == os.Getpid() || pid == os.Getppid() {
		return fmt.Errorf("refusing to stop daemon pid %d because it matches the current process tree", pid)
	}
	if err := WriteStopNote(pidPath, pid, reason); err != nil {
		fmt.Fprintf(os.Stderr, "attn daemon ensure: %v; the next daemon start will record this replacement as an unexpected exit\n", err)
	}
	if unit, ok := installedHomeUnit(); ok {
		if err := stopHomeUnit(unit); err != nil {
			return err
		}
	}
	if err := syscall.Kill(pid, syscall.SIGTERM); err == syscall.ESRCH {
		if _, ok := installedHomeUnit(); !ok {
			if err := RemoveStopNote(pidPath); err != nil {
				return err
			}
		}
	} else if err != nil {
		return fmt.Errorf("stop daemon pid %d: %w", pid, err)
	}
	waitCtx, cancel := context.WithTimeout(ctx, stopTimeout)
	defer cancel()
	ticker := time.NewTicker(100 * time.Millisecond)
	defer ticker.Stop()
	for {
		released, err := pidLockAvailable()
		if err != nil {
			return err
		}
		if released {
			return nil
		}
		select {
		case <-waitCtx.Done():
			return fmt.Errorf("timed out waiting for daemon pid %d to release its lock", pid)
		case <-ticker.C:
		}
	}
}

func fetchHealth(ctx context.Context) (healthResponse, error) {
	host := strings.TrimSpace(config.WSBindAddress())
	if host == "" || host == "0.0.0.0" {
		host = "127.0.0.1"
	}
	ctx, cancel := context.WithCancelCause(ctx)
	deadline := stepclock.AfterFunc(HealthTimer, healthTimeout, func() { cancel(errHealthUnanswered) })
	defer deadline.Stop()
	defer cancel(context.Canceled)
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, "http://"+net.JoinHostPort(host, config.WSPort())+"/health", nil)
	if err != nil {
		return healthResponse{}, err
	}
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		if cause := context.Cause(ctx); errors.Is(cause, errHealthUnanswered) {
			return healthResponse{}, cause
		}
		return healthResponse{}, err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return healthResponse{}, fmt.Errorf("health status %d", resp.StatusCode)
	}
	var health healthResponse
	if err := json.NewDecoder(resp.Body).Decode(&health); err != nil {
		return healthResponse{}, err
	}
	return health, nil
}

func isSocketLive(path string) bool {
	if strings.TrimSpace(path) == "" {
		return false
	}
	if _, err := os.Stat(path); err != nil {
		return false
	}
	conn, err := net.DialTimeout("unix", path, 250*time.Millisecond)
	if err != nil {
		return false
	}
	_ = conn.Close()
	return true
}

func strconvAtoi(value string) (int, error) {
	sign := 1
	if strings.HasPrefix(value, "-") {
		sign = -1
		value = strings.TrimPrefix(value, "-")
	}
	if value == "" {
		return 0, fmt.Errorf("empty integer")
	}
	total := 0
	for _, r := range value {
		if r < '0' || r > '9' {
			return 0, fmt.Errorf("invalid integer")
		}
		total = total*10 + int(r-'0')
	}
	return sign * total, nil
}
