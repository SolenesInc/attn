package daemonctl

import (
	"bufio"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"testing"
)

func isAlive(pid int) bool {
	err := syscall.Kill(pid, 0)
	return err == nil || err == syscall.EPERM
}

func TestStop_NonContentionFlockErrorFailsClosed(t *testing.T) {
	dir := t.TempDir()
	pidPath := filepath.Join(dir, "attn.pid")

	helper := exec.Command("sleep", "30")
	if err := helper.Start(); err != nil {
		t.Fatalf("start sleep helper: %v", err)
	}
	t.Cleanup(func() {
		_ = helper.Process.Kill()
		_, _ = helper.Process.Wait()
	})
	if err := os.WriteFile(pidPath, []byte(strconv.Itoa(helper.Process.Pid)), 0644); err != nil {
		t.Fatalf("write pid file: %v", err)
	}

	originalFlockFn := flockFn
	flockFn = func(fd int, how int) error {
		return syscall.ENOLCK
	}
	t.Cleanup(func() { flockFn = originalFlockFn })

	result, err := Stop(pidPath, "stop")
	if err == nil {
		t.Fatalf("Stop() = %+v, err = nil, want an indeterminate-state error", result)
	}
	if !strings.Contains(err.Error(), "cannot determine daemon state") {
		t.Fatalf("Stop() error = %v, want it to mention the indeterminate-state message", err)
	}
	if result.Stopped {
		t.Fatalf("Stop() = %+v, want Stopped=false", result)
	}
	if !isAlive(helper.Process.Pid) {
		t.Fatal("helper process is gone: Stop() signaled a pid on an inconclusive flock result")
	}
}

func TestStopHelperLockPID(t *testing.T) {
	pidPath := os.Getenv("ATTN_TEST_HOLD_PID_PATH")
	if pidPath == "" {
		return
	}
	f, err := os.OpenFile(pidPath, os.O_CREATE|os.O_RDWR, 0o600)
	if err != nil {
		os.Exit(2)
	}
	if err := syscall.Flock(int(f.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
		os.Exit(3)
	}
	if err := f.Truncate(0); err != nil {
		os.Exit(4)
	}
	if _, err := f.WriteAt([]byte(strconv.Itoa(os.Getpid())), 0); err != nil {
		os.Exit(5)
	}
	fmt.Println("ready")
	select {}
}

func startLockedHelper(t *testing.T, pidPath string) *exec.Cmd {
	t.Helper()
	cmd := exec.Command(os.Args[0], "-test.run=^TestStopHelperLockPID$")
	cmd.Env = append(os.Environ(), "ATTN_TEST_HOLD_PID_PATH="+pidPath)
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		_ = cmd.Process.Kill()
		_, _ = cmd.Process.Wait()
	})
	line, err := bufio.NewReader(stdout).ReadString('\n')
	if err != nil || strings.TrimSpace(line) != "ready" {
		t.Fatalf("lock helper failed to report ready: %q, %v", line, err)
	}
	return cmd
}

func TestStopUsesInstalledHomeUnit(t *testing.T) {
	t.Run("stops via systemd unit without sending SIGTERM when unit stops process", func(t *testing.T) {
		dir := t.TempDir()
		pidPath := filepath.Join(dir, "attn.pid")
		helper := startLockedHelper(t, pidPath)

		origInstalled, origStop, origHolds := installedUnitFn, stopHomeUnitFn, pidHoldsPIDFileFn
		t.Cleanup(func() { installedUnitFn, stopHomeUnitFn, pidHoldsPIDFileFn = origInstalled, origStop, origHolds })
		pidHoldsPIDFileFn = func(pid int, path string) (bool, error) { return pid == helper.Process.Pid && path == pidPath, nil }

		var stoppedUnit string
		installedUnitFn = func(dataDir string) (string, bool) {
			if dataDir == dir {
				return "attn.service", true
			}
			return "", false
		}
		stopHomeUnitFn = func(unit string) error {
			stoppedUnit = unit
			_ = helper.Process.Kill()
			_, _ = helper.Process.Wait()
			return nil
		}

		res, err := Stop(pidPath, "stop")
		if err != nil {
			t.Fatalf("Stop() error = %v", err)
		}
		if stoppedUnit != "attn.service" {
			t.Fatalf("stoppedUnit = %q, want attn.service", stoppedUnit)
		}
		if !res.Stopped || res.PID != helper.Process.Pid || res.Forced {
			t.Fatalf("Stop() = %+v, want Stopped=true PID=%d Forced=false", res, helper.Process.Pid)
		}
	})

	t.Run("fails closed without signaling pid when systemctl stop fails", func(t *testing.T) {
		dir := t.TempDir()
		pidPath := filepath.Join(dir, "attn.pid")
		helper := startLockedHelper(t, pidPath)

		origInstalled, origStop, origHolds := installedUnitFn, stopHomeUnitFn, pidHoldsPIDFileFn
		t.Cleanup(func() { installedUnitFn, stopHomeUnitFn, pidHoldsPIDFileFn = origInstalled, origStop, origHolds })
		pidHoldsPIDFileFn = func(pid int, path string) (bool, error) { return pid == helper.Process.Pid && path == pidPath, nil }

		installedUnitFn = func(string) (string, bool) { return "attn.service", true }
		stopHomeUnitFn = func(string) error { return errors.New("systemd bus unavailable") }

		res, err := Stop(pidPath, "stop")
		if err == nil || !strings.Contains(err.Error(), "systemd bus unavailable") {
			t.Fatalf("Stop() = %+v, %v; want systemd error", res, err)
		}
		if !isAlive(helper.Process.Pid) {
			t.Fatal("helper process died even though systemctl stop failed")
		}
	})

	t.Run("falls back to SIGTERM when daemon runs outside systemd unit", func(t *testing.T) {
		dir := t.TempDir()
		pidPath := filepath.Join(dir, "attn.pid")
		helper := startLockedHelper(t, pidPath)

		origInstalled, origStop, origHolds := installedUnitFn, stopHomeUnitFn, pidHoldsPIDFileFn
		t.Cleanup(func() { installedUnitFn, stopHomeUnitFn, pidHoldsPIDFileFn = origInstalled, origStop, origHolds })
		pidHoldsPIDFileFn = func(pid int, path string) (bool, error) { return pid == helper.Process.Pid && path == pidPath, nil }

		var stoppedUnit string
		installedUnitFn = func(string) (string, bool) { return "attn.service", true }
		stopHomeUnitFn = func(unit string) error {
			stoppedUnit = unit
			return nil
		}

		done := make(chan error, 1)
		go func() { done <- helper.Wait() }()

		res, err := Stop(pidPath, "stop")
		if err != nil {
			t.Fatalf("Stop() error = %v", err)
		}
		<-done
		if stoppedUnit != "attn.service" {
			t.Fatalf("stoppedUnit = %q, want attn.service", stoppedUnit)
		}
		if !res.Stopped || res.PID != helper.Process.Pid {
			t.Fatalf("Stop() = %+v, want Stopped=true PID=%d", res, helper.Process.Pid)
		}
	})

	t.Run("stops installed unit even when no pid file exists", func(t *testing.T) {
		dir := t.TempDir()
		pidPath := filepath.Join(dir, "attn.pid")

		origInstalled, origStop := installedUnitFn, stopHomeUnitFn
		t.Cleanup(func() { installedUnitFn, stopHomeUnitFn = origInstalled, origStop })

		var stoppedUnit string
		installedUnitFn = func(string) (string, bool) { return "attn.service", true }
		stopHomeUnitFn = func(unit string) error {
			stoppedUnit = unit
			return nil
		}

		res, err := Stop(pidPath, "stop")
		if err != nil {
			t.Fatalf("Stop() error = %v", err)
		}
		if stoppedUnit != "attn.service" {
			t.Fatalf("stoppedUnit = %q, want attn.service", stoppedUnit)
		}
		if res.Stopped {
			t.Fatalf("Stop() = %+v, want Stopped=false", res)
		}
	})
}
