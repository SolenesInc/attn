package ptybackend

import (
	"context"
	"errors"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"testing"
	"time"

	"github.com/fsnotify/fsnotify"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/launchcontract"
	"github.com/victorarias/attn/internal/procreap"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/ptyhost/ptyhosttest"
)

func sharedHostTestRoot(t *testing.T, prefix string) (binary, root string) {
	t.Helper()
	binary = os.Getenv("ATTN_TEST_PTY_HOST")
	if binary == "" {
		t.Skip("set ATTN_TEST_PTY_HOST to an attn-pty-host binary")
	}
	return binary, ptyhosttest.Root(t, prefix)
}

func liveHostPIDs(root string) []int {
	var pids []int
	for _, path := range ptyhost.HostRegistryPaths(root) {
		if entry, err := ptyhost.ReadHostRegistry(path); err == nil && syscall.Kill(entry.HostPID, 0) == nil {
			pids = append(pids, entry.HostPID)
		}
	}
	slices.Sort(pids)
	return pids
}

// startHost runs a host as a daemon does, and answers once the host wrote its registry entry, which it does when it can be called.
func startHost(t *testing.T, root, daemon, binary string, idleTimeout time.Duration) (ptyhost.HostRegistry, <-chan error) {
	t.Helper()
	const token = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
	id, err := ptyhost.HashArtifact(binary)
	if err != nil {
		t.Fatal(err)
	}
	artifact, err := ptyhost.ImportArtifact(ptyhost.ArtifactsDir(root, daemon), binary, id)
	if err != nil {
		t.Fatal(err)
	}
	socket, err := ptyhost.SocketPath(root, daemon, "0123456789abcdef")
	if err != nil {
		t.Fatal(err)
	}
	registry := filepath.Join(ptyhost.HostRegistryDir(root, daemon), "0123456789abcdef.json")
	if err := os.MkdirAll(filepath.Dir(registry), 0o700); err != nil {
		t.Fatal(err)
	}
	entries, err := fsnotify.NewWatcher()
	if err != nil {
		t.Fatal(err)
	}
	defer entries.Close()
	if err := entries.Add(filepath.Dir(registry)); err != nil {
		t.Fatal(err)
	}
	args := []string{
		"--daemon-instance-id", daemon, "--generation", artifact.ID, "--socket-path", socket,
		"--registry-dir", ptyhost.RegistryDir(root, daemon), "--host-registry-path", registry, "--control-token", token,
	}
	if idleTimeout > 0 {
		args = append(args, "--idle-timeout-ms", strconv.FormatInt(idleTimeout.Milliseconds(), 10))
	}
	cmd := exec.Command(artifact.Path, args...)
	cmd.Env = append(os.Environ(), "ATTN_PTY_HOST=1")
	cmd.Stderr = os.Stderr
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	exited := make(chan error, 1)
	go func() { exited <- cmd.Wait() }()
	for {
		if host, err := ptyhost.ReadHostRegistry(registry); err == nil {
			return host, exited
		}
		select {
		case <-entries.Events:
		case err := <-exited:
			t.Fatalf("the host exited before it could be called: %v", err)
		case <-time.After(fakeagent.HangGuard):
			t.Fatal("the host never wrote its registry entry")
		}
	}
}

func hostExecutable(t *testing.T, root string, pid int) string {
	t.Helper()
	for _, path := range ptyhost.HostRegistryPaths(root) {
		if entry, err := ptyhost.ReadHostRegistry(path); err == nil && entry.HostPID == pid {
			return entry.Executable
		}
	}
	t.Fatalf("no host registry for pid %d", pid)
	return ""
}

func copyExecutable(t *testing.T, from, to string, suffix []byte) {
	t.Helper()
	data, err := os.ReadFile(from)
	if err != nil {
		t.Fatal(err)
	}
	if err := fakeagent.WriteExecutable(to, append(data, suffix...), 0o700); err != nil {
		t.Fatal(err)
	}
}

func spawnCat(t *testing.T, backend testBackend, id, cwd string) {
	t.Helper()
	if err := backend.Spawn(context.Background(), SpawnOptions{
		ID: harness.TerminalID(id), CWD: cwd, Agent: "lifecycle-probe", AgentArgv: []string{"/bin/cat"}, Cols: 80, Rows: 24,
	}); err != nil {
		t.Fatalf("Spawn(%s): %v", id, err)
	}
}

func TestSharedHost_RetiredHostRelaunchAcceptsInputAndResize(t *testing.T) {
	t.Parallel()
	binary, root := sharedHostTestRoot(t, "attn-host-retire-")

	impatient := filepath.Join(root, "impatient-host")
	writeScript(t, impatient, "if [ \"$1\" = "+ptyhost.ProbeChildFlag+" ]; then exec '"+binary+"' \"$@\"; fi\nexec '"+binary+"' \"$@\" --idle-timeout-ms 2000")
	backend, err := newTestBackend(t, WorkerBackendConfig{DataRoot: root, DaemonInstanceID: "d-retire", BinaryPath: impatient})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = backend.Shutdown(context.Background()) })
	if err := backend.Probe(context.Background()); err != nil {
		t.Fatalf("startup validation: %v", err)
	}
	spawnCat(t, backend, "before-retirement", root)
	if err := backend.Input(context.Background(), "before-retirement", []byte("warm\n")); err != nil {
		t.Fatal(err)
	}
	if err := backend.Remove(context.Background(), "before-retirement"); err != nil {
		t.Fatal(err)
	}
	retired := liveHostPIDs(root)
	if len(retired) != 1 {
		t.Fatalf("hosts after validation = %v, want the validation host", retired)
	}
	if !waitForPIDsGone(30*time.Second, retired...) {
		t.Fatalf("idle validation host %v did not retire", retired)
	}

	spawnCat(t, backend, "after-retirement", root)
	hostPID := backend.WorkerPIDs(context.Background())["after-retirement"]
	if hostPID <= 0 || hostPID == retired[0] {
		t.Fatalf("relaunched host pid = %d, retired = %d", hostPID, retired[0])
	}
	_, stream, err := backend.Attach(context.Background(), "after-retirement", "retire")
	if err != nil {
		t.Fatal(err)
	}
	defer stream.Close()
	if _, err := backend.Resize(context.Background(), "after-retirement", 101, 33, 0, 0); err != nil {
		t.Fatalf("resize on the relaunched host: %v", err)
	}
	if err := backend.Input(context.Background(), "after-retirement", []byte("__AFTER_RETIREMENT__\n")); err != nil {
		t.Fatalf("input on the relaunched host: %v", err)
	}
	waitForStreamText(t, stream, "__AFTER_RETIREMENT__")
	info, err := backend.SessionInfo(context.Background(), "after-retirement")
	if err != nil {
		t.Fatal(err)
	}
	if info.Cols != 101 || info.Rows != 33 {
		t.Fatalf("size = %dx%d, want 101x33", info.Cols, info.Rows)
	}
	if err := backend.Remove(context.Background(), "after-retirement"); err != nil {
		t.Fatal(err)
	}
}

func TestSharedHost_DaemonStaysPinnedWhenTheBundleIsReplaced(t *testing.T) {
	t.Parallel()
	binary, root := sharedHostTestRoot(t, "attn-host-pin-")
	bundle := filepath.Join(root, "bundle-host")
	copyExecutable(t, binary, bundle, nil)
	backend, err := newTestBackend(t, WorkerBackendConfig{DataRoot: root, DaemonInstanceID: "d-pin", BinaryPath: bundle})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = backend.Shutdown(context.Background()) })
	if err := fakeagent.WriteExecutable(bundle, []byte("#!/bin/sh\nexit 97\n"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := backend.Spawn(context.Background(), SpawnOptions{
		ID: "replaced-before-pin", CWD: root, Agent: "lifecycle-probe", AgentArgv: []string{"/bin/cat"},
	}); err == nil || !strings.Contains(err.Error(), ptyhost.ErrArtifactChanged.Error()) {
		t.Fatalf("spawn after the bundle changed = %v, want the startup artifact refused", err)
	}

	copyExecutable(t, binary, bundle, nil)
	pinned, err := newTestBackend(t, WorkerBackendConfig{DataRoot: root, DaemonInstanceID: "d-pin", BinaryPath: bundle})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = pinned.Shutdown(context.Background()) })
	if err := pinned.Probe(context.Background()); err != nil {
		t.Fatal(err)
	}
	if err := fakeagent.WriteExecutable(bundle, []byte("#!/bin/sh\nexit 97\n"), 0o700); err != nil {
		t.Fatal(err)
	}
	spawnCat(t, pinned, "after-replacement", root)
	executable := hostExecutable(t, root, pinned.WorkerPIDs(context.Background())["after-replacement"])
	if !strings.HasPrefix(executable, ptyhost.ArtifactsDir(root, "d-pin")) {
		t.Fatalf("host runs %s, want the pinned artifact copy", executable)
	}
}

func TestSharedHost_OperatesARetainedOlderArtifact(t *testing.T) {
	t.Parallel()
	retained := os.Getenv("ATTN_TEST_RETAINED_PTY_HOST")
	if retained == "" {
		t.Skip("set ATTN_TEST_RETAINED_PTY_HOST to the oldest retained attn-pty-host build")
	}
	_, root := sharedHostTestRoot(t, "attn-host-retained-")
	cfg := WorkerBackendConfig{DataRoot: root, DaemonInstanceID: "d-retained", BinaryPath: retained}
	host, _ := startHost(t, root, cfg.DaemonInstanceID, retained, 0)
	first := &WorkerBackend{cfg: cfg}
	hostPID := host.HostPID
	for _, id := range []string{"retained", "retained-second"} {
		owner, err := first.openSharedCall(context.Background(), incarnationOfHost(host).endpoint(), ptyhost.MethodSpawn, ptyhost.SpawnParams{
			SessionID: id, Agent: "lifecycle-probe", CWD: root, Cols: 80, Rows: 24,
			Attempts: []launchcontract.PreparedLaunchAttempt{{Executable: "/bin/cat", Args: []string{"/bin/cat"}, Env: []string{}, CWD: root}},
		}, nil)
		if err != nil {
			t.Fatal(err)
		}
		_ = owner.Close()
	}

	current, err := newTestBackend(t, cfg)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = current.Shutdown(context.Background()) })
	if report, err := current.Recover(context.Background()); err != nil || report.Recovered != 2 {
		t.Fatalf("recover = %+v, %v", report, err)
	}
	_, stream, err := current.Attach(context.Background(), "retained", "retained")
	if err != nil {
		t.Fatal(err)
	}
	defer stream.Close()
	if _, err := current.Resize(context.Background(), "retained", 90, 30, 0, 0); err != nil {
		t.Fatal(err)
	}
	if err := current.Input(context.Background(), "retained", []byte("__RETAINED_HOST__\n")); err != nil {
		t.Fatal(err)
	}
	waitForStreamText(t, stream, "__RETAINED_HOST__")
	if got := current.WorkerPIDs(context.Background())["retained-second"]; got != hostPID {
		t.Fatalf("second session host = %d, want the retained host %d", got, hostPID)
	}
	if err := current.ValidateSharedCandidate(context.Background(), true); err == nil || !strings.Contains(err.Error(), "validation probe") {
		t.Fatalf("validating a pre-probe artifact = %v, want a clean rejection", err)
	}
	if err := current.Input(context.Background(), "retained", []byte("__AFTER_REJECTION__\n")); err != nil {
		t.Fatal(err)
	}
	waitForStreamText(t, stream, "__AFTER_REJECTION__")
	for _, id := range []string{"retained", "retained-second"} {
		if err := current.Remove(context.Background(), harness.TerminalID(id)); err != nil {
			t.Fatalf("Remove(%s): %v", id, err)
		}
	}
	if err := current.ValidateSharedCandidate(context.Background(), true); err == nil {
		t.Fatal("pre-probe artifact passed validation")
	}
	if !waitForPIDsGone(3*time.Second, hostPID) {
		t.Fatal("an empty host rejected before its probe kept running")
	}
}

func TestSharedHost_UnusedHostRetiresOnItsOwn(t *testing.T) {
	t.Parallel()
	binary, root := sharedHostTestRoot(t, "attn-host-unused-")
	_, exited := startHost(t, root, "d-unused", binary, 2*time.Second)
	select {
	case err := <-exited:
		if err != nil {
			t.Fatalf("the retired host exited with %v", err)
		}
	case <-time.After(fakeagent.HangGuard):
		t.Fatal("a host that never received a terminal did not retire")
	}
}

func wrapHost(t *testing.T, root, name, binary, probeChild string) string {
	t.Helper()
	path := filepath.Join(root, name)
	writeScript(t, path, "if [ \"$1\" = "+ptyhost.ProbeChildFlag+" ]; then "+probeChild+"; fi\nexec '"+binary+"' \"$@\"")
	return path
}

func onlyHost(t *testing.T, root string) ptyhost.HostRegistry {
	t.Helper()
	paths := ptyhost.HostRegistryPaths(root)
	if len(paths) != 1 {
		t.Fatalf("host registries = %v, want exactly one", paths)
	}
	entry, err := ptyhost.ReadHostRegistry(paths[0])
	if err != nil {
		t.Fatal(err)
	}
	return entry
}

func hostSessions(t *testing.T, backend *WorkerBackend, host ptyhost.HostRegistry) []string {
	t.Helper()
	info, err := backend.sharedHostInfo(context.Background(), incarnationOfHost(host))
	if err != nil {
		t.Fatal(err)
	}
	return info.SessionIDs
}

func withoutValidationProbes(sessions []string) []string {
	return slices.DeleteFunc(sessions, func(id string) bool { return strings.HasPrefix(id, sharedHostProbePrefix) })
}

func watchHostTerminal(t *testing.T, backend *WorkerBackend, host ptyhost.HostRegistry, id string) <-chan struct{} {
	t.Helper()
	exited, watch, err := backend.watchProbeExit(context.Background(), &workerSession{
		SessionID: id, SocketPath: host.SocketPath, ControlToken: host.ControlToken, WorkerPID: host.HostPID,
	})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = watch.Close() })
	return exited
}

func requireAbandoned(t *testing.T, backend *WorkerBackend, host ptyhost.HostRegistry, id string, exited <-chan struct{}) {
	t.Helper()
	select {
	case <-exited:
	case <-time.After(fakeagent.HangGuard):
		t.Fatalf("terminal %s was never stopped", id)
	}
	if err := backend.commitSharedSession(context.Background(), incarnationOfHost(host), id); !errors.Is(err, pty.ErrSessionNotFound) {
		t.Fatalf("commit of %s after its owner closed = %v, want session not found", id, err)
	}
}

func TestSharedHost_UncommittedTerminalLivesOnlyAsLongAsItsConnection(t *testing.T) {
	t.Parallel()
	binary, root := sharedHostTestRoot(t, "attn-host-pending-")
	cfg := WorkerBackendConfig{DataRoot: root, DaemonInstanceID: "d-pending", BinaryPath: binary}
	backend, err := newTestBackend(t, cfg)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = backend.Shutdown(context.Background()) })
	spawnCat(t, backend, "user-terminal", root)
	host := onlyHost(t, root)
	observer := &WorkerBackend{cfg: cfg}
	inc := incarnationOfHost(host)
	spawn := func(id string) net.Conn {
		t.Helper()
		owner, err := observer.openSharedCall(context.Background(), inc.endpoint(), ptyhost.MethodSpawn, ptyhost.SpawnParams{
			SessionID: id, Agent: "probe", CWD: root, Cols: 80, Rows: 24,
			Attempts: []launchcontract.PreparedLaunchAttempt{{Executable: "/bin/cat", Args: []string{"/bin/cat"}, Env: []string{}, CWD: root}},
		}, nil)
		if err != nil {
			t.Fatal(err)
		}
		return owner
	}

	abandoned := spawn("abandoned")
	committed := spawn("committed")
	if got := withoutValidationProbes(hostSessions(t, observer, host)); !slices.Equal(got, []string{"abandoned", "committed", "user-terminal"}) {
		t.Fatalf("host sessions = %v", got)
	}
	if _, err := os.Stat(ptyhost.SessionRegistryPath(root, "d-pending", "abandoned")); !os.IsNotExist(err) {
		t.Fatalf("an uncommitted terminal has a registry entry: %v", err)
	}
	if err := observer.commitSharedSession(context.Background(), inc, "committed"); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(ptyhost.SessionRegistryPath(root, "d-pending", "committed")); err != nil {
		t.Fatalf("a committed terminal has no registry entry: %v", err)
	}
	abandonedExit := watchHostTerminal(t, observer, host, "abandoned")
	_ = abandoned.Close()
	_ = committed.Close()
	requireAbandoned(t, observer, host, "abandoned", abandonedExit)
	if err := observer.commitSharedSession(context.Background(), inc, "committed"); err != nil {
		t.Fatalf("a repeated commit = %v, want success", err)
	}
	if err := backend.Remove(context.Background(), "user-terminal"); err != nil {
		t.Fatal(err)
	}
}

func TestSharedHost_ProbeChildThatExitsRejectsTheBuildWithoutReportingTheProbe(t *testing.T) {
	t.Parallel()
	binary, root := sharedHostTestRoot(t, "attn-host-mute-")
	cfg := WorkerBackendConfig{DataRoot: root, DaemonInstanceID: "d-mute", BinaryPath: binary}
	good, err := newTestBackend(t, cfg)
	if err != nil {
		t.Fatal(err)
	}
	if err := good.Probe(context.Background()); err != nil {
		t.Fatal(err)
	}
	_ = good.Shutdown(context.Background())

	mute := wrapHost(t, root, "mute-probe-host", binary, "read nonce; exit 0")
	var rejections int
	cfg.BinaryPath = mute
	cfg.OnSharedArtifactRejected = func(SharedArtifactRejection) error { rejections++; return nil }
	backend, err := newTestBackend(t, cfg)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = backend.Shutdown(context.Background()) })
	exits := make(chan string, 8)
	backend.SetExitHandler(func(info ExitInfo) { exits <- string(info.ID) })

	if err := backend.ValidateSharedCandidate(context.Background(), false); err == nil {
		t.Fatal("a build whose probe child never answers passed validation")
	}
	if rejected := rejectionRecorded(t, cfg); rejections != 1 || !rejected {
		t.Fatalf("a build whose probe child exits was not rejected: rejections=%d recorded=%v", rejections, rejected)
	}

	if err := backend.Spawn(context.Background(), SpawnOptions{
		ID: "exits-at-once", CWD: root, Agent: "lifecycle-probe", AgentArgv: []string{"/bin/sh", "-c", "exit 0"}, Cols: 80, Rows: 24,
	}); err != nil {
		t.Fatal(err)
	}
	for id := range exits {
		if strings.HasPrefix(id, sharedHostProbePrefix) {
			t.Fatalf("the validation probe %s was reported as a session exit", id)
		}
		if id == "exits-at-once" {
			break
		}
	}
}

func TestSharedHost_InterruptedProbeLeavesNoTerminalBehind(t *testing.T) {
	t.Parallel()
	binary, root := sharedHostTestRoot(t, "attn-host-stalled-")
	started := filepath.Join(root, "probe-started")
	if err := syscall.Mkfifo(started, 0o600); err != nil {
		t.Fatal(err)
	}
	stalled := wrapHost(t, root, "stalled-probe-host", binary, "IFS= read -r line; echo started > '"+started+"'; exec sleep 30")
	var rejections int
	cfg := WorkerBackendConfig{
		DataRoot: root, DaemonInstanceID: "d-stalled", BinaryPath: stalled,
		OnSharedArtifactRejected: func(SharedArtifactRejection) error { rejections++; return nil },
	}
	backend, err := newTestBackend(t, cfg)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = backend.Shutdown(context.Background()) })
	observer := &WorkerBackend{cfg: cfg}

	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	checked := make(chan error, 1)
	go func() { checked <- backend.ValidateSharedCandidate(ctx, false) }()
	if _, err := os.ReadFile(started); err != nil {
		t.Fatal(err)
	}
	host := onlyHost(t, root)
	probes := hostSessions(t, observer, host)
	if len(probes) != 1 {
		t.Fatalf("host sessions during the check = %v, want the probe", probes)
	}
	probeExit := watchHostTerminal(t, observer, host, probes[0])
	cancel()
	if err := <-checked; err == nil {
		t.Fatal("an interrupted check passed")
	}
	if rejected := rejectionRecorded(t, cfg); rejections != 0 || rejected {
		t.Fatalf("an interrupted check was recorded: rejections=%d recorded=%v", rejections, rejected)
	}
	requireAbandoned(t, observer, host, probes[0], probeExit)
}

func TestSharedHost_ReapingAHostDuringASpawnStopsTheHostAndItsTerminal(t *testing.T) {
	t.Parallel()
	binary, root := sharedHostTestRoot(t, "attn-host-reap-spawn-")
	const daemon = "d-reap-spawn"
	host, _ := startHost(t, root, daemon, binary, 0)
	backend := &WorkerBackend{cfg: WorkerBackendConfig{DaemonInstanceID: daemon}}

	const inProgress = "spawn already in progress"
	spawn := func(attempts []launchcontract.PreparedLaunchAttempt) error {
		conn, err := backend.openSharedCall(context.Background(), incarnationOfHost(host).endpoint(), ptyhost.MethodSpawn,
			ptyhost.SpawnParams{SessionID: "spawning", Agent: "lifecycle-probe", CWD: root, Cols: 80, Rows: 24, Attempts: attempts}, nil)
		if err == nil {
			_ = conn.Close()
		}
		return err
	}
	slow := slices.Repeat([]launchcontract.PreparedLaunchAttempt{{
		Executable: filepath.Join(root, "no-such-executable"), Args: []string{"no-such-executable"}, Env: []string{}, CWD: root,
	}}, attemptsThatHoldASpawnOpen)
	slow = append(slow, launchcontract.PreparedLaunchAttempt{Executable: "/bin/cat", Args: []string{"/bin/cat"}, Env: []string{}, CWD: root})
	spawned := make(chan error, 1)
	go func() {
		err := spawn(slow)
		for err != nil && strings.Contains(err.Error(), inProgress) {
			err = spawn(slow)
		}
		spawned <- err
	}()
	for {
		err := spawn([]launchcontract.PreparedLaunchAttempt{})
		if err == nil {
			t.Fatal("a spawn with no attempts succeeded")
		}
		if strings.Contains(err.Error(), inProgress) {
			break
		}
		if !strings.Contains(err.Error(), "no prepared launch attempts") {
			t.Fatalf("the slow spawn finished before the reap could overlap it: %v", err)
		}
	}

	for _, result := range ptyhost.ReapDataDir(root) {
		if result.Outcome != procreap.ReapTerminated {
			t.Errorf("reap of host %s during a spawn: %s: %v", result.ID, result.Outcome, result.Err)
		}
	}
	<-spawned
	if left, _ := filepath.Glob(filepath.Join(ptyhost.RegistryDir(root, daemon), "*.json")); len(left) != 0 {
		t.Errorf("the host left terminals behind: %v", left)
	}
}

const attemptsThatHoldASpawnOpen = 1000

func TestSharedHost_ATerminalSpawnedWhileItsIDIsBeingRemovedStarts(t *testing.T) {
	t.Parallel()
	binary, root := sharedHostTestRoot(t, "pty-respawn-")
	backend, err := newTestBackend(t, WorkerBackendConfig{DataRoot: root, DaemonInstanceID: "d-respawn", BinaryPath: binary})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = backend.Shutdown(context.Background()) })
	ctx := context.Background()
	const id = harness.TerminalID("respawned")
	spawnAndAwait := func(marker, command string) {
		t.Helper()
		if err := backend.Spawn(ctx, SpawnOptions{ID: id, CWD: root, Agent: "lifecycle-probe", AgentArgv: []string{"/bin/sh", "-c", command}, Cols: 80, Rows: 24}); err != nil {
			t.Fatalf("Spawn(%s): %v", id, err)
		}
		_, stream, err := backend.Attach(ctx, id, marker)
		if err != nil {
			t.Fatal(err)
		}
		defer stream.Close()
		if err := backend.Input(ctx, id, []byte("go\n")); err != nil {
			t.Fatal(err)
		}
		waitForStreamText(t, stream, marker)
	}
	spawnAndAwait("__IGNORES_TERM__", `trap "" TERM; read line; printf "__IGNORES_%s__" TERM; while :; do read line; done`)
	if err := backend.Remove(ctx, id); err != nil {
		t.Fatal(err)
	}
	spawnAndAwait("__SECOND__", `read line; printf "__SEC%s__" OND; exec cat`)
	info, err := backend.SessionInfo(ctx, id)
	if err != nil {
		t.Fatal(err)
	}
	if !info.Running {
		t.Fatalf("second terminal info = %+v, want it running", info)
	}
}

func TestSharedHost_ALateEventOfAReplacedTerminalIsNotTheReplacements(t *testing.T) {
	t.Parallel()
	binary, root := sharedHostTestRoot(t, "attn-host-late-")
	backend, err := newTestBackend(t, WorkerBackendConfig{DataRoot: root, DaemonInstanceID: "d-late", BinaryPath: binary})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = backend.Shutdown(context.Background()) })
	ctx := context.Background()
	readerHeld, releaseReader := make(chan struct{}), make(chan struct{})
	readerIsHeld := sync.OnceFunc(func() { close(readerHeld) })
	letReaderGo := sync.OnceFunc(func() { close(releaseReader) })
	t.Cleanup(letReaderGo)
	var mu sync.Mutex
	var agentStates []string
	backend.SetStateHandler(func(id harness.TerminalID, state pty.Observation) {
		if state.Detail == "hold the reader" {
			readerIsHeld()
			<-releaseReader
		}
		if id == "agent" {
			mu.Lock()
			defer mu.Unlock()
			agentStates = append(agentStates, state.Detail)
		}
	})
	exits := make(chan ExitInfo, 64)
	backend.SetExitHandler(func(info ExitInfo) {
		if info.LifecycleID == "replacement" {
			exits <- info
		}
	})
	spawn := func(id harness.TerminalID, run, script string) Stream {
		t.Helper()
		if err := backend.Spawn(ctx, SpawnOptions{ID: id, LifecycleID: run, CWD: root, Agent: "lifecycle-probe", TitleSignals: harness.TitlesClaude, AgentArgv: []string{"/bin/sh", "-c", script}, Cols: 80, Rows: 24}); err != nil {
			t.Fatalf("Spawn(%s): %v", run, err)
		}
		_, stream, err := backend.Attach(ctx, id, run)
		if err != nil {
			t.Fatalf("Attach(%s): %v", run, err)
		}
		return stream
	}
	tell := func(id harness.TerminalID) {
		t.Helper()
		if err := backend.Input(ctx, id, []byte("go\n")); err != nil {
			t.Fatalf("Input(%s): %v", id, err)
		}
	}
	replaced := spawn("agent", "replaced", `read _; printf '\033]2;✳ replaced\007replaced-state-set\n'; exec cat`)
	defer replaced.Close()
	defer spawn("other", "other", `read _; printf '\033]2;✳ hold the reader\007'; exec cat`).Close()
	tell("other")
	<-readerHeld
	tell("agent")
	waitForStreamText(t, replaced, "replaced-state-set")
	if err := backend.Kill(ctx, "agent", syscall.SIGTERM); err != nil {
		t.Fatal(err)
	}
	if err := backend.Remove(ctx, "agent"); err != nil {
		t.Fatal(err)
	}
	defer spawn("agent", "replacement", `read _; printf '\033]2;✳ replacement\007'; exit 9`).Close()
	letReaderGo()
	tell("agent")

	if exit := <-exits; exit.ExitCode != 9 {
		t.Fatalf("the replacement exited %+v, want its own exit 9", exit)
	}
	mu.Lock()
	defer mu.Unlock()
	if slices.Contains(agentStates, "replaced") || !slices.Contains(agentStates, "replacement") {
		t.Fatalf("states reported after the reload = %q, want the replacement's and none of the terminal it replaced", agentStates)
	}
}
