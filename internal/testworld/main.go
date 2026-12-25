package testworld

import (
	"context"
	"fmt"
	"log"
	"os"
	"os/signal"
	"path/filepath"
	"runtime/debug"
	"strings"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/buildinfo"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/fakessh"
	"github.com/victorarias/attn/internal/ingest"
	"github.com/victorarias/attn/internal/script"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/toolhome"
)

var processDir string

func shellWithNoProfile() string {
	return filepath.Join(processDir, "login-shell")
}

// serveScript makes the test binary the child that script.Run starts.
func serveScript() {
	if len(os.Args) < 2 || os.Args[1] != script.Command {
		return
	}
	if err := script.Serve(os.Stdin, os.Stdout); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	os.Exit(0)
}

const ingestCommand = "_testworld-ingest"

// serveIngest makes the test binary the child that testworld.StartIngest starts.
func serveIngest() {
	if len(os.Args) < 2 || os.Args[1] != ingestCommand {
		return
	}
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	if err := ingest.RunFromEnv(ctx, os.Stderr); err != nil {
		log.Printf("attn-ingest: %v", err)
		os.Exit(1)
	}
	os.Exit(0)
}

// Update tests read the Rust attnd, 236 MB, into 56 GB of garbage. Without a limit the process took 5.3 to 7.3 GB, and
// with this one 2.3 GB in the same time (oma and landing-runner, 2026-12-25).
const testProcessMemory = 2 << 30

func Main(m *testing.M, env ...string) int {
	debug.SetMemoryLimit(testProcessMemory)
	startEnv = os.Environ()
	fakessh.Main()
	serveScript()
	serveIngest()
	stepclock.Process()
	dir, err := os.MkdirTemp("", "attn-test-process-*")
	if err != nil {
		panic("testworld.Main: " + err.Error())
	}
	defer os.RemoveAll(dir)
	processDir = dir
	if err := os.WriteFile(shellWithNoProfile(), []byte("#!/bin/sh\n[ \"$1\" = -l ] && shift\nexec /bin/sh \"$@\"\n"), 0o755); err != nil {
		panic("testworld.Main: " + err.Error())
	}
	config.ScopeTestEnvironment(filepath.Join(dir, "data"))
	toolHome := filepath.Join(dir, "toolhome")
	if err := os.MkdirAll(toolHome, 0o700); err != nil {
		panic("testworld.Main: " + err.Error())
	}
	_ = os.Setenv(toolhome.EnvVar, toolHome)
	_ = os.Setenv("CODEX_HOME", filepath.Join(toolHome, ".codex"))
	_ = os.Unsetenv("CLAUDE_CONFIG_DIR")
	_ = os.Setenv("GIT_CONFIG_GLOBAL", os.DevNull)
	_ = os.Setenv("GIT_CONFIG_NOSYSTEM", "1")
	for _, pair := range env {
		key, value, _ := strings.Cut(pair, "=")
		_ = os.Setenv(key, value)
	}
	buildinfo.SnapshotFormat = attnBinarySnapshotFormat()
	runEnv = os.Environ()
	return m.Run()
}
