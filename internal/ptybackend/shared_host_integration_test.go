package ptybackend

import (
	"bytes"
	"context"
	"encoding/base64"
	"encoding/hex"
	"fmt"
	"io"
	"os"
	"reflect"
	"slices"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/ptyhost"
)

func TestSharedHost_ReplacedSubscriberCannotDetachReplacement(t *testing.T) {
	t.Parallel()
	binary := os.Getenv("ATTN_TEST_PTY_HOST")
	if binary == "" {
		t.Skip("set ATTN_TEST_PTY_HOST to an attn-pty-host binary")
	}
	root, err := os.MkdirTemp("/tmp", "attn-rust-host-reattach-")
	if err != nil {
		t.Fatal(err)
	}
	defer os.RemoveAll(root)
	backend, err := newTestBackend(t, WorkerBackendConfig{
		DataRoot: root, DaemonInstanceID: "d-host-reattach", BinaryPath: binary,
	})
	if err != nil {
		t.Fatal(err)
	}
	if err := backend.Spawn(context.Background(), SpawnOptions{
		ID: "reattach", CWD: root, Agent: "reattach-probe",
		AgentArgv: []string{"/bin/cat"}, Cols: 80, Rows: 24,
	}); err != nil {
		t.Fatal(err)
	}
	hostPID := backend.WorkerPIDs(context.Background())["reattach"]
	defer func() {
		_ = syscall.Kill(hostPID, syscall.SIGTERM)
		_ = waitForPIDsGone(3*time.Second, hostPID)
	}()

	_, replaced, err := backend.Attach(context.Background(), "reattach", "frontend", AttachOptions{OmitReplay: true})
	if err != nil {
		t.Fatal(err)
	}
	_, current, err := backend.Attach(context.Background(), "reattach", "frontend", AttachOptions{OmitReplay: true})
	if err != nil {
		t.Fatal(err)
	}
	defer current.Close()
	_ = replaced.Close()

	if err := backend.Input(context.Background(), "reattach", []byte("__REATTACH_SURVIVED__\n")); err != nil {
		t.Fatal(err)
	}
	waitForStreamText(t, current, "__REATTACH_SURVIVED__")
	if err := backend.Remove(context.Background(), "reattach"); err != nil {
		t.Fatal(err)
	}
}

func TestSharedHost_ShellCloseHandlesIgnoredHangup(t *testing.T) {
	t.Parallel()
	binary := os.Getenv("ATTN_TEST_PTY_HOST")
	if binary == "" {
		t.Skip("set ATTN_TEST_PTY_HOST to an attn-pty-host binary")
	}
	root, err := os.MkdirTemp("/tmp", "pty-hangup-")
	if err != nil {
		t.Fatal(err)
	}
	defer os.RemoveAll(root)
	backend, err := newTestBackend(t, WorkerBackendConfig{DataRoot: root, DaemonInstanceID: "d-hangup", BinaryPath: binary})
	if err != nil {
		t.Fatal(err)
	}
	exited := make(chan ExitInfo, 1)
	backend.SetExitHandler(func(info ExitInfo) { exited <- info })
	if err := backend.Spawn(context.Background(), SpawnOptions{ID: "shell", CWD: root, Agent: "shell", Cols: 80, Rows: 24}); err != nil {
		t.Fatal(err)
	}
	pid := backend.WorkerPIDs(context.Background())["shell"]
	t.Cleanup(func() { _ = backend.Shutdown(context.Background()); _ = syscall.Kill(pid, syscall.SIGTERM) })
	_, stream, err := backend.Attach(context.Background(), "shell", "hangup")
	if err != nil {
		t.Fatal(err)
	}
	defer stream.Close()
	if err := backend.Input(context.Background(), "shell", []byte("exec /bin/sh -c 'trap \"\" HUP; trap \"exit 23\" TERM; printf \"__REA%s__\\n\" DY; while :; do read line || exit; done'\n")); err != nil {
		t.Fatal(err)
	}
	waitForStreamText(t, stream, "__READY__")
	if err := backend.Kill(context.Background(), "shell", syscall.SIGTERM); err != nil {
		t.Fatal(err)
	}
	select {
	case info := <-exited:
		if info.Signal != "" || info.ExitCode != 23 {
			t.Fatalf("shell exit = %+v, want its TERM trap to exit 23 despite ignored HUP", info)
		}
	case <-time.After(fakeagent.HangGuard):
		t.Fatal("missing shell exit notification")
	}
}

func TestSharedHost_CrashEvictsEverySessionAndRestartsCleanly(t *testing.T) {
	t.Parallel()
	binary := os.Getenv("ATTN_TEST_PTY_HOST")
	if binary == "" {
		t.Skip("set ATTN_TEST_PTY_HOST to an attn-pty-host binary")
	}
	root, err := os.MkdirTemp("/tmp", "attn-rust-host-crash-")
	if err != nil {
		t.Fatal(err)
	}
	defer os.RemoveAll(root)
	backend, err := newTestBackend(t, WorkerBackendConfig{
		DataRoot: root, DaemonInstanceID: "d-host-crash", BinaryPath: binary,
	})
	if err != nil {
		t.Fatal(err)
	}
	exits := make(chan ExitInfo, 4)
	backend.SetExitHandler(func(info ExitInfo) { exits <- info })

	for id, command := range map[string][]string{
		"exited-before-crash": {"/bin/cat"},
		"running-at-crash":    {"/bin/sh", "-c", "trap '' HUP; read go; printf '__HANG%s__\\n' UP_IGNORED; exec /bin/sleep 100000"},
	} {
		if err := backend.Spawn(context.Background(), SpawnOptions{
			ID: harness.TerminalID(id), CWD: root, Agent: "crash-probe", AgentArgv: command, Cols: 80, Rows: 24,
		}); err != nil {
			t.Fatalf("Spawn(%s): %v", id, err)
		}
	}
	oldHostPID := backend.WorkerPIDs(context.Background())["running-at-crash"]
	runningInfo, err := backend.SessionInfo(context.Background(), "running-at-crash")
	if err != nil {
		t.Fatal(err)
	}
	exitedInfo, err := backend.SessionInfo(context.Background(), "exited-before-crash")
	if err != nil {
		t.Fatal(err)
	}
	defer func() {
		_ = backend.Shutdown(context.Background())
		_ = syscall.Kill(oldHostPID, syscall.SIGKILL)
		_ = syscall.Kill(-runningInfo.PID, syscall.SIGKILL)
		_ = syscall.Kill(-exitedInfo.PID, syscall.SIGKILL)
	}()

	if err := syscall.Kill(-exitedInfo.PID, syscall.SIGTERM); err != nil {
		t.Fatalf("terminate pre-crash child: %v", err)
	}
	waitForSessionExit(t, backend, ptyhost.LogPath(root, "d-host-crash"), "exited-before-crash")
	waitForExitInfo(t, exits, "exited-before-crash", func(info ExitInfo) bool {
		return info.Signal == "SIGTERM"
	})
	_, running, err := backend.Attach(context.Background(), "running-at-crash", "crash-hangup")
	if err != nil {
		t.Fatal(err)
	}
	if err := backend.Input(context.Background(), "running-at-crash", []byte("go\n")); err != nil {
		t.Fatal(err)
	}
	waitForStreamText(t, running, "__HANGUP_IGNORED__")
	running.Close()
	if err := syscall.Kill(oldHostPID, syscall.SIGKILL); err != nil {
		t.Fatalf("kill shared host: %v", err)
	}
	waitForExitInfo(t, exits, "running-at-crash", func(info ExitInfo) bool {
		return info.Signal == "worker_unreachable"
	})
	waitForSessionIDs(t, backend, nil)
	if !waitForPIDsGone(fakeagent.HangGuard, runningInfo.PID) {
		t.Fatalf("child %d that ignores the hangup outlived its crashed host", runningInfo.PID)
	}

	if err := backend.Spawn(context.Background(), SpawnOptions{
		ID: "after-crash", CWD: root, Agent: "crash-probe",
		AgentArgv: []string{"/bin/cat"}, Cols: 80, Rows: 24,
	}); err != nil {
		t.Fatalf("Spawn(after-crash): %v", err)
	}
	newHostPID := backend.WorkerPIDs(context.Background())["after-crash"]
	defer func() {
		_ = syscall.Kill(newHostPID, syscall.SIGTERM)
		_ = waitForPIDsGone(3*time.Second, newHostPID)
	}()
	if newHostPID <= 0 || newHostPID == oldHostPID {
		t.Fatalf("restarted host pid = %d, old = %d", newHostPID, oldHostPID)
	}
	_, stream, err := backend.Attach(context.Background(), "after-crash", "crash-restart")
	if err != nil {
		t.Fatal(err)
	}
	defer stream.Close()
	if err := backend.Input(context.Background(), "after-crash", []byte("__AFTER_CRASH__\n")); err != nil {
		t.Fatal(err)
	}
	waitForStreamText(t, stream, "__AFTER_CRASH__")
	if err := backend.Remove(context.Background(), "after-crash"); err != nil {
		t.Fatal(err)
	}
}

func TestSharedHost_FailedExecLeavesOtherSessionsHealthy(t *testing.T) {
	t.Parallel()
	binary := os.Getenv("ATTN_TEST_PTY_HOST")
	if binary == "" {
		t.Skip("set ATTN_TEST_PTY_HOST to an attn-pty-host binary")
	}
	root, err := os.MkdirTemp("/tmp", "attn-rust-host-exec-failure-")
	if err != nil {
		t.Fatal(err)
	}
	defer os.RemoveAll(root)
	backend, err := newTestBackend(t, WorkerBackendConfig{
		DataRoot: root, DaemonInstanceID: "d-host-exec-failure", BinaryPath: binary,
	})
	if err != nil {
		t.Fatal(err)
	}
	if err := backend.Spawn(context.Background(), SpawnOptions{
		ID: "healthy-before-failure", CWD: root, Agent: "exec-failure-probe",
		AgentArgv: []string{"/bin/cat"}, Cols: 80, Rows: 24,
	}); err != nil {
		t.Fatal(err)
	}
	hostPID := backend.WorkerPIDs(context.Background())["healthy-before-failure"]
	defer func() {
		_ = backend.Shutdown(context.Background())
		_ = syscall.Kill(hostPID, syscall.SIGTERM)
		_ = waitForPIDsGone(3*time.Second, hostPID)
	}()

	err = backend.Spawn(context.Background(), SpawnOptions{
		ID: "failed-exec", CWD: root, Agent: "exec-failure-probe",
		AgentArgv: []string{"/definitely/missing/attn-pty-host-test"}, Cols: 80, Rows: 24,
	})
	if err == nil {
		t.Fatal("Spawn(failed-exec) succeeded")
	}
	if ids := backend.TerminalIDs(context.Background()); !reflect.DeepEqual(ids, []harness.TerminalID{"healthy-before-failure"}) {
		t.Fatalf("session ids after failed exec = %v", ids)
	}
	registryPath := ptyhost.SessionRegistryPath(root, "d-host-exec-failure", "failed-exec")
	if _, statErr := os.Stat(registryPath); !os.IsNotExist(statErr) {
		t.Fatalf("failed session registry stat error = %v, want not exist", statErr)
	}

	_, stream, err := backend.Attach(context.Background(), "healthy-before-failure", "exec-failure-health")
	if err != nil {
		hostLog, _ := os.ReadFile(ptyhost.LogPath(root, "d-host-exec-failure"))
		t.Fatalf("Attach after failed exec: %v\nhost log:\n%s", err, hostLog)
	}
	defer stream.Close()
	if err := backend.Input(context.Background(), "healthy-before-failure", []byte("__SURVIVED_EXEC_FAILURE__\n")); err != nil {
		t.Fatal(err)
	}
	waitForStreamText(t, stream, "__SURVIVED_EXEC_FAILURE__")
	if got := backend.WorkerPIDs(context.Background())["healthy-before-failure"]; got != hostPID {
		t.Fatalf("host pid after failed exec = %d, want %d", got, hostPID)
	}
	if err := backend.Remove(context.Background(), "healthy-before-failure"); err != nil {
		t.Fatal(err)
	}
}

func TestSharedHost_ADamagedPictureLeavesEveryTerminalRunning(t *testing.T) {
	t.Parallel()
	binary, root := sharedHostTestRoot(t, "attn-host-picture-")
	stopHostsAtCleanup(t, root)
	backend, err := NewSharedHost(WorkerBackendConfig{DataRoot: root, DaemonInstanceID: "d-host-picture", BinaryPath: binary})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = backend.Shutdown(context.Background()) })
	pictureWithAFourBytePalette, err := hex.DecodeString("89504e470d0a1a0a0000000d494844520000000100000001080300000028cb34bb00000004504c544500000000b4a3ae7a0000000d494441547801010200fdff0000000200017e050dd20000000049454e44ae426082")
	if err != nil {
		t.Fatal(err)
	}
	payload := kittyPayloadFile(t, "\x1b_Ga=T,f=100,i=7,q=2;"+base64.StdEncoding.EncodeToString(pictureWithAFourBytePalette)+"\x1b\\")
	streams := map[harness.TerminalID]Stream{}
	for id, command := range map[harness.TerminalID][]string{
		"neighbour": {"/bin/cat"},
		"painter":   {"/bin/sh", "-c", "read go; cat '" + payload + "'; printf '__PAIN%s__\\n' TED; exec cat"},
	} {
		if err := backend.Spawn(context.Background(), SpawnOptions{ID: id, CWD: root, Agent: "picture-probe", AgentArgv: command, Cols: 80, Rows: 24}); err != nil {
			t.Fatal(err)
		}
		_, stream, err := backend.Attach(context.Background(), id, "picture", AttachOptions{OmitReplay: true})
		if err != nil {
			t.Fatal(err)
		}
		defer stream.Close()
		streams[id] = stream
	}
	if err := backend.Input(context.Background(), "painter", []byte("go\n")); err != nil {
		t.Fatal(err)
	}
	waitForStreamText(t, streams["painter"], "__PAINTED__")
	if err := backend.Input(context.Background(), "neighbour", []byte("__STILL_HERE__\n")); err != nil {
		t.Fatal(err)
	}
	waitForStreamText(t, streams["neighbour"], "__STILL_HERE__")
}

func TestSharedHost_BlockedTerminationDoesNotBlockAnotherSession(t *testing.T) {
	t.Parallel()
	binary := os.Getenv("ATTN_TEST_PTY_HOST")
	if binary == "" {
		t.Skip("set ATTN_TEST_PTY_HOST to an attn-pty-host binary")
	}
	root, err := os.MkdirTemp("/tmp", "attn-rust-host-fairness-")
	if err != nil {
		t.Fatal(err)
	}
	defer os.RemoveAll(root)
	backend, err := newTestBackend(t, WorkerBackendConfig{
		DataRoot: root, DaemonInstanceID: "d-host-fairness", BinaryPath: binary,
	})
	if err != nil {
		t.Fatal(err)
	}
	if err := backend.Spawn(context.Background(), SpawnOptions{
		ID: "slow-stop", CWD: root, Agent: "fairness-probe",
		AgentArgv: []string{"/bin/sh", "-c", `trap 'printf "__TERM_RECEIVED__\n"; trap "" TERM HUP; while :; do read hold || true; done' TERM; read start; printf "__READY__\n"; while :; do read hold || true; done`},
		Cols:      80,
		Rows:      24,
	}); err != nil {
		t.Fatal(err)
	}
	if err := backend.Spawn(context.Background(), SpawnOptions{
		ID: "responsive", CWD: root, Agent: "fairness-probe",
		AgentArgv: []string{"/bin/cat"}, Cols: 80, Rows: 24,
	}); err != nil {
		t.Fatal(err)
	}
	hostPID := backend.WorkerPIDs(context.Background())["slow-stop"]
	defer func() {
		_ = backend.Shutdown(context.Background())
		_ = syscall.Kill(hostPID, syscall.SIGTERM)
		_ = waitForPIDsGone(3*time.Second, hostPID)
	}()
	_, slowStream, err := backend.Attach(context.Background(), "slow-stop", "fairness-slow", AttachOptions{OmitReplay: true})
	if err != nil {
		t.Fatal(err)
	}
	defer slowStream.Close()
	if err := backend.Input(context.Background(), "slow-stop", []byte("start\n")); err != nil {
		t.Fatal(err)
	}
	waitForStreamText(t, slowStream, "__READY__")
	slowInfo, err := backend.SessionInfo(context.Background(), "slow-stop")
	if err != nil {
		t.Fatal(err)
	}
	_, stream, err := backend.Attach(context.Background(), "responsive", "fairness-fast")
	if err != nil {
		t.Fatal(err)
	}
	defer stream.Close()

	killDone := make(chan error, 1)
	go func() { killDone <- backend.Kill(context.Background(), "slow-stop", syscall.SIGTERM) }()
	waitForStreamText(t, slowStream, "__TERM_RECEIVED__")

	inputCtx, cancelInput := context.WithTimeout(context.Background(), time.Second)
	err = backend.Input(inputCtx, "responsive", []byte("__STILL_RESPONSIVE__\n"))
	cancelInput()
	if err != nil {
		t.Fatal(err)
	}
	waitForStreamText(t, stream, "__STILL_RESPONSIVE__")
	if err := syscall.Kill(-slowInfo.PID, syscall.SIGKILL); err != nil {
		t.Fatalf("kill slow test process group: %v", err)
	}
	select {
	case err := <-killDone:
		if err != nil {
			t.Fatalf("termination call: %v", err)
		}
	case <-time.After(fakeagent.HangGuard):
		t.Fatal("termination call did not observe the child exit")
	}
}

func TestSharedHost_TerminalQueriesUseTheHostModel(t *testing.T) {
	if os.Getenv("ATTN_SHARED_QUERY_HELPER") == "1" {
		_, _ = os.Stdout.Write([]byte("\x1b[3;7H\x1b[6n\x1b[0c"))
		reply := make([]byte, len("\x1b[3;7R\x1b[?1;2c"))
		if _, err := io.ReadFull(os.Stdin, reply); err != nil {
			os.Exit(2)
		}
		_, _ = fmt.Fprintf(os.Stdout, "__QUERY_REPLY_%x__", reply)
		os.Exit(0)
	}
	binary := os.Getenv("ATTN_TEST_PTY_HOST")
	if binary == "" {
		t.Skip("set ATTN_TEST_PTY_HOST to an attn-pty-host binary")
	}
	root, err := os.MkdirTemp("/tmp", "attn-rust-host-query-")
	if err != nil {
		t.Fatal(err)
	}
	defer os.RemoveAll(root)
	backend, err := newTestBackend(t, WorkerBackendConfig{
		DataRoot: root, DaemonInstanceID: "d-host-query", BinaryPath: binary,
	})
	if err != nil {
		t.Fatal(err)
	}
	if err := backend.Spawn(context.Background(), SpawnOptions{
		ID:    "shared-query",
		CWD:   t.TempDir(),
		Agent: "probe-query",
		AgentArgv: []string{
			"/bin/sh", "-c", "read release; stty raw -echo; exec \"$1\" -test.run=TestSharedHost_TerminalQueriesUseTheHostModel", "query-helper", os.Args[0],
		},
		AgentEnv: []string{"ATTN_SHARED_QUERY_HELPER=1"},
		Cols:     40,
		Rows:     12,
	}); err != nil {
		t.Fatal(err)
	}
	hostPID := backend.WorkerPIDs(context.Background())["shared-query"]
	defer func() {
		_ = syscall.Kill(hostPID, syscall.SIGTERM)
		_ = waitForPIDsGone(3*time.Second, hostPID)
	}()
	_, stream, err := backend.Attach(context.Background(), "shared-query", "query-sub")
	if err != nil {
		t.Fatal(err)
	}
	defer stream.Close()
	if err := backend.Input(context.Background(), "shared-query", []byte("\n")); err != nil {
		t.Fatal(err)
	}
	want := "__QUERY_REPLY_1b5b333b37521b5b3f313b3263__"
	waitForStreamText(t, stream, want)
}

func TestSharedHost_AttachCarriesCommandBlocks(t *testing.T) {
	t.Parallel()
	binary := os.Getenv("ATTN_TEST_PTY_HOST")
	if binary == "" {
		t.Skip("set ATTN_TEST_PTY_HOST to an attn-pty-host binary")
	}
	root, err := os.MkdirTemp("/tmp", "attn-rust-host-blocks-")
	if err != nil {
		t.Fatal(err)
	}
	defer os.RemoveAll(root)
	backend, err := newTestBackend(t, WorkerBackendConfig{
		DataRoot: root, DaemonInstanceID: "d-host-blocks", BinaryPath: binary,
	})
	if err != nil {
		t.Fatal(err)
	}
	payload := "\x1b]133;A\x07$ \x1b]133;B\x07echo hi\x1b]133;C;cmdline_url=echo%20hi\x07\r\nhi\r\n\x1b]133;D;0\x07__BLOCK_DONE__"
	path := kittyPayloadFile(t, payload)
	if err := backend.Spawn(context.Background(), SpawnOptions{
		ID:        "shared-blocks",
		CWD:       t.TempDir(),
		Agent:     "probe-blocks",
		AgentArgv: []string{"/bin/sh", "-c", "read release; cat " + path + "; read hold"},
		Cols:      40,
		Rows:      12,
	}); err != nil {
		t.Fatal(err)
	}
	hostPID := backend.WorkerPIDs(context.Background())["shared-blocks"]
	defer func() {
		_ = syscall.Kill(hostPID, syscall.SIGTERM)
		_ = waitForPIDsGone(3*time.Second, hostPID)
	}()
	_, live, err := backend.Attach(context.Background(), "shared-blocks", "blocks-live")
	if err != nil {
		t.Fatal(err)
	}
	if err := backend.Input(context.Background(), "shared-blocks", []byte("\n")); err != nil {
		t.Fatal(err)
	}
	waitForStreamText(t, live, "__BLOCK_DONE__")
	_ = live.Close()
	info, replay, err := backend.Attach(context.Background(), "shared-blocks", "blocks-replay")
	if err != nil {
		t.Fatal(err)
	}
	defer replay.Close()
	if len(info.GhosttyBlocks) != 1 {
		t.Fatalf("blocks = %+v, want one completed command", info.GhosttyBlocks)
	}
	block := info.GhosttyBlocks[0]
	if block.Command == nil || *block.Command != "echo hi" || block.ExitCode == nil || *block.ExitCode != 0 {
		t.Fatalf("block = %+v, want echo hi with exit 0", block)
	}
}

func waitForStreamText(t *testing.T, stream Stream, want string) OutputEvent {
	t.Helper()
	deadline := time.After(fakeagent.HangGuard)
	var output bytes.Buffer
	for {
		select {
		case event := <-stream.Events():
			if event.Kind != OutputEventKindOutput {
				continue
			}
			output.Write(event.Data)
			if strings.Contains(output.String(), want) {
				return event
			}
		case <-deadline:
			t.Fatalf("output = %q, want %q", output.String(), want)
		}
	}
}

func waitForExitInfo(t *testing.T, exits <-chan ExitInfo, id harness.TerminalID, matches func(ExitInfo) bool) {
	t.Helper()
	deadline := time.After(fakeagent.HangGuard)
	for {
		select {
		case info := <-exits:
			if info.ID == id && matches(info) {
				return
			}
		case <-deadline:
			t.Fatalf("did not receive matching exit for %s", id)
		}
	}
}

func waitForSessionIDs(t *testing.T, backend testBackend, want []harness.TerminalID) {
	t.Helper()
	deadline := time.Now().Add(8 * time.Second)
	for time.Now().Before(deadline) {
		ids := backend.TerminalIDs(context.Background())
		slices.Sort(ids)
		if len(ids) == 0 && len(want) == 0 || reflect.DeepEqual(ids, want) {
			return
		}
		time.Sleep(10 * time.Millisecond)
	}
	t.Fatalf("session ids = %v, want %v", backend.TerminalIDs(context.Background()), want)
}

func waitForSessionExit(t *testing.T, backend testBackend, hostLogPath, id string) {
	t.Helper()
	deadline := time.Now().Add(8 * time.Second)
	for time.Now().Before(deadline) {
		info, err := backend.SessionInfo(context.Background(), harness.TerminalID(id))
		if err == nil && !info.Running {
			return
		}
		time.Sleep(10 * time.Millisecond)
	}
	hostLog, _ := os.ReadFile(hostLogPath)
	info, infoErr := backend.SessionInfo(context.Background(), harness.TerminalID(id))
	t.Fatalf("session %s did not exit: info=%+v err=%v\nhost log:\n%s", id, info, infoErr, hostLog)
}
