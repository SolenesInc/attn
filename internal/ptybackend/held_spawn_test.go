package ptybackend_test

import (
	"context"
	"errors"
	"os"
	"strings"
	"sync"
	"testing"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/ptybackend"
	"github.com/victorarias/attn/internal/testworld"
)

func TestATerminalTheHostTakesLongToStartIsAskedForOnceAndStarts(t *testing.T) {
	terms, backend, spawn := servedBackend(t)
	ctx := context.Background()
	if err := spawn(ctx, "closing"); err != nil {
		t.Fatal(err)
	}
	asked, answer := holdNextSpawn(t, terms)
	started := make(chan error, 1)
	go func() { started <- spawn(ctx, "slow") }()
	awaitAsked(t, asked, started)

	removal := terms.Terminal("closing").HoldRemoval()
	if err := backend.Remove(ctx, "closing"); !errors.Is(err, os.ErrDeadlineExceeded) {
		t.Fatalf("a removal the host never answers = %v, want the backend's longest limit on a host call to pass", err)
	}
	removal.Await()
	removal.Release()

	select {
	case err := <-started:
		t.Fatalf("the spawn returned %v while the host was still starting its terminal", err)
	default:
	}
	answer()
	if err := <-started; err != nil {
		t.Fatalf("spawn once the host had started the terminal: %v", err)
	}
	if info, err := backend.SessionInfo(ctx, "slow"); err != nil || !info.Running {
		t.Fatalf("the slow terminal = %+v, %v; want it running", info, err)
	}
}

func TestCancellingAStartTheHostHasNotAnsweredEndsItAtOnce(t *testing.T) {
	terms, backend, spawn := servedBackend(t)
	asked, _ := holdNextSpawn(t, terms)
	ctx, cancel := context.WithCancel(context.Background())
	started := make(chan error, 1)
	go func() { started <- spawn(ctx, "cancelled") }()
	awaitAsked(t, asked, started)
	cancel()
	if err := <-started; !errors.Is(err, context.Canceled) {
		t.Fatalf("a cancelled start = %v, want it cancelled while the host still holds it", err)
	}
	if _, err := backend.SessionInfo(context.Background(), "cancelled"); !errors.Is(err, pty.ErrSessionNotFound) {
		t.Fatalf("the cancelled terminal = %v, want none", err)
	}
}

func servedBackend(t *testing.T) (*testworld.Terminals, ptybackend.RecoverableRuntime, func(context.Context, harness.TerminalID) error) {
	t.Helper()
	terms := testworld.NewTerminals(t)
	for _, pair := range terms.ServePTYHost(t, nil) {
		key, value, _ := strings.Cut(pair, "=")
		t.Setenv(key, value)
	}
	data, err := os.MkdirTemp("/tmp", "held-spawn")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(data) })
	backend, err := ptybackend.NewTestBackend(t, ptybackend.WorkerBackendConfig{DataRoot: data, DaemonInstanceID: "held-spawn", BinaryPath: os.Getenv("ATTN_PTY_HOST_BINARY"), Logf: t.Logf})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = backend.Shutdown(context.Background()) })
	return terms, backend, func(ctx context.Context, id harness.TerminalID) error {
		return backend.Spawn(ctx, ptybackend.SpawnOptions{ID: id, Agent: "claude", CWD: data, AgentArgv: []string{"/bin/claude"}, Cols: 80, Rows: 24})
	}
}

func awaitAsked(t *testing.T, asked <-chan struct{}, started <-chan error) {
	t.Helper()
	select {
	case <-asked:
	case err := <-started:
		t.Fatalf("the spawn returned %v before the host was asked to start its terminal", err)
	}
}

func holdNextSpawn(t *testing.T, terms *testworld.Terminals) (asked <-chan struct{}, answer func()) {
	t.Helper()
	reached, answered := make(chan struct{}), make(chan struct{})
	answer = sync.OnceFunc(func() { close(answered) })
	t.Cleanup(answer)
	terms.OnNextSpawn(func(*testworld.Terminal) {
		close(reached)
		<-answered
	})
	return reached, answer
}
