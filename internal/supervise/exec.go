package supervise

import (
	"io"
	"os"
	"os/exec"
	"sync"
	"syscall"
)

// StartCommand starts cmd as the leader of its own process group. The group ends with it, when it is killed and when it exits
// on its own.
func StartCommand(cmd *exec.Cmd, log io.Writer) (Process, error) {
	cmd.Stdout = log
	cmd.Stderr = log
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
	if err := cmd.Start(); err != nil {
		return nil, err
	}
	return &execProcess{cmd: cmd}, nil
}

// execProcess signals the group only while its leader is uncollected, because after that its number can belong to others.
type execProcess struct {
	cmd       *exec.Cmd
	mu        sync.Mutex
	collected bool
}

func (p *execProcess) Wait() Exit {
	awaitUncollected(p.cmd.Process.Pid)
	p.mu.Lock()
	defer p.mu.Unlock()
	_ = p.killGroup()
	err := p.cmd.Wait()
	p.collected = true
	return ExitOf(p.cmd, err)
}

func (p *execProcess) killGroup() error {
	return syscall.Kill(-p.cmd.Process.Pid, syscall.SIGKILL)
}

// ExitOf describes how a command ended, from what its Wait returned.
func ExitOf(cmd *exec.Cmd, err error) Exit {
	exit := Exit{}
	if err != nil {
		exit.Error = err.Error()
	}
	if state := cmd.ProcessState; state != nil {
		if code := state.ExitCode(); code >= 0 {
			exit.ExitCode = &code
		}
		if status, ok := state.Sys().(syscall.WaitStatus); ok && status.Signaled() {
			exit.Signal = status.Signal().String()
		}
	}
	return exit
}

func (p *execProcess) Kill() error {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.collected {
		return os.ErrProcessDone
	}
	return p.killGroup()
}
