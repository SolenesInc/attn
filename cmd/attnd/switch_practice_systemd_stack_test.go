package main_test

import (
	"bytes"
	"fmt"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/daemonctl"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/procwait"
	"github.com/victorarias/attn/internal/testworld"
)

// unitHome is a scratch home that the user's own systemd runs, under a unit as a home move writes it.
type unitHome struct {
	dir, unit string
	env       []string
}

func newUnitHome(t *testing.T) *unitHome {
	t.Helper()
	dir := t.TempDir()
	h := &unitHome{dir: dir, unit: fmt.Sprintf("attn-switch-practice-%d.service", os.Getpid())}
	held, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	port := held.Addr().(*net.TCPAddr).Port
	held.Close()
	runtimeDir := fmt.Sprintf("/run/user/%d", os.Getuid())
	h.env = []string{
		"HOME=" + filepath.Join(dir, "home"), "XDG_CONFIG_HOME=" + filepath.Join(dir, "config"), "PATH=/usr/bin:/bin", "SHELL=/bin/bash",
		"ATTN_DATA_DIR=" + filepath.Join(dir, "data"), "ATTN_WS_PORT=" + strconv.Itoa(port), "ATTN_GITHUB_POLLING=off",
	}
	path := filepath.Join(dir, "config", "systemd", "user", h.unit)
	for _, folder := range []string{filepath.Join(dir, "home"), filepath.Dir(path)} {
		if err := os.MkdirAll(folder, 0o700); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.WriteFile(path, []byte(daemonctl.HomeUnitText(filepath.Join(dir, "bin", "attnd"), h.env)), 0o600); err != nil {
		t.Fatal(err)
	}
	h.env = append(h.env, "XDG_RUNTIME_DIR="+runtimeDir, "DBUS_SESSION_BUS_ADDRESS=unix:path="+runtimeDir+"/bus")
	h.systemctl(t, "link", path)
	t.Cleanup(func() {
		h.systemctl(t, "stop", h.unit)
		h.systemctl(t, "disable", h.unit)
	})
	return h
}

func (h *unitHome) run(t *testing.T, program string, args ...string) string {
	t.Helper()
	ran := exec.Command(program, args...)
	ran.Env = h.env
	var stderr bytes.Buffer
	ran.Stderr = &stderr
	out, err := ran.Output()
	if err != nil {
		t.Fatalf("%s %q: %v\n%s%s", filepath.Base(program), args, err, out, stderr.String())
	}
	return strings.TrimSpace(string(out))
}

func (h *unitHome) systemctl(t *testing.T, args ...string) string {
	t.Helper()
	return h.run(t, "/usr/bin/systemctl", append([]string{"--user"}, args...)...)
}

func (h *unitHome) attn(t *testing.T, args ...string) string {
	t.Helper()
	return h.run(t, filepath.Join(h.dir, "bin", "attn"), args...)
}

// ensured starts the unit's daemon as the app does, and returns the process that systemd runs, which must be attn's.
func (h *unitHome) ensured(t *testing.T, attn string) int {
	t.Helper()
	h.run(t, filepath.Join(h.dir, "bin", "attnd"), "daemon", "ensure")
	pid, err := strconv.Atoi(h.systemctl(t, "show", "--property=MainPID", "--value", h.unit))
	if err != nil || pid == 0 {
		t.Fatalf("systemd runs process %d for %s: %v", pid, h.unit, err)
	}
	requireSameProgram(t, fmt.Sprintf("/proc/%d/exe", pid), attn)
	return pid
}

func TestTheSwitchOfAHomeThatSystemdRuns(t *testing.T) {
	rust := os.Getenv("ATTN_PRACTICE_RUST")
	if rust == "" {
		t.Skip("ATTN_PRACTICE_RUST names no attn of the Rust daemon: run scripts/switch-practice.sh")
	}
	if runtime.GOOS != "linux" || exec.Command("systemctl", "--user", "show-environment").Run() != nil {
		t.Skip("no systemd runs for this user")
	}
	goes := testworld.AttnBinary(t)
	h := newUnitHome(t)
	for n, daemon := range []string{goes, rust, goes, rust} {
		attn := testworld.AttnSourceBuildOf(t, daemon, fmt.Sprintf("%d.0.0", n+1), t.TempDir())
		copyPair(t, attn, filepath.Join(h.dir, "bin"))
		pid := h.ensured(t, attn)
		if n > 0 {
			if got, want := h.attn(t, "settings", "get", "your_name"), fmt.Sprintf("Name %d", n-1); got != want {
				t.Errorf("after change %d your_name is %q, want %q", n, got, want)
			}
		}
		h.attn(t, "settings", "set", "your_name", fmt.Sprintf("Name %d", n))

		if err := syscall.Kill(pid, syscall.SIGKILL); err != nil {
			t.Fatal(err)
		}
		if exited, err := procwait.Exited(pid, fakeagent.HangGuard); err != nil || !exited {
			t.Fatalf("the killed daemon, process %d, still runs: %v", pid, err)
		}
		if again := h.ensured(t, attn); again == pid {
			t.Fatalf("systemd still names the killed process %d", pid)
		}
		if got, want := h.attn(t, "settings", "get", "your_name"), fmt.Sprintf("Name %d", n); got != want {
			t.Errorf("after a kill your_name is %q, want %q", got, want)
		}
	}
}
