package ptybackend_test

import (
	"context"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/ptybackend"
	"github.com/victorarias/attn/internal/testworld"
)

func TestServedTerminalsAreAPTYHostToTheDaemonsBackend(t *testing.T) {
	terms := testworld.NewTerminals(t)
	for _, pair := range terms.ServePTYHost(t, nil) {
		key, value, _ := strings.Cut(pair, "=")
		t.Setenv(key, value)
	}
	data, err := os.MkdirTemp("", "fph")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(data) })
	cwd := filepath.Join(data, "shop")
	if err := os.Mkdir(cwd, 0o700); err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	daemon := func() (ptybackend.TestBackend, chan ptybackend.ExitInfo, chan pty.Observation) {
		backend, err := ptybackend.NewTestBackend(t, ptybackend.WorkerBackendConfig{DataRoot: data, DaemonInstanceID: "contract", BinaryPath: os.Getenv("ATTN_PTY_HOST_BINARY"), Logf: t.Logf})
		if err != nil {
			t.Fatal(err)
		}
		exits, states := make(chan ptybackend.ExitInfo, 4), make(chan pty.Observation, 16)
		backend.SetExitHandler(func(info ptybackend.ExitInfo) { exits <- info })
		backend.SetStateHandler(func(_ harness.TerminalID, obs pty.Observation) { states <- obs })
		t.Cleanup(func() { _ = backend.Shutdown(ctx) })
		return backend, exits, states
	}

	first, _, states := daemon()
	argv := []string{"/bin/claude", "--plugin-dir", "/mods"}
	if err := first.Spawn(ctx, ptybackend.SpawnOptions{ID: "t1", Agent: "claude", CWD: cwd, AgentArgv: argv, Cols: 100, Rows: 30}); err != nil {
		t.Fatalf("spawn on the fake host: %v", err)
	}
	term := terms.Terminal("t1")
	if term == nil || !slices.Equal(term.Options.AgentArgv, argv) || term.Options.Cols != 100 {
		t.Fatalf("the terminal the test sees = %+v, want argv %q at 100 columns", term, argv)
	}
	_, stream, err := first.Attach(ctx, "t1", "app")
	if err != nil {
		t.Fatalf("attach: %v", err)
	}
	if err := first.Input(ctx, "t1", []byte("fix the build\r")); err != nil {
		t.Fatalf("input: %v", err)
	}
	if got := term.Submitted(); !slices.Equal(got, []string{"fix the build"}) {
		t.Fatalf("submitted = %q, want the typed prompt once the input call returns", got)
	}
	var shown strings.Builder
	for !strings.Contains(shown.String(), "❯ fix the build") {
		event, ok := <-stream.Events()
		if !ok {
			t.Fatalf("the attached stream ended after %q", shown.String())
		}
		shown.Write(event.Data)
	}
	term.ProgramStatus("idle")
	if obs := <-states; obs.Claim != "idle" || obs.Source != pty.SourceProgramStatus {
		t.Fatalf("state = %+v, want idle from the program status", obs)
	}
	_ = stream.Close()
	_ = first.Shutdown(ctx)

	second, _, _ := daemon()
	if report, err := second.Recover(ctx); err != nil || report.Recovered != 1 {
		t.Fatalf("recover after a daemon restart = %+v, %v; want the one terminal", report, err)
	}
	if info, err := second.SessionInfo(ctx, "t1"); err != nil || !info.Running || info.LastSignal.Claim != "idle" {
		t.Fatalf("info after the restart = %+v, %v; want running and idle", info, err)
	}
	screen, err := second.ScreenSnapshot(ctx, "t1")
	if err != nil || screen.Screen == nil || !strings.Contains(screen.Screen.Text, "fix the build") {
		t.Fatalf("screen after the restart = %+v, %v; want the prompt", screen, err)
	}
	stall := term.Stall(true, nil)
	third, exits, _ := daemon()
	if report, err := third.Recover(ctx); err != nil || report.Missing != 1 {
		t.Fatalf("recover while the terminal stalls = %+v, %v; want it missing", report, err)
	}
	if alive, err := third.SessionLikelyAlive(ctx, "t1"); !alive || err != nil {
		t.Fatalf("the stalled terminal likely alive = %v, %v; want alive", alive, err)
	}
	stall.Await()
	stall.Release()
	if report, err := third.Recover(ctx); err != nil || report.Recovered != 1 {
		t.Fatalf("recover once the terminal answers = %+v, %v; want it recovered", report, err)
	}
	term.Exit(3)
	if exit := <-exits; exit.ID != "t1" || exit.ExitCode != 3 {
		t.Fatalf("exit = %+v, want t1 with code 3", exit)
	}
	if err := third.Remove(ctx, "t1"); err != nil {
		t.Fatalf("remove: %v", err)
	}
	if alive, err := third.SessionLikelyAlive(ctx, "t1"); alive || err != nil {
		t.Fatalf("a removed terminal likely alive = %v, %v; want gone", alive, err)
	}
	terms.OnNextSpawn(func(quick *testworld.Terminal) { quick.Exit(1) })
	if err := third.Spawn(ctx, ptybackend.SpawnOptions{ID: "t2", Agent: "claude", CWD: cwd, AgentArgv: argv, Cols: 100, Rows: 30}); err != nil {
		t.Fatalf("spawn a terminal that exits at once: %v", err)
	}
	if exit := <-exits; exit.ID != "t2" || exit.ExitCode != 1 {
		t.Fatalf("exit = %+v, want t2 with code 1 from inside its spawn", exit)
	}
}
