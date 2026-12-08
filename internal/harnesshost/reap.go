package harnesshost

import (
	"context"
	"errors"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/procreap"
	"github.com/victorarias/attn/internal/ptyhost"
)

// ReapDataDir shuts down every harness host a data dir's daemons started, and every agent on them.
func ReapDataDir(dataDir string) []procreap.ReapResult {
	paths, _ := filepath.Glob(filepath.Join(dataDir, "harness-hosts", "*", "hosts", "*.json"))
	var results []procreap.ReapResult
	for _, path := range paths {
		result := procreap.ReapResult{Path: path, ID: filepath.Base(path)}
		entry, err := ptyhost.ReadHostRegistry(path)
		switch {
		case err != nil:
			result.Outcome, result.Err = procreap.ReapUnreadable, err
		case entry.HostPID <= 0:
			result.Outcome, result.Err = procreap.ReapUnreadable, errors.New("missing host PID")
		case !procreap.ProcessAlive(entry.HostPID):
			result.PID, result.Outcome = entry.HostPID, procreap.ReapAlreadyGone
		default:
			result.PID = entry.HostPID
			result.Outcome, result.Err = shutdown(dataDir, path, entry)
		}
		results = append(results, result)
	}
	return results
}

func shutdown(dataDir, path string, entry ptyhost.HostRegistry) (procreap.ReapOutcome, error) {
	hosts := New(Config{DataRoot: dataDir, DaemonInstanceID: entry.DaemonInstanceID})
	defer hosts.Close()
	if filepath.Dir(path) != hostsDir(hosts.root()) {
		return procreap.ReapUnidentified, errors.New("harness host registry is outside its daemon's folder")
	}
	ctx, cancel := context.WithTimeout(context.Background(), callTimeout)
	defer cancel()
	host, err := hosts.Find(strings.TrimSuffix(filepath.Base(path), ".json"))
	if err != nil {
		return procreap.ReapUnidentified, err
	}
	if _, err := host.Info(ctx); err != nil {
		return procreap.ReapUnidentified, err
	}
	if err := host.Shutdown(ctx); err != nil {
		return procreap.ReapUnidentified, err
	}
	if !waitGone(entry.HostPID) {
		return procreap.ReapSurvived, errors.New("harness host accepted shutdown but did not exit")
	}
	return procreap.ReapTerminated, nil
}

func waitGone(pid int) bool {
	deadline := time.NewTimer(callTimeout)
	defer deadline.Stop()
	tick := time.NewTicker(20 * time.Millisecond)
	defer tick.Stop()
	for procreap.ProcessAlive(pid) {
		select {
		case <-tick.C:
		case <-deadline.C:
			return !procreap.ProcessAlive(pid)
		}
	}
	return true
}

// RunningHostPIDs lists harness hosts that run from dataDir, whether or not a registry names them.
func RunningHostPIDs(dataDir string) ([]int, error) {
	out, err := exec.Command("ps", "-axww", "-o", "pid=,command=").Output()
	if err != nil {
		return nil, err
	}
	marker := "--host-registry-path " + filepath.Join(dataDir, "harness-hosts") + string(filepath.Separator)
	var pids []int
	for _, line := range strings.Split(string(out), "\n") {
		if !strings.Contains(line, Flag) || !strings.Contains(line, marker) {
			continue
		}
		if pid, err := strconv.Atoi(strings.Fields(line)[0]); err == nil {
			pids = append(pids, pid)
		}
	}
	return pids, nil
}
