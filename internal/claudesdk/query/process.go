package query

import (
	"bufio"
	"context"
	"errors"
	"io"
	"io/fs"
	"net"
	"os"
	"os/exec"
	"sync"
	"syscall"

	"golang.org/x/sys/unix"

	"github.com/victorarias/attn/internal/claudesdk"
)

func spawn(l claudesdk.Launch, o claudesdk.Options, fallback claudesdk.SpawnClaudeCodeProcess, signal context.Context) (claudesdk.SpawnedProcess, error) {
	start := o.SpawnClaudeCodeProcess
	if start == nil {
		start = fallback
	}
	if start == nil {
		start = Exec
	}
	return start(claudesdk.SpawnOptions{Command: l.Command, Args: l.Args, Cwd: l.Dir, Env: l.Env, Signal: signal})
}

func Exec(o claudesdk.SpawnOptions) (claudesdk.SpawnedProcess, error) {
	if o.Cwd != "" {
		if _, err := os.Stat(o.Cwd); errors.Is(err, fs.ErrNotExist) {
			return nil, &claudesdk.LaunchFailedError{Cwd: o.Cwd}
		}
	}
	cmd := exec.Command(o.Command, o.Args...)
	cmd.Env, cmd.Dir = o.Env, o.Cwd
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
	p := &execProcess{cmd: cmd}
	var err error
	if p.stdout, err = cmd.StdoutPipe(); err != nil {
		return nil, err
	}
	if p.stderr, err = cmd.StderrPipe(); err != nil {
		return nil, err
	}
	cliStdin, stdin, err := stdinSocket()
	if err != nil {
		return nil, err
	}
	defer cliStdin.Close()
	cmd.Stdin, p.stdin = cliStdin, stdin
	if err := cmd.Start(); err != nil {
		_ = stdin.Close()
		if errors.Is(err, fs.ErrNotExist) || errors.Is(err, exec.ErrNotFound) {
			return nil, &claudesdk.ExecutableNotFoundError{Path: o.Command}
		}
		return nil, err
	}
	p.exited = make(chan struct{})
	go p.waitThenKillGroup()
	return p, nil
}

func stdinSocket() (*os.File, *stdinWriter, error) {
	syscall.ForkLock.RLock()
	fds, err := unix.Socketpair(unix.AF_UNIX, unix.SOCK_STREAM, 0)
	if err == nil {
		syscall.CloseOnExec(fds[0])
		syscall.CloseOnExec(fds[1])
	}
	syscall.ForkLock.RUnlock()
	if err != nil {
		return nil, nil, err
	}
	cli, ours := os.NewFile(uintptr(fds[0]), "stdin"), os.NewFile(uintptr(fds[1]), "stdin-writer")
	defer ours.Close()
	conn, err := net.FileConn(ours)
	if err != nil {
		_ = cli.Close()
		return nil, nil, err
	}
	return cli, &stdinWriter{conn.(*net.UnixConn)}, nil
}

type stdinWriter struct{ *net.UnixConn }

func (w *stdinWriter) Close() error {
	return errors.Join(w.CloseWrite(), w.UnixConn.Close())
}

type execProcess struct {
	cmd    *exec.Cmd
	stdin  io.WriteCloser
	stdout io.ReadCloser
	stderr io.ReadCloser
	exited chan struct{}
	status *syscall.WaitStatus
}

func (p *execProcess) Stdin() io.WriteCloser           { return p.stdin }
func (p *execProcess) Stdout() io.ReadCloser           { return p.stdout }
func (p *execProcess) Stderr() io.ReadCloser           { return p.stderr }
func (p *execProcess) Signal(sig syscall.Signal) error { return p.cmd.Process.Signal(sig) }

func (p *execProcess) waitThenKillGroup() {
	state, err := p.cmd.Process.Wait()
	_ = syscall.Kill(-p.cmd.Process.Pid, syscall.SIGKILL)
	if err == nil {
		status := state.Sys().(syscall.WaitStatus)
		p.status = &status
	}
	close(p.exited)
}

func (p *execProcess) Wait() (claudesdk.Opt[int], string) {
	<-p.exited
	for _, pipe := range []io.Closer{p.stdin, p.stdout, p.stderr} {
		_ = pipe.Close()
	}
	switch {
	case p.status == nil:
		return claudesdk.Opt[int]{}, ""
	case p.status.Signaled():
		return claudesdk.Opt[int]{}, signalName(p.status.Signal())
	}
	return claudesdk.Value(p.status.ExitStatus()), ""
}

func signalName(sig syscall.Signal) string {
	switch sig {
	case syscall.SIGTERM:
		return "SIGTERM"
	case syscall.SIGKILL:
		return "SIGKILL"
	case syscall.SIGINT:
		return "SIGINT"
	case syscall.SIGHUP:
		return "SIGHUP"
	}
	return sig.String()
}

// read steps every stdout line, then the exit once stdout and stderr ended. A final line with no newline is
// dropped, as the SDK drops it.
func (q *Query) read() {
	var stderr sync.WaitGroup
	stderr.Go(q.readStderr)
	lines := bufio.NewReader(q.proc.Stdout())
	for {
		line, err := lines.ReadBytes('\n')
		if err != nil {
			break
		}
		q.step(claudesdk.Line{At: now(), Text: line[:len(line)-1]})
	}
	stderr.Wait()
	code, signal := q.proc.Wait()
	q.stdin.abandon()
	removeParkingFolder(q.parking)
	q.mu.Lock()
	q.exited = true
	q.mu.Unlock()
	close(q.gone)
	q.step(claudesdk.Exited{At: now(), Code: code, Signal: signal})
}

func (q *Query) readStderr() {
	lines := bufio.NewReader(q.proc.Stderr())
	for {
		line, err := lines.ReadString('\n')
		if line != "" && q.options.Stderr != nil {
			q.options.Stderr(line)
		}
		if err != nil {
			return
		}
	}
}

// lineWriter writes stdin lines in order on its own goroutine, so a CLI that stops reading never blocks a step.
type lineWriter struct {
	w       io.WriteCloser
	mu      sync.Mutex
	wake    chan struct{}
	lines   [][]byte
	closing bool
	gone    bool
	closed  chan struct{}
}

func newLineWriter(w io.WriteCloser) *lineWriter {
	return &lineWriter{w: w, wake: make(chan struct{}, 1), closed: make(chan struct{})}
}

func (lw *lineWriter) write(line []byte) {
	lw.mu.Lock()
	lw.lines = append(lw.lines, append(append([]byte(nil), line...), '\n'))
	lw.mu.Unlock()
	lw.signal()
}

// close ends stdin once every queued line is written.
func (lw *lineWriter) close() {
	lw.mu.Lock()
	lw.closing = true
	lw.mu.Unlock()
	lw.signal()
}

// abandon stops the writer once the CLI is gone.
func (lw *lineWriter) abandon() {
	lw.mu.Lock()
	lw.gone = true
	lw.mu.Unlock()
	lw.signal()
}

func (lw *lineWriter) signal() {
	select {
	case lw.wake <- struct{}{}:
	default:
	}
}

func (lw *lineWriter) run() {
	defer close(lw.closed)
	for range lw.wake {
		lw.mu.Lock()
		lines, closing, gone := lw.lines, lw.closing, lw.gone
		lw.lines = nil
		lw.mu.Unlock()
		for _, line := range lines {
			if _, err := lw.w.Write(line); err != nil {
				break
			}
		}
		if closing {
			_ = lw.w.Close()
			return
		}
		if gone {
			return
		}
	}
}
