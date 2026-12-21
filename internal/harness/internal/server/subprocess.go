package server

import (
	"bytes"
	"cmp"
	"context"
	"errors"
	"fmt"
	"os/exec"
	"sync"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/harness"
)

var ErrStopping = errors.New("server: stopping")

const defaultPollInterval = 25 * time.Millisecond

type TailBuffer struct {
	mu    sync.Mutex
	limit int
	buf   bytes.Buffer
}

func NewTailBuffer(limit int) *TailBuffer { return &TailBuffer{limit: limit} }

func (b *TailBuffer) Write(p []byte) (int, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.buf.Write(p)
	if b.limit > 0 {
		if over := b.buf.Len() - b.limit; over > 0 {
			b.buf.Next(over)
		}
	}
	return len(p), nil
}

func (b *TailBuffer) String() string {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.String()
}

type SubprocessConfig struct {
	Host          harness.Host
	WaitName      string
	StartTimeout  time.Duration
	StopGrace     time.Duration
	PollInterval  time.Duration
	Poll          func(ctx context.Context) (ready bool, err error)
	Stop          func(pid int)
	OnExited      func(waitErr error) error
	OnTimeout     func(lastErr error) error
	OnStopFail    func(waitErr error) error
	OnStopTimeout func() error
}

func RunSubprocess(ctx context.Context, cmd *exec.Cmd, cfg SubprocessConfig) error {
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
	if err := cmd.Start(); err != nil {
		return err
	}
	pid := cmd.Process.Pid
	exited := make(chan error, 1)
	if !cfg.Host.Life().Go(cfg.WaitName, func() { exited <- cmd.Wait() }) {
		_ = syscall.Kill(-pid, syscall.SIGKILL)
		return ErrStopping
	}
	pollInterval := cfg.PollInterval
	if pollInterval <= 0 {
		pollInterval = defaultPollInterval
	}
	startCtx, cancel := context.WithTimeout(ctx, cfg.StartTimeout)
	defer cancel()
	var lastErr error
	for {
		ready, err := cfg.Poll(startCtx)
		if ready {
			break
		}
		lastErr = err
		timer := time.NewTimer(pollInterval)
		select {
		case waitErr := <-exited:
			timer.Stop()
			if cfg.OnExited != nil {
				return cfg.OnExited(waitErr)
			}
			return fmt.Errorf("process exited before answering: %w", waitErr)
		case <-startCtx.Done():
			timer.Stop()
			_ = syscall.Kill(-pid, syscall.SIGKILL)
			<-exited
			if cfg.OnTimeout != nil {
				return cfg.OnTimeout(cmp.Or(lastErr, startCtx.Err()))
			}
			return fmt.Errorf("process did not answer within %s: %w", cfg.StartTimeout, startCtx.Err())
		case <-timer.C:
		}
	}
	if cfg.Stop != nil {
		cfg.Stop(pid)
	} else {
		_ = syscall.Kill(pid, syscall.SIGTERM)
	}
	if cfg.StopGrace > 0 {
		stopTimer := time.NewTimer(cfg.StopGrace)
		defer stopTimer.Stop()
		select {
		case waitErr := <-exited:
			if waitErr != nil && cfg.OnStopFail != nil {
				return cfg.OnStopFail(waitErr)
			}
			return nil
		case <-stopTimer.C:
			_ = syscall.Kill(-pid, syscall.SIGKILL)
			<-exited
			if cfg.OnStopTimeout != nil {
				return cfg.OnStopTimeout()
			}
			return nil
		case <-ctx.Done():
			_ = syscall.Kill(-pid, syscall.SIGKILL)
			<-exited
			if cfg.OnStopTimeout != nil {
				return cfg.OnStopTimeout()
			}
			return nil
		}
	}
	select {
	case waitErr := <-exited:
		if waitErr != nil && cfg.OnStopFail != nil {
			return cfg.OnStopFail(waitErr)
		}
		return nil
	case <-startCtx.Done():
		_ = syscall.Kill(-pid, syscall.SIGKILL)
		<-exited
		if cfg.OnStopTimeout != nil {
			return cfg.OnStopTimeout()
		}
		return startCtx.Err()
	}
}
