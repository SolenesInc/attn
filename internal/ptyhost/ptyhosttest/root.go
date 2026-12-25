package ptyhosttest

import (
	"bufio"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harnesshost"
	"github.com/victorarias/attn/internal/procreap"
	"github.com/victorarias/attn/internal/procwait"
	"github.com/victorarias/attn/internal/ptyhost"
)

// Root makes a folder in /tmp for a test's data, short enough for the sockets of its hosts. No PTY or harness host that
// runs from the folder, or from a data folder directly in it, outlives the test: the test's cleanup stops them before it
// removes the folder. When the test process dies before its cleanups, as at a timeout or a kill, its watcher does so.
func Root(t testing.TB, prefix string) string {
	t.Helper()
	root, err := os.MkdirTemp("/tmp", prefix)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if !askHostsToStop(root) {
			if left := killHosts(root); len(left) != 0 {
				t.Errorf("hosts %v outlived the test that ran them from %s", left, root)
			}
		}
		_ = os.RemoveAll(root)
	})
	roots, err := watcher()
	if err != nil {
		t.Fatalf("start the watcher that stops this process's hosts if it dies: %v", err)
	}
	if _, err := io.WriteString(roots, root+"\n"); err != nil {
		t.Fatalf("name %s to the watcher: %v", root, err)
	}
	return root
}

const watchCommand = "_ptyhosttest-watch"

func init() {
	if len(os.Args) == 2 && os.Args[1] == watchCommand {
		watch(os.Stdin)
		os.Exit(0)
	}
}

// watcher starts the test binary as its own watcher, which reads the process's roots from a pipe that ends with the process.
// The watcher has a session of its own, so a signal to the test's process group misses it.
var watcher = sync.OnceValues(func() (*os.File, error) {
	self, err := os.Executable()
	if err != nil {
		return nil, err
	}
	read, write, err := os.Pipe()
	if err != nil {
		return nil, err
	}
	defer read.Close()
	cmd := exec.Command(self, watchCommand)
	cmd.Dir, cmd.Stdin, cmd.SysProcAttr = "/", read, &syscall.SysProcAttr{Setsid: true}
	return write, cmd.Start()
})

func watch(roots io.Reader) {
	var named []string
	for lines := bufio.NewScanner(roots); lines.Scan(); {
		named = append(named, lines.Text())
	}
	var stopping sync.WaitGroup
	for _, root := range named {
		if _, err := os.Lstat(root); err != nil {
			continue
		}
		stopping.Go(func() {
			for _, dir := range dataDirs(root) {
				stopDaemon(dir)
			}
			askHostsToStop(root)
			killHosts(root)
			_ = os.RemoveAll(root)
		})
	}
	stopping.Wait()
}

func dataDirs(root string) []string {
	dirs := []string{root}
	if resolved, err := filepath.EvalSymlinks(root); err == nil && resolved != root {
		dirs = append(dirs, resolved)
	}
	for _, dir := range slices.Clone(dirs) {
		below, _ := filepath.Glob(filepath.Join(dir, "*", "*-hosts"))
		for _, hosts := range below {
			dirs = append(dirs, filepath.Dir(hosts))
		}
	}
	slices.Sort(dirs)
	return slices.Compact(dirs)
}

func askHostsToStop(root string) (stopped bool) {
	stopped = true
	for _, dir := range dataDirs(root) {
		for _, host := range append(ptyhost.ReapDataDir(dir), harnesshost.ReapDataDir(dir)...) {
			if host.Outcome != procreap.ReapTerminated && host.Outcome != procreap.ReapAlreadyGone {
				stopped = false
			}
		}
	}
	return stopped
}

func killHosts(root string) (left []int) {
	for _, dir := range dataDirs(root) {
		terminals, _ := ptyhost.RunningHostPIDs(dir)
		agents, _ := harnesshost.RunningHostPIDs(dir)
		for _, pid := range append(terminals, agents...) {
			_ = syscall.Kill(pid, syscall.SIGKILL)
			if exited, _ := procwait.Exited(pid, fakeagent.HangGuard); !exited {
				left = append(left, pid)
			}
		}
	}
	return left
}

// stopDaemon stops the daemon that holds the data folder's lock, so it starts no host after the others stop.
func stopDaemon(dir string) {
	lock, err := os.Open(filepath.Join(dir, "attn.pid"))
	if err != nil {
		return
	}
	defer lock.Close()
	if syscall.Flock(int(lock.Fd()), syscall.LOCK_EX|syscall.LOCK_NB) == nil {
		return
	}
	text, _ := io.ReadAll(lock)
	pid, err := strconv.Atoi(strings.TrimSpace(string(text)))
	if err != nil || pid <= 1 {
		return
	}
	_ = syscall.Kill(pid, syscall.SIGTERM)
	if exited, _ := procwait.Exited(pid, fakeagent.HangGuard); !exited {
		_ = syscall.Kill(pid, syscall.SIGKILL)
	}
}
