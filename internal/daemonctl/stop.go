package daemonctl

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"time"
)

const (
	stopSigtermWait = 5 * time.Second
	stopSigkillWait = 2 * time.Second
)

const NonDaemonHolderSentinel = "non-daemon-holder"

var (
	flockFn           = syscall.Flock
	pidHoldsPIDFileFn = pidHoldsPIDFile
	installedUnitFn   = installedHomeUnitFor
	stopHomeUnitFn    = stopHomeUnit
)

type StopResult struct {
	Stopped     bool
	Forced      bool
	PID         int
	Note        string
	StopNoteErr error
}

func Stop(pidPath, reason string) (StopResult, error) {
	unit, hasUnit := installedUnitFn(filepath.Dir(pidPath))
	lockFile, err := os.OpenFile(pidPath, os.O_RDWR, 0)
	if os.IsNotExist(err) {
		if hasUnit {
			if stopErr := stopHomeUnitFn(unit); stopErr != nil {
				return StopResult{}, stopErr
			}
		}
		return StopResult{Note: "not running (no pid file)"}, nil
	}
	if err != nil {
		return StopResult{}, fmt.Errorf("could not open pid file: %w", err)
	}
	if flockErr := flockFn(int(lockFile.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); flockErr == nil {
		_ = syscall.Flock(int(lockFile.Fd()), syscall.LOCK_UN)
		lockFile.Close()
		if hasUnit {
			if stopErr := stopHomeUnitFn(unit); stopErr != nil {
				return StopResult{}, stopErr
			}
		}
		return StopResult{Note: "not running (stale pid file)"}, nil
	} else if !errors.Is(flockErr, syscall.EWOULDBLOCK) {
		lockFile.Close()
		return StopResult{}, fmt.Errorf("cannot determine daemon state: %w", flockErr)
	}
	lockFile.Close()

	data, err := os.ReadFile(pidPath)
	if err != nil {
		return StopResult{}, fmt.Errorf("could not read pid file: %w", err)
	}
	pidText := strings.TrimSpace(string(data))
	if pidText == NonDaemonHolderSentinel {
		return StopResult{Note: "not running (daemon lock held by another attn process, e.g. a database restore in progress)"}, nil
	}
	pid, err := strconv.Atoi(pidText)
	if err != nil || pid <= 0 {
		return StopResult{}, fmt.Errorf("malformed pid file %q", pidText)
	}
	if pid == os.Getpid() || pid == os.Getppid() {
		return StopResult{}, fmt.Errorf("refusing to stop pid %d: it is this command's own process tree", pid)
	}
	holds, err := pidHoldsPIDFileFn(pid, pidPath)
	if err != nil {
		return StopResult{}, fmt.Errorf("could not verify pid %d holds the daemon lock: %w", pid, err)
	}
	if !holds {
		return StopResult{Note: fmt.Sprintf("not running (pid %d does not hold the daemon lock — if a daemon is starting up right now, retry in a moment)", pid)}, nil
	}
	noteErr := WriteStopNote(pidPath, pid, reason)
	if hasUnit {
		if err := stopHomeUnitFn(unit); err != nil {
			return StopResult{}, err
		}
		if err := syscall.Kill(pid, 0); err == syscall.ESRCH {
			return StopResult{Stopped: true, PID: pid, StopNoteErr: noteErr}, nil
		}
	}
	if err := syscall.Kill(pid, syscall.SIGTERM); err != nil {
		if err == syscall.ESRCH {
			return StopResult{Note: "not running (stale pid file)"}, RemoveStopNote(pidPath)
		}
		return StopResult{}, fmt.Errorf("SIGTERM pid %d failed: %w", pid, err)
	}
	if processGoneWithin(pid, stopSigtermWait) {
		return StopResult{Stopped: true, PID: pid, StopNoteErr: noteErr}, nil
	}
	_ = syscall.Kill(pid, syscall.SIGKILL)
	if processGoneWithin(pid, stopSigkillWait) {
		return StopResult{Stopped: true, Forced: true, PID: pid, StopNoteErr: noteErr}, nil
	}
	return StopResult{}, fmt.Errorf("pid %d did not exit after SIGKILL", pid)
}

func processGoneWithin(pid int, timeout time.Duration) bool {
	deadline := time.Now().Add(timeout)
	for {
		if err := syscall.Kill(pid, 0); err == syscall.ESRCH {
			return true
		}
		if time.Now().After(deadline) {
			return false
		}
		time.Sleep(50 * time.Millisecond)
	}
}
