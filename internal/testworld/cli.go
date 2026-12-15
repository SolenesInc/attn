package testworld

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"
	"os"
	"os/exec"
	"strings"
	"sync"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
)

type Invocation struct {
	Args     []string
	Session  string
	Terminal string
	Stdin    string
	Input    io.Reader
	Env      []string
	Binary   string
	Dir      string
}

type Result struct {
	Stdout, Stderr string
	Code           int
}

func (r Result) JSON(t testing.TB, v any) {
	t.Helper()
	if err := json.Unmarshal([]byte(r.Stdout), v); err != nil {
		t.Fatalf("decode stdout as %T: %v\nstdout:\n%s\nstderr:\n%s", v, err, r.Stdout, r.Stderr)
	}
}

func (s *Stack) Attn(args ...string) Result {
	s.T.Helper()
	return s.Run(Invocation{Args: args})
}

func (s *Stack) Run(inv Invocation) Result {
	s.T.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	cmd := s.command(ctx, inv)
	defer closeExtraFiles(cmd)
	// A shell wrapper and its Go child must receive SIGQUIT together.
	// Their own process group confines the signal to this invocation.
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
	cmd.Env = append(cmd.Env, "GOTRACEBACK=all")
	cmd.Cancel = func() error {
		s.logPressure()
		return syscall.Kill(-cmd.Process.Pid, syscall.SIGQUIT)
	}
	var stdout, stderr bytes.Buffer
	cmd.Stdout, cmd.Stderr = &stdout, &stderr
	err := cmd.Run()
	if ctx.Err() != nil {
		s.T.Fatalf("attn %q still running after fakeagent.HangGuard=%s\nstdout:\n%s\nstderr:\n%s", inv.Args, fakeagent.HangGuard, boundedDiagnostic(stdout.String()), boundedDiagnostic(stderr.String()))
	}
	return Result{Stdout: stdout.String(), Stderr: stderr.String(), Code: exitCode(s.T, inv, err)}
}

func (s *Stack) Launch(inv Invocation) *Running {
	s.T.Helper()
	r := &Running{t: s.T, args: inv.Args, grew: make(chan struct{}), done: make(chan struct{})}
	cmd := s.command(context.Background(), inv)
	defer closeExtraFiles(cmd)
	cmd.Stdout, cmd.Stderr = runningStream{r, &r.stdout}, runningStream{r, &r.stderr}
	if err := cmd.Start(); err != nil {
		s.T.Fatalf("start attn %q: %v", inv.Args, err)
	}
	r.process = cmd.Process
	go func() {
		err := cmd.Wait()
		r.mu.Lock()
		r.code = exitCode(s.T, inv, err)
		r.mu.Unlock()
		close(r.done)
	}()
	s.T.Cleanup(func() {
		select {
		case <-r.done:
		default:
			r.interrupt()
		}
	})
	return r
}

func (s *Stack) command(ctx context.Context, inv Invocation) *exec.Cmd {
	s.T.Helper()
	if len(inv.Args) > 0 && inv.Args[0] == "instance" {
		s.T.Fatal("attn instance resolves paths under $HOME and skips the routing fence, so a stack never runs it")
	}
	binary := inv.Binary
	if binary == "" {
		binary = s.binary
	}
	cmd := exec.CommandContext(ctx, binary, inv.Args...)
	cmd.WaitDelay = fakeagent.HangGuard
	cmd.Dir = inv.Dir
	cmd.Env = s.env()
	terminalID := inv.Terminal
	if terminalID == "" && inv.Session != "" {
		terminalID = inv.Session
		if sessions, err := s.Client().Query(""); err == nil {
			for _, session := range sessions {
				if string(session.ID) == inv.Session {
					terminalID = s.Terminal(inv.Session)
					break
				}
			}
		}
	}
	if terminalID != "" {
		cmd.Env = append(cmd.Env, "ATTN_TERMINAL_ID="+terminalID, "ATTN_INSIDE_APP=1")
	}
	if len(inv.Args) > 0 && inv.Args[0] == "daemon" && (len(inv.Args) == 1 || inv.Args[1] == "ensure") {
		file, err := s.wsListener.File()
		if err != nil {
			s.T.Fatal(err)
		}
		cmd.ExtraFiles = []*os.File{file}
		cmd.Env = append(cmd.Env, "ATTN_HARNESS_WS_LISTENER_FD=3")
	}
	cmd.Env = append(cmd.Env, inv.Env...)
	if inv.Input != nil {
		cmd.Stdin = inv.Input
	} else if inv.Stdin != "" {
		cmd.Stdin = strings.NewReader(inv.Stdin)
	}
	return cmd
}

func closeExtraFiles(cmd *exec.Cmd) {
	for _, file := range cmd.ExtraFiles {
		_ = file.Close()
	}
}

func exitCode(t testing.TB, inv Invocation, err error) int {
	var exit *exec.ExitError
	switch {
	case err == nil:
		return 0
	case errors.As(err, &exit):
		return exit.ExitCode()
	default:
		t.Errorf("run attn %q: %v", inv.Args, err)
		return -1
	}
}

type Running struct {
	t       testing.TB
	args    []string
	process *os.Process
	mu      sync.Mutex
	grew    chan struct{}
	done    chan struct{}
	stdout  bytes.Buffer
	stderr  bytes.Buffer
	code    int
}

func (r *Running) Wait() Result {
	r.t.Helper()
	select {
	case <-r.done:
	case <-time.After(fakeagent.HangGuard):
		r.mu.Lock()
		stderr := r.stderr.String()
		r.mu.Unlock()
		r.t.Fatalf("attn %q still running after fakeagent.HangGuard=%s\nstderr:\n%s", r.args, fakeagent.HangGuard, stderr)
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	return Result{Stdout: r.stdout.String(), Stderr: r.stderr.String(), Code: r.code}
}

type runningStream struct {
	r   *Running
	buf *bytes.Buffer
}

func (w runningStream) Write(p []byte) (int, error) {
	w.r.mu.Lock()
	defer w.r.mu.Unlock()
	w.buf.Write(p)
	close(w.r.grew)
	w.r.grew = make(chan struct{})
	return len(p), nil
}

func (r *Running) AwaitStdout(text string) {
	r.t.Helper()
	r.await("stdout", &r.stdout, text, 1)
}

func (r *Running) AwaitStderr(text string) {
	r.t.Helper()
	r.await("stderr", &r.stderr, text, 1)
}

func (r *Running) AwaitStderrCount(text string, count int) {
	r.t.Helper()
	r.await("stderr", &r.stderr, text, count)
}

func (r *Running) Output() (stdout, stderr string) {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.stdout.String(), r.stderr.String()
}

func (r *Running) await(stream string, buf *bytes.Buffer, text string, count int) {
	r.t.Helper()
	deadline := time.After(fakeagent.HangGuard)
	for {
		r.mu.Lock()
		seen, grew := buf.String(), r.grew
		r.mu.Unlock()
		if strings.Count(seen, text) >= count {
			return
		}
		select {
		case <-grew:
		case <-r.done:
			r.mu.Lock()
			seen = buf.String()
			stdout, stderr := r.stdout.String(), r.stderr.String()
			r.mu.Unlock()
			if strings.Count(seen, text) < count {
				r.t.Fatalf("attn %q exited %d without writing %q %d times to %s\nstdout:\n%s\nstderr:\n%s", r.args, r.code, text, count, stream, stdout, stderr)
			}
			return
		case <-deadline:
			r.t.Fatalf("attn %q did not write %q %d times to %s within %s:\n%s", r.args, text, count, stream, fakeagent.HangGuard, seen)
		}
	}
}

// PID is the process id of the running command.
func (r *Running) PID() int { return r.process.Pid }

// Kill ends the command at once, without letting it clean up, and waits for it to exit.
func (r *Running) Kill() {
	r.t.Helper()
	_ = r.process.Kill()
	<-r.done
}

func (r *Running) Interrupt() Result {
	r.t.Helper()
	r.interrupt()
	return r.Wait()
}

func (r *Running) interrupt() {
	r.t.Helper()
	_ = r.process.Signal(syscall.SIGINT)
	select {
	case <-r.done:
	case <-time.After(fakeagent.HangGuard):
		r.t.Errorf("attn %q (pid %d) outlived SIGINT by %s", r.args, r.process.Pid, fakeagent.HangGuard)
		_ = r.process.Kill()
		<-r.done
	}
}
