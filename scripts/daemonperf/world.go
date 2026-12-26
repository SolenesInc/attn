package main

import (
	"bufio"
	"errors"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/ptyhost"
)

// The slowest healthy wait of a stack test was 17.0 s (testworld's HangGuard); only a stuck daemon reaches this.
const hangGuard = 90 * time.Second

type world struct {
	root, data, home, bin, work string
	port                        int
	host                        string
	protocol                    string
	launches                    *bufio.Reader
	launched                    *os.File
	fifo                        *os.File
	daemon                      *exec.Cmd
	exited                      chan error
}

func newWorld(opts options, e engine, root string) (*world, error) {
	w := &world{
		protocol: e.protocol,
		root:     root, data: filepath.Join(root, "data"), home: filepath.Join(root, "home"),
		bin: filepath.Join(root, "bin"), work: filepath.Join(opts.work, "work"), host: opts.ptyHost,
	}
	for _, dir := range []string{w.data, w.home, w.bin, w.work, filepath.Join(root, "toolhome")} {
		if err := os.MkdirAll(dir, 0o700); err != nil {
			return nil, err
		}
	}
	for name, from := range map[string]string{"attnd": e.attnd, "attn": opts.attn} {
		if err := copyFile(from, filepath.Join(w.bin, name)); err != nil {
			return nil, err
		}
	}
	mark := filepath.Join(root, "launched")
	_ = os.Remove(mark)
	if err := syscall.Mkfifo(mark, 0o600); err != nil {
		return nil, err
	}
	fifo, err := os.OpenFile(mark, os.O_RDWR, 0)
	if err != nil {
		return nil, err
	}
	read, write, err := os.Pipe()
	if err != nil {
		return nil, err
	}
	go func() {
		defer write.Close()
		_, _ = io.Copy(write, fifo)
	}()
	w.fifo, w.launched, w.launches = fifo, read, bufio.NewReader(read)
	standIn := fmt.Sprintf("#!/bin/sh\ncase \" $* \" in *\" --version \"*) echo '2.1.200 (Claude Code)'; exit 0;; esac\necho launched 1<>%q\necho stand-in ready\nexec cat\n", mark)
	if err := os.WriteFile(filepath.Join(w.bin, "claude"), []byte(standIn), 0o755); err != nil {
		return nil, err
	}
	if w.port, err = freePort(); err != nil {
		return nil, err
	}
	return w, nil
}

func (w *world) env() []string {
	nowhere := "http://127.0.0.1:1"
	return []string{
		"HOME=" + w.home,
		"PATH=" + w.bin + ":/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin",
		"SHELL=/bin/sh",
		"LANG=C.UTF-8",
		"ATTN_DATA_DIR=" + w.data, "ATTN_WS_PORT=" + strconv.Itoa(w.port),
		"ATTN_TOOL_HOME=" + filepath.Join(w.root, "toolhome"),
		"ATTN_PTY_HOST_BINARY=" + w.host,
		"ATTN_WRAPPER_PATH=" + filepath.Join(w.bin, "attn"),
		"ATTN_CLAUDE_EXECUTABLE=" + filepath.Join(w.bin, "claude"),
		"ATTN_CODEX_EXECUTABLE=" + filepath.Join(w.bin, "no-codex"),
		"ATTN_HEADLESS_TASKS=off",
		"ATTN_ANALYTICS_INGEST_URL=",
		"ATTN_CLOUD_URL=" + nowhere,
		"ATTN_TYPESAFE_URL=" + nowhere,
		"ATTN_MOCK_GH_URL=" + nowhere,
		"ATTN_ATTNX_LATEST_RELEASE=" + nowhere + "/attnx.json",
		"ATTN_BROUT_LISTEN=127.0.0.1:0",
		"ATTN_TEST_KEYCHAIN=none",
	}
}

func (w *world) notebook() string { return filepath.Join(w.data, "notebook") }

type startup struct {
	ready time.Duration
	began time.Time
}

func (w *world) start() (startup, error) {
	read, write, err := os.Pipe()
	if err != nil {
		return startup{}, err
	}
	defer read.Close()
	log, err := os.OpenFile(filepath.Join(w.root, "daemon.stderr"), os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0o600)
	if err != nil {
		return startup{}, err
	}
	defer log.Close()
	cmd := exec.Command(filepath.Join(w.bin, "attnd"), "daemon")
	cmd.Dir, cmd.Stdout, cmd.Stderr = w.root, log, log
	cmd.Env = append(w.env(), "ATTN_DAEMON_READY_FD=3")
	cmd.ExtraFiles = []*os.File{write}
	began := time.Now()
	err = cmd.Start()
	write.Close()
	if err != nil {
		return startup{}, err
	}
	w.daemon, w.exited = cmd, make(chan error, 1)
	openWorlds.Store(w, cmd.Process)
	go func() { w.exited <- cmd.Wait() }()
	if err := read.SetReadDeadline(time.Now().Add(hangGuard)); err != nil {
		return startup{}, err
	}
	said, err := bufio.NewReader(read).ReadString('\n')
	if err != nil || strings.TrimSpace(said) != "ready" {
		w.stop()
		return startup{}, fmt.Errorf("the daemon signalled %q instead of ready (%v): %s", said, err, w.tail())
	}
	return startup{ready: time.Since(began), began: began}, nil
}

func (w *world) pid() int { return w.daemon.Process.Pid }

func (w *world) stop() {
	if w.daemon == nil {
		return
	}
	_ = w.daemon.Process.Signal(syscall.SIGTERM)
	select {
	case <-w.exited:
	case <-time.After(hangGuard):
		_ = w.daemon.Process.Kill()
		<-w.exited
	}
	w.daemon = nil
}

func (w *world) close() error {
	w.stop()
	err := errors.Join(w.reapHosts(), w.launched.Close())
	_, wake := w.fifo.WriteString("\n")
	err = errors.Join(err, wake, w.fifo.Close())
	openWorlds.Delete(w)
	return err
}

func (w *world) reapHosts() error {
	var failures []error
	for _, reaped := range ptyhost.ReapDataDir(w.data) {
		if reaped.Err != nil {
			failures = append(failures, fmt.Errorf("terminals host %s (pid %d): %w", reaped.ID, reaped.PID, reaped.Err))
		}
	}
	return errors.Join(failures...)
}

var openWorlds sync.Map

func endOpenWorlds() {
	openWorlds.Range(func(key, daemon any) bool {
		_ = daemon.(*os.Process).Kill()
		reportCleanup(key.(*world).reapHosts())
		return true
	})
}

func reportCleanup(err error) {
	if err != nil {
		fmt.Fprintln(os.Stderr, "daemonperf: left behind:", err)
	}
}

func (w *world) terminalsHosts() []int {
	var pids []int
	for _, path := range ptyhost.HostRegistryPaths(w.data) {
		if entry, err := ptyhost.ReadHostRegistry(path); err == nil && alive(entry.HostPID) {
			pids = append(pids, entry.HostPID)
		}
	}
	return pids
}

func alive(pid int) bool { return pid > 0 && syscall.Kill(pid, 0) == nil }

func (w *world) awaitLaunch() error {
	if err := w.launched.SetReadDeadline(time.Now().Add(hangGuard)); err != nil {
		return err
	}
	if _, err := w.launches.ReadString('\n'); err != nil {
		return fmt.Errorf("the stand-in agent never started: %w: %s", err, w.tail())
	}
	return nil
}

func (w *world) tail() string {
	log, err := os.ReadFile(filepath.Join(w.root, "daemon.stderr"))
	if err != nil {
		return err.Error()
	}
	return string(log[max(0, len(log)-4000):])
}

func freePort() (int, error) {
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		return 0, err
	}
	defer listener.Close()
	return listener.Addr().(*net.TCPAddr).Port, nil
}

func copyFile(from, to string) error {
	in, err := os.Open(from)
	if err != nil {
		return err
	}
	defer in.Close()
	out, err := os.OpenFile(to, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, 0o755)
	if err != nil {
		return err
	}
	_, err = io.Copy(out, in)
	return errors.Join(err, out.Close())
}
