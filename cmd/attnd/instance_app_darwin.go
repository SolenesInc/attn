package main

import (
	"errors"
	"fmt"
	"os/exec"
	"strconv"
	"strings"
)

func processExecutable(pid int) (string, error) {
	out, err := exec.Command("ps", "-ww", "-p", strconv.Itoa(pid), "-o", "comm=").Output()
	if err != nil {
		return "", fmt.Errorf("ps -p %d: %w", pid, err)
	}
	path := strings.TrimSpace(string(out))
	if path == "" {
		return "", fmt.Errorf("ps -p %d named no executable", pid)
	}
	return path, nil
}

func requestAppQuit(bundleID string) bool {
	_ = exec.Command("osascript", "-e", fmt.Sprintf("tell application id %q to quit", bundleID)).Run()
	return true
}

func stopAppWithoutPIDFile(r instanceResolved, pidPath string) (string, error) {
	if !fileExists(r.AppPath) {
		return "not running (not installed, no " + pidPath + ")", nil
	}
	running, err := appIsRunning(r.BundleID)
	if err != nil {
		return "", fmt.Errorf("%s wrote no %s and LaunchServices would not say whether it runs (%v); quit it yourself and re-run", r.AppPath, pidPath, err)
	}
	if !running {
		return "not running (no " + pidPath + ")", nil
	}
	requestAppQuit(r.BundleID)
	gone := waitUntil(appStopQuitWait, func() bool {
		running, err := appIsRunning(r.BundleID)
		return err == nil && !running
	})
	if !gone {
		return "", fmt.Errorf("asked %s to quit and it was still running %s later (it wrote no %s to wait on); quit it yourself and re-run", r.BundleID, appStopQuitWait, pidPath)
	}
	return "quit " + r.BundleID, nil
}

// osascriptUnknownApplication is the error osascript gives for a bundle id
// LaunchServices never registered, as a bundle that was never opened is. A
// running app is registered, so that bundle runs nowhere.
const osascriptUnknownApplication = "(-1728)"

func appIsRunning(bundleID string) (bool, error) {
	out, err := exec.Command("osascript", "-e", fmt.Sprintf("application id %q is running", bundleID)).Output()
	var exitErr *exec.ExitError
	if errors.As(err, &exitErr) && strings.Contains(string(exitErr.Stderr), osascriptUnknownApplication) {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	return strings.TrimSpace(string(out)) == "true", nil
}
