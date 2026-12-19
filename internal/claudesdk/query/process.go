package query

import (
	"bufio"
	"errors"
	"io"
	"io/fs"
	"os/exec"
	"sync"
	"syscall"

	"github.com/victorarias/attn/internal/claudesdk"
)

func spawn(l claudesdk.Launch, o claudesdk.Options, fallback claudesdk.SpawnClaudeCodeProcess) (claudesdk.SpawnedProcess, error) {
	start := o.SpawnClaudeCodeProcess
	if start == nil {
		start = fallback
	}
	if start != nil {
		return start(claudesdk.SpawnOptions{Command: l.Command, Args: l.Args, Cwd: l.Dir, Env: l.Env})
	}
	cmd := exec.Command(l.Command, l.Args...)
	cmd.Env, cmd.Dir = l.Env, l.Dir
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
	p := &execProcess{cmd: cmd}
	var err error
	if p.stdin, err = cmd.StdinPipe(); err != nil {
		return nil, err
	}
	if p.stdout, err = cmd.StdoutPipe(); err != nil {
		return nil, err
	}
	if p.stderr, err = cmd.StderrPipe(); err != nil {
		return nil, err
	}
	if err := cmd.Start(); err != nil {
		if errors.Is(err, fs.ErrNotExist) || errors.Is(err, exec.ErrNotFound) {
			return nil, &claudesdk.ExecutableNotFoundError{Path: l.Command}
		}
		return nil, err
	}
	p.exited = make(chan struct{})
	go p.reap()
	return p, nil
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

// reap waits for the CLI to exit, then kills what it left running in its process group, attn's addition to the SDK's
// close order (the group-kill deviation). The kill also ends a pipe a leftover held open, so reading stdout to its end
// still ends. It waits on the process, not on exec.Cmd, which would close stdout before every line was read.
func (p *execProcess) reap() {
	state, err := p.cmd.Process.Wait()
	_ = syscall.Kill(-p.cmd.Process.Pid, syscall.SIGKILL)
	if err == nil {
		status := state.Sys().(syscall.WaitStatus)
		p.status = &status
	}
	close(p.exited)
}

// Wait returns the CLI's exit once stdout and stderr were read to their end, and releases the pipes.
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
}

func newLineWriter(w io.WriteCloser) *lineWriter {
	return &lineWriter{w: w, wake: make(chan struct{}, 1)}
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
