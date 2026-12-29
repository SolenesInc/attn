package testworld

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/ptyhost"
)

type SSH struct {
	t           testing.TB
	Dir         string
	mu          sync.Mutex
	routes      map[string]string
	reachable   map[string]string
	machines    map[string]*sshMachine
	nextMachine int
}

type sshMachine struct {
	socket     string
	drain      func()
	stack      *Stack
	stop       func()
	link       *sshLink
	homeWrites *sshLink
	bridge     *sshBridge
}

// sshBridge is the outpost bridge that a machine's `attn _bridge` carries, and where the next one is cut.
type sshBridge struct {
	mu   sync.Mutex
	next *bridgeCut
	end  context.CancelFunc
}

type bridgeCut struct {
	fromHome bool
	left     int
	done     chan struct{}
}

func (b *sshBridge) opened(end context.CancelFunc) *bridgeCut {
	b.mu.Lock()
	defer b.mu.Unlock()
	cut := b.next
	b.next, b.end = nil, end
	return cut
}

type cutWriter struct {
	writer io.Writer
	cut    *bridgeCut
	end    context.CancelFunc
}

func (w cutWriter) Write(p []byte) (int, error) {
	if len(p) < w.cut.left {
		n, err := w.writer.Write(p)
		w.cut.left -= n
		return n, err
	}
	n, _ := w.writer.Write(p[:w.cut.left])
	w.end()
	close(w.cut.done)
	return n, errors.New("ssh: the test cut the bridge")
}

type sshLink struct {
	mu   sync.Mutex
	gate *sshGate
	// left is how much passes before the link holds. held is nil for a link that holds nothing.
	left int
	held chan struct{}
}
type sshGate struct {
	entered chan struct{}
	enter   sync.Once
	done    chan struct{}
	err     error
	finish  func(error)
}

func newSSHGate() *sshGate {
	gate := &sshGate{done: make(chan struct{}), entered: make(chan struct{})}
	var once sync.Once
	gate.finish = func(err error) { once.Do(func() { gate.err = err; close(gate.done) }) }
	return gate
}
func newSSHLink() *sshLink {
	gate := newSSHGate()
	gate.finish(nil)
	return &sshLink{gate: gate}
}
func (l *sshLink) hold() (resume func()) {
	l.mu.Lock()
	gate := newSSHGate()
	l.gate = gate
	l.mu.Unlock()
	return func() { gate.finish(nil) }
}

func (l *sshLink) loseHeld() {
	l.mu.Lock()
	defer l.mu.Unlock()
	held := l.gate
	l.gate = newSSHGate()
	l.gate.finish(nil)
	held.finish(errors.New("ssh: the link broke before these bytes left"))
}

func (l *sshLink) holdAfter(size int) (held <-chan struct{}) {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.left, l.held = size, make(chan struct{})
	return l.held
}

func (l *sshLink) resume() {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.held = nil
	l.gate.finish(nil)
}

func (l *sshLink) passed(size int) {
	l.mu.Lock()
	defer l.mu.Unlock()
	if l.held == nil || l.left <= 0 {
		return
	}
	if l.left -= size; l.left <= 0 {
		l.gate = newSSHGate()
		close(l.held)
	}
}

func (l *sshLink) wait(ctx context.Context) error {
	l.mu.Lock()
	gate := l.gate
	l.mu.Unlock()
	gate.enter.Do(func() { close(gate.entered) })
	select {
	case <-gate.done:
		return gate.err
	case <-ctx.Done():
		return ctx.Err()
	}
}

type sshLinkWriter struct {
	ctx    context.Context
	link   *sshLink
	writer io.Writer
}

func (w sshLinkWriter) Write(p []byte) (int, error) {
	if err := w.link.wait(w.ctx); err != nil {
		return 0, err
	}
	n, err := w.writer.Write(p)
	w.link.passed(n)
	return n, err
}
func (s *SSH) machine(destination string) *sshMachine {
	s.t.Helper()
	s.mu.Lock()
	machine := s.machines[destination]
	s.mu.Unlock()
	if machine == nil {
		s.t.Fatalf("no SSH machine for %s", destination)
	}
	return machine
}

func (s *SSH) Pause(destination string) func() {
	s.t.Helper()
	return s.machine(destination).link.hold()
}

// PauseInput holds what the home writes to the machine's commands, such as its half of an outpost bridge, while the
// machine's own writes still reach the home.
func (s *SSH) PauseInput(destination string) (resume func()) {
	s.t.Helper()
	return s.machine(destination).homeWrites.hold()
}

// LoseHeldInput loses what PauseInput holds, as a link that breaks does, and lets later writes through.
func (s *SSH) LoseHeldInput(destination string) {
	s.t.Helper()
	s.machine(destination).homeWrites.loseHeld()
}

// HoldInputAfter lets this much more of what the home writes reach the machine, and then holds the rest as PauseInput
// does, which held tells. A transfer larger than that is in the middle by then.
func (s *SSH) HoldInputAfter(destination string, size int) (held <-chan struct{}, resume func()) {
	s.t.Helper()
	link := s.machine(destination).homeWrites
	return link.holdAfter(size), link.resume
}

// CutNextBridge ends the outpost bridge to the machine, and cuts the one that the home opens next once the home, or
// otherwise the machine, has sent that many bytes on it. The channel closes at that cut.
func (s *SSH) CutNextBridge(destination string, fromHome bool, after int) <-chan struct{} {
	s.t.Helper()
	bridge := s.machine(destination).bridge
	bridge.mu.Lock()
	defer bridge.mu.Unlock()
	if bridge.end == nil {
		s.t.Fatalf("no bridge reached %s yet", destination)
	}
	bridge.next = &bridgeCut{fromHome: fromHome, left: after, done: make(chan struct{})}
	bridge.end()
	return bridge.next.done
}

func NewSSH(t testing.TB) *SSH {
	t.Helper()
	dir, err := os.MkdirTemp("/tmp", "attn-ssh-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(dir) })
	s := &SSH{t: t, Dir: dir, routes: map[string]string{}, reachable: map[string]string{}, machines: map[string]*sshMachine{}}
	s.save()
	t.Cleanup(func() {
		paths, _ := filepath.Glob(filepath.Join(s.Dir, "masters", "*.sock"))
		for _, path := range paths {
			conn, err := net.Dial("unix", path)
			if err == nil {
				_, _ = io.WriteString(conn, "exit\n")
				_, _ = io.Copy(io.Discard, conn)
				conn.Close()
			}
		}
	})
	return s
}
func (s *SSH) save() {
	data, _ := json.Marshal(s.routes)
	if err := os.WriteFile(filepath.Join(s.Dir, "routes.json.next"), data, 0600); err != nil {
		s.t.Fatal(err)
	}
	if err := os.Rename(filepath.Join(s.Dir, "routes.json.next"), filepath.Join(s.Dir, "routes.json")); err != nil {
		s.t.Fatal(err)
	}
}
func (s *SSH) Use(w *World) {
	w.T.Helper()
	binary, err := os.Executable()
	if err != nil {
		w.T.Fatal(err)
	}
	bin := filepath.Join(w.Dir, "ssh-bin")
	if err := os.MkdirAll(bin, 0700); err != nil {
		w.T.Fatal(err)
	}
	if err := linkKeptProgram(filepath.Join(bin, "ssh"), "#!/bin/sh\nATTN_TESTWORLD_SSH=client exec \"$ATTN_TESTWORLD_SSH_BINARY\" \"$@\"\n"); err != nil {
		w.T.Fatal(err)
	}
	w.PutOnPath(bin)
	if w.T == s.t {
		w.outsideDirs = append(w.outsideDirs, s.Dir)
	}
	w.Vars = append(w.Vars, "ATTN_TESTWORLD_SSH_BINARY="+binary, "ATTN_TESTWORLD_SSH_ROUTES="+filepath.Join(s.Dir, "routes.json"), "ATTN_TESTWORLD_SSH_CALLS="+filepath.Join(s.Dir, "calls.jsonl"), "ATTN_HARNESS_CONTROL_ROOT="+filepath.Join(s.Dir, "masters"))
}
func (s *SSH) Route(destination string, remote *Stack) {
	s.t.Helper()
	s.mu.Lock()
	defer s.mu.Unlock()
	if machine := s.machines[destination]; machine != nil {
		if machine.stack == remote {
			return
		}
		machine.stop()
	}
	root := filepath.Join(remote.Dir, "install")
	if err := os.MkdirAll(filepath.Join(root, ".local", "bin"), 0700); err != nil {
		s.t.Fatal(err)
	}
	s.InstallBinary(remote, remote.binary)
	if err := linkKeptProgram(s.HostPath(remote), "#!/bin/sh\nexit 1\n"); err != nil {
		s.t.Fatal(err)
	}
	bin := filepath.Join(remote.Dir, "machine-bin")
	if err := os.MkdirAll(bin, 0700); err != nil {
		s.t.Fatal(err)
	}
	for name, body := range map[string]string{"uname": "echo Linux x86_64", "busctl": "echo b false"} {
		if err := linkKeptProgram(filepath.Join(bin, name), "#!/bin/sh\n"+body+"\n"); err != nil {
			s.t.Fatal(err)
		}
	}
	machineEnv := []string{"PATH=" + bin + ":" + pathOf(remote.env()), "ATTN_HARNESS_OUTPOST_INSTALL_ROOT=" + root}
	lifeline, holder, err := os.Pipe()
	if err != nil {
		s.t.Fatal(err)
	}
	machine := s.startMachine(func(cmd *exec.Cmd) (func(), error) {
		if remote.heldStopped.Load() {
			return nil, errors.New("ssh: the test holds this machine's daemon stopped")
		}
		ws, err := remote.wsListenerFile()
		if err != nil {
			return nil, err
		}
		cmd.Env = append(append(append(remote.env(), remote.pauses.env()...), machineEnv...), "ATTN_HARNESS_LIFELINE_FD=3", "ATTN_HARNESS_WS_LISTENER_FD=4")
		cmd.ExtraFiles = []*os.File{lifeline, ws}
		return func() { ws.Close() }, nil
	})
	serve := machine.stop
	machine.stack = remote
	machine.stop = sync.OnceFunc(func() {
		holder.Close()
		serve()
		lifeline.Close()
	})
	s.t.Cleanup(machine.stop)
	s.register(destination, machine)
}

// ScriptedMachine is a machine with no attn on it. Each `attn _bridge` the home runs there arrives on Bridges, for a
// bridge server the test runs, and the machine's other commands answer what Build and Command script. A home sends
// it binaries only after UseScripted.
type ScriptedMachine struct {
	t       testing.TB
	Bridges net.Listener
	dir     string
}

func (s *SSH) RouteScripted(destination string) *ScriptedMachine {
	s.t.Helper()
	s.mu.Lock()
	defer s.mu.Unlock()
	if machine := s.machines[destination]; machine != nil {
		machine.stop()
	}
	dir := filepath.Join(s.Dir, fmt.Sprintf("scripted-%d", s.nextMachine))
	root, bin := filepath.Join(dir, "install"), filepath.Join(dir, "bin")
	for _, path := range []string{filepath.Join(root, ".local", "bin"), bin} {
		if err := os.MkdirAll(path, 0700); err != nil {
			s.t.Fatal(err)
		}
	}
	listener, err := net.Listen("unix", filepath.Join(dir, "bridge.sock"))
	if err != nil {
		s.t.Fatal(err)
	}
	m := &ScriptedMachine{t: s.t, Bridges: listener, dir: dir}
	testBinary, err := os.Executable()
	if err != nil {
		s.t.Fatal(err)
	}
	installed := "[ \"$1\" = _bridge ] && ATTN_TESTWORLD_SSH=pipe ATTN_TESTWORLD_PIPE=" + shellQuote(filepath.Join(dir, "bridge.sock")) + " exec " + shellQuote(testBinary) + "\nexec attn \"$@\""
	m.write(filepath.Join(root, ".local", "bin", "attn"), installed)
	m.write(filepath.Join(root, ".local", "bin", ptyhost.BinaryName), "exit 0")
	m.Command("uname", "echo Linux x86_64")
	m.Command("busctl", "echo b false")
	m.Command("attn", "[ \"$1\" = --build-info-json ] && cat "+shellQuote(filepath.Join(dir, "build.json"))+"\n[ \"$1 $2\" = \"enrollment status\" ] && echo '{\"daemon_id\":\"\",\"role\":\"\"}'\nexit 0")
	m.Command("attnd", "[ \"$1\" = _outpost-install ] && echo verifying\nexit 0")
	m.Build(AttnBuild(s.t))
	env := []string{"PATH=" + bin + ":" + os.Getenv("PATH"), "HOME=" + root, "ATTN_HARNESS_DATA_DIR=" + filepath.Join(dir, "data"), "ATTN_HARNESS_OUTPOST_INSTALL_ROOT=" + root}
	machine := s.startMachine(func(cmd *exec.Cmd) (func(), error) {
		cmd.Env = env
		return func() {}, nil
	})
	serve := machine.stop
	machine.stop = sync.OnceFunc(func() {
		serve()
		listener.Close()
	})
	s.t.Cleanup(machine.stop)
	s.register(destination, machine)
	return m
}

// Build is the build the machine's attn reports to the home's probe, AttnBuild until the test sets another.
func (m *ScriptedMachine) Build(build bridge.Build) {
	m.t.Helper()
	data, err := json.Marshal(map[string]string{"version": build.Version, "sourceFingerprint": build.SourceFingerprint, "protocolVersion": build.ProtocolVersion})
	if err != nil {
		m.t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(m.dir, "build.json"), data, 0600); err != nil {
		m.t.Fatal(err)
	}
}

// Command replaces a command on the machine's PATH with a sh script. attn is every attn command but _bridge, and attnd
// is the binaries a home sends after UseScripted, run as their _outpost-install and _outpost-switch.
func (m *ScriptedMachine) Command(name, body string) {
	m.t.Helper()
	m.write(filepath.Join(m.dir, "bin", name), body)
}

func (m *ScriptedMachine) write(path, body string) {
	m.t.Helper()
	if err := fakeagent.WriteExecutable(path, []byte("#!/bin/sh\n"+body+"\n"), 0700); err != nil {
		m.t.Fatal(err)
	}
}

// UseScripted is Use for a home whose outposts are ScriptedMachines: the binaries it installs run the machine's attn,
// attnd and pty host commands.
func (s *SSH) UseScripted(w *World) {
	w.T.Helper()
	s.Use(w)
	dir := filepath.Join(s.Dir, "outpost-binaries")
	if err := os.MkdirAll(dir, 0700); err != nil {
		w.T.Fatal(err)
	}
	for _, name := range []string{"attn", "attnd", ptyhost.BinaryName} {
		if err := fakeagent.WriteExecutable(filepath.Join(dir, name), []byte("#!/bin/sh\nexec "+name+" \"$@\"\n"), 0700); err != nil {
			w.T.Fatal(err)
		}
	}
	w.Vars = append(w.Vars, "ATTN_HARNESS_OUTPOST_BINARY="+filepath.Join(dir, "attn"), "ATTN_HARNESS_OUTPOST_HOST_BINARY="+filepath.Join(dir, ptyhost.BinaryName))
}

func shellQuote(value string) string {
	return "'" + strings.ReplaceAll(value, "'", `'\''`) + "'"
}

func (s *SSH) register(destination string, machine *sshMachine) {
	s.machines[destination] = machine
	s.routes[destination] = machine.socket
	s.reachable[destination] = machine.socket
	s.save()
}

func (s *SSH) startMachine(prepare func(*exec.Cmd) (release func(), err error)) *sshMachine {
	s.t.Helper()
	link, homeWrites, bridge := newSSHLink(), newSSHLink(), &sshBridge{}
	socket := filepath.Join(s.Dir, fmt.Sprintf("machine-%d.sock", s.nextMachine))
	s.nextMachine++
	listener, err := net.ListenUnix("unix", &net.UnixAddr{Name: socket, Net: "unix"})
	if err != nil {
		s.t.Fatal(err)
	}
	ctx, cancel := context.WithCancel(context.Background())
	var workers sync.WaitGroup
	done := make(chan struct{})
	go func() {
		defer close(done)
		for {
			conn, err := listener.AcceptUnix()
			if err != nil {
				return
			}
			workers.Go(func() {
				defer conn.Close()
				stop := context.AfterFunc(ctx, func() { conn.Close() })
				defer stop()
				var req struct {
					Script, ResultFile string
					Lifeline           bool
				}
				if err := readSSHRequest(conn, &req); err != nil {
					return
				}
				if req.Lifeline {
					_, _ = io.Copy(io.Discard, conn)
					return
				}
				requestCtx, requestCancel := context.WithCancel(ctx)
				defer requestCancel()
				refuse := func(err error) {
					result, _ := json.Marshal(struct {
						Code   int
						Stderr string
					}{255, err.Error()})
					_ = os.WriteFile(req.ResultFile, result, 0600)
				}
				if err := link.wait(requestCtx); err != nil {
					refuse(err)
					return
				}
				cmd := exec.CommandContext(requestCtx, "sh", "-c", req.Script)
				cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
				cmd.Cancel = func() error { return syscall.Kill(-cmd.Process.Pid, syscall.SIGKILL) }
				release, err := prepare(cmd)
				if err != nil {
					refuse(err)
					return
				}
				defer release()
				input, inputWriter, err := os.Pipe()
				if err != nil {
					return
				}
				defer input.Close()
				defer inputWriter.Close()
				var toMachine, toHome io.Writer = inputWriter, conn
				if strings.Contains(req.Script, " _bridge") {
					end := func() {
						requestCancel()
						conn.CloseRead()
					}
					if cut := bridge.opened(end); cut != nil && cut.fromHome {
						toMachine = cutWriter{toMachine, cut, end}
					} else if cut != nil {
						toHome = cutWriter{toHome, cut, end}
					}
				}
				copied := make(chan struct{})
				go func() {
					defer close(copied)
					_, _ = io.Copy(sshLinkWriter{requestCtx, link, sshLinkWriter{requestCtx, homeWrites, toMachine}}, conn)
					inputWriter.Close()
				}()
				cmd.Stdin = input
				cmd.Stdout = sshLinkWriter{requestCtx, link, toHome}
				var stderr bytes.Buffer
				cmd.Stderr = &stderr
				err = cmd.Run()
				requestCancel()
				conn.CloseRead()
				input.Close()
				<-copied
				code := 0
				if err != nil {
					code = -1
					if cmd.ProcessState != nil {
						code = cmd.ProcessState.ExitCode()
					}
				}
				result, _ := json.Marshal(struct {
					Code   int
					Stderr string
				}{code, stderr.String()})
				_ = os.WriteFile(req.ResultFile, result, 0600)
			})
		}
	}()
	return &sshMachine{socket: socket, link: link, homeWrites: homeWrites, bridge: bridge, drain: workers.Wait, stop: sync.OnceFunc(func() {
		cancel()
		listener.Close()
		<-done
		workers.Wait()
	})}
}

func (s *SSH) Restore(destination string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if machine := s.machines[destination]; machine != nil {
		machine.link.mu.Lock()
		machine.link.gate = newSSHLink().gate
		machine.link.mu.Unlock()
	}
	s.routes[destination] = s.reachable[destination]
	s.save()
}
func (s *SSH) Fail(destination, stderr string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if machine := s.machines[destination]; machine != nil {
		machine.link.mu.Lock()
		gate := machine.link.gate
		machine.link.mu.Unlock()
		gate.finish(fmt.Errorf("%s", stderr))
	}
	s.routes[destination] = "error:" + stderr
	s.save()
}

func (s *SSH) RequireConfirmation(destination string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.routes[destination] = "prompt:" + s.reachable[destination]
	s.save()
}

func (s *SSH) RequireAgent(socket string) {
	s.t.Helper()
	if err := os.WriteFile(filepath.Join(s.Dir, "agent-socket"), []byte(socket), 0600); err != nil {
		s.t.Fatal(err)
	}
}

func (s *SSH) MasterAttempts() int {
	s.t.Helper()
	return s.masterAttempts("")
}

// MasterAttemptsTo counts the ssh masters any daemon started for destination.
func (s *SSH) MasterAttemptsTo(destination string) int {
	s.t.Helper()
	return s.masterAttempts(destination)
}

func (s *SSH) masterAttempts(destination string) int {
	s.t.Helper()
	return s.countCalls(destination, func(args []string) bool {
		return slices.Contains(args, "ControlMaster=yes") && slices.Contains(args, "BatchMode=yes")
	})
}

// CommandsTo counts the ssh commands any daemon ran on destination, masters among them, leaving out the requests it
// sent a running master.
func (s *SSH) CommandsTo(destination string) int {
	s.t.Helper()
	return s.countCalls(destination, func(args []string) bool { return !slices.Contains(args, "-O") })
}

func (s *SSH) countCalls(destination string, counts func([]string) bool) int {
	s.t.Helper()
	data, err := os.ReadFile(filepath.Join(s.Dir, "calls.jsonl"))
	if err != nil && !os.IsNotExist(err) {
		s.t.Fatal(err)
	}
	count := 0
	for _, line := range bytes.Split(data, []byte("\n")) {
		var args []string
		if json.Unmarshal(line, &args) != nil {
			continue
		}
		if counts(args) && (destination == "" || slices.Contains(args, destination)) {
			count++
		}
	}
	return count
}

func readSSHRequest(conn net.Conn, request any) error {
	var line []byte
	var next [1]byte
	for {
		if _, err := io.ReadFull(conn, next[:]); err != nil {
			return err
		}
		if next[0] == 10 {
			break
		}
		line = append(line, next[0])
	}
	return json.Unmarshal(line, request)
}

func (s *SSH) ExitMaster(home *Stack, host string) {
	home.T.Helper()
	path := filepath.Join(s.Dir, "masters", "default-"+strings.ReplaceAll(host, "-", "")[:12]+".sock")
	cmd := exec.Command(filepath.Join(home.Dir, "ssh-bin", "ssh"), "-o", "ControlPath="+path, "-O", "exit", "unused")
	cmd.Env = home.env()
	if out, err := cmd.CombinedOutput(); err != nil {
		home.T.Fatalf("exit fake master: %v: %s", err, out)
	}
}

// Platform is what uname -sm prints on the machine from now on, Linux x86_64 until then.
func (s *SSH) Platform(remote *Stack, platform string) {
	s.t.Helper()
	uname := filepath.Join(remote.Dir, "machine-bin", "uname")
	if err := os.Remove(uname); err != nil {
		s.t.Fatal(err)
	}
	if err := fakeagent.WriteExecutable(uname, []byte("#!/bin/sh\necho "+platform+"\n"), 0700); err != nil {
		s.t.Fatal(err)
	}
}
func (s *SSH) InstallPath(remote *Stack) string {
	return filepath.Join(remote.Dir, "install", ".local", "bin", "attn")
}
func (s *SSH) HostPath(remote *Stack) string {
	return filepath.Join(filepath.Dir(s.InstallPath(remote)), ptyhost.BinaryName)
}
func (s *SSH) InstallBinary(remote *Stack, binary string) {
	s.t.Helper()
	target := s.InstallPath(remote)
	if err := os.MkdirAll(filepath.Dir(target), 0700); err != nil {
		s.t.Fatal(err)
	}
	if daemon := filepath.Join(filepath.Dir(binary), "attnd"); isFile(daemon) {
		installDaemon(s.t, daemon, filepath.Join(filepath.Dir(target), "attnd"))
	}
	ReplaceFile(s.t, binary, target)
	firstRun(s.t, target, remote.env())
}

func isFile(path string) bool {
	info, err := os.Stat(path)
	return err == nil && !info.IsDir()
}

func (s *SSH) MachineCommand(remote *Stack, name, body string) {
	s.t.Helper()
	if err := fakeagent.WriteExecutable(filepath.Join(remote.Dir, "machine-bin", name), []byte("#!/bin/sh\n"+body+"\n"), 0700); err != nil {
		s.t.Fatal(err)
	}
}

func (s *SSH) StartMaster(home *Stack, host, destination string) {
	s.t.Helper()
	path := filepath.Join(s.Dir, "masters", "default-"+strings.ReplaceAll(host, "-", "")[:12]+".sock")
	result := home.Run(Invocation{Binary: filepath.Join(home.Dir, "ssh-bin", "ssh"), Args: []string{"-o", "ControlPath=" + path, "-o", "ControlMaster=yes", "-N", "-T", destination}})
	if result.Code != 0 {
		s.t.Fatalf("start fake master: %+v", result)
	}
}

func (s *SSH) AwaitPausedRequest(destination string) {
	s.t.Helper()
	link := s.machine(destination).link
	link.mu.Lock()
	entered := link.gate.entered
	link.mu.Unlock()
	select {
	case <-entered:
	case <-time.After(fakeagent.HangGuard):
		s.t.Fatalf("no request reached paused SSH machine %s within %s", destination, fakeagent.HangGuard)
	}
}
