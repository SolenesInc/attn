package query_test

import (
	"context"
	"io"
	"os"
	"path/filepath"
	"slices"
	"sync"
	"syscall"
	"testing"
	"testing/synctest"
	"time"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/claudesdk/query"
)

// TestCloseSignalsACLIThatStoppedListening: close() sends SIGTERM CloseGrace after it is called, also when stdin
// already ended (a prompt stream that ended) or a CLI that stopped reading holds the stdin write.
func TestCloseSignalsACLIThatStoppedListening(t *testing.T) {
	for _, tc := range []struct {
		name       string
		readsStdin bool
	}{
		{"stdin already ended", true},
		{"stdin write blocked", false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			synctest.Test(t, func(t *testing.T) {
				cli := newStubbornCLI(tc.readsStdin)
				ended := make(chan claudesdk.UserMessage)
				close(ended)
				q, err := query.Start(context.Background(), query.Params{
					Prompt:  query.Messages(ended),
					HostEnv: []string{},
					Spawn:   func(claudesdk.SpawnOptions) (claudesdk.SpawnedProcess, error) { return cli, nil },
				})
				if err != nil {
					t.Fatal(err)
				}
				synctest.Wait()
				start := time.Now()
				if err := q.Close(); err != nil {
					t.Fatal(err)
				}
				if got := cli.received(); !slices.Equal(got, []syscall.Signal{syscall.SIGTERM}) {
					t.Fatalf("the CLI received %v, want SIGTERM", got)
				}
				if waited := cli.diedAt.Sub(start); waited != claudesdk.CloseGrace {
					t.Fatalf("SIGTERM came %v after close, want %v", waited, claudesdk.CloseGrace)
				}
			})
		})
	}
}

// stubbornCLI ignores the end of stdin and dies on SIGTERM; without readsStdin it never reads stdin.
type stubbornCLI struct {
	stdinR, stdoutR, stderrR *io.PipeReader
	stdinW, stdoutW, stderrW *io.PipeWriter

	mu      sync.Mutex
	signals []syscall.Signal
	diedAt  time.Time
	died    chan struct{}
}

func newStubbornCLI(readsStdin bool) *stubbornCLI {
	c := &stubbornCLI{died: make(chan struct{})}
	c.stdinR, c.stdinW = io.Pipe()
	c.stdoutR, c.stdoutW = io.Pipe()
	c.stderrR, c.stderrW = io.Pipe()
	if readsStdin {
		go func() { _, _ = io.Copy(io.Discard, c.stdinR) }()
	}
	return c
}

func (c *stubbornCLI) Stdin() io.WriteCloser { return c.stdinW }
func (c *stubbornCLI) Stdout() io.ReadCloser { return c.stdoutR }
func (c *stubbornCLI) Stderr() io.ReadCloser { return c.stderrR }

func (c *stubbornCLI) Signal(sig syscall.Signal) error {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.signals = append(c.signals, sig)
	if sig == syscall.SIGTERM && c.diedAt.IsZero() {
		c.diedAt = time.Now()
		_ = c.stdinR.CloseWithError(io.ErrClosedPipe)
		_ = c.stdoutW.Close()
		_ = c.stderrW.Close()
		close(c.died)
	}
	return nil
}

func (c *stubbornCLI) Wait() (claudesdk.Opt[int], string) {
	<-c.died
	return claudesdk.Opt[int]{}, "SIGTERM"
}

func (c *stubbornCLI) received() []syscall.Signal {
	c.mu.Lock()
	defer c.mu.Unlock()
	return slices.Clone(c.signals)
}

// TestNothingTheCLIStartedOutlivesIt: once the CLI exits, the query driver kills what the CLI left running in its
// process group, also a leftover that holds the CLI's stdout open, and the query still ends (the group-kill deviation).
func TestNothingTheCLIStartedOutlivesIt(t *testing.T) {
	dir := t.TempDir()
	fifo := filepath.Join(dir, "leftover")
	if err := syscall.Mkfifo(fifo, 0o600); err != nil {
		t.Fatal(err)
	}
	claude := filepath.Join(dir, "claude")
	script := "#!/bin/sh\nexec 3>'" + fifo + "'\nsleep 300 &\nexit 0\n"
	if err := os.WriteFile(claude, []byte(script), 0o755); err != nil {
		t.Fatal(err)
	}
	q, err := query.Start(context.Background(), query.Params{
		Prompt:  query.Text("hello"),
		Options: claudesdk.Options{PathToClaudeCodeExecutable: claudesdk.Value(claude)},
		HostEnv: []string{"PATH=/usr/bin:/bin"},
	})
	if err != nil {
		t.Fatal(err)
	}
	leftover, err := os.Open(fifo)
	if err != nil {
		t.Fatal(err)
	}
	defer leftover.Close()
	<-q.Done()
	if _, err := io.ReadAll(leftover); err != nil {
		t.Fatal(err)
	}
}
