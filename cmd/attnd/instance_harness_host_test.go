package main

import (
	"bufio"
	"bytes"
	"context"
	"io"
	"os"
	"path/filepath"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/harnesshost"
	"github.com/victorarias/attn/internal/procreap"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/testworld"
)

func TestInstanceCleanStopsHarnessHostsAndTheirAgents(t *testing.T) {
	t.Parallel()
	fake := os.Getenv("ATTN_FAKEAGENT_BIN")
	if fake == "" {
		t.Fatal("ATTN_FAKEAGENT_BIN is unset: run this test through scripts/test-go.sh")
	}
	root, err := os.MkdirTemp("/tmp", "harness-clean-")
	if err != nil {
		t.Fatal(err)
	}
	defer os.RemoveAll(root)
	r := instanceResolved{Label: "test", DataDir: filepath.Join(root, "data"), AppPath: filepath.Join(root, "absent-app"), AppLocalData: filepath.Join(root, "app-data"), AppLock: filepath.Join(root, "app.lock")}
	agentBin := filepath.Join(root, "fake-acp-agent")
	if err := os.Symlink(fake, agentBin); err != nil {
		t.Fatal(err)
	}
	fifo := filepath.Join(root, "held")
	if err := syscall.Mkfifo(fifo, 0o600); err != nil {
		t.Fatal(err)
	}
	hosts := harnesshost.New(harnesshost.Config{DataRoot: r.DataDir, DaemonInstanceID: "d-clean", Artifact: ptyhost.Artifact{ID: "test", Path: testworld.SharedHostBinary(t)}})
	defer hosts.Close()
	t.Cleanup(func() { harnesshost.ReapDataDir(r.DataDir) })
	host, _, err := hosts.Start(context.Background(), harnesshost.Agent{ID: "chat-1", Argv: []string{agentBin, "--session-child", fifo}, Env: []string{"PATH=" + os.Getenv("PATH")}, Cwd: root})
	if err != nil {
		t.Fatal(err)
	}
	held, err := os.Open(fifo)
	if err != nil {
		t.Fatal(err)
	}
	defer held.Close()
	child := bufio.NewReader(held)
	if _, err := child.ReadString('\n'); err != nil {
		t.Fatal(err)
	}

	var out bytes.Buffer
	if err := cleanInstance(&out, r); err != nil {
		t.Fatalf("clean instance: %v\n%s", err, out.String())
	}
	if procreap.ProcessAlive(host.PID()) {
		t.Fatalf("harness host %d still runs after clean", host.PID())
	}
	if _, err := io.ReadAll(child); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(r.DataDir); !os.IsNotExist(err) {
		t.Fatalf("data dir after clean: %v, want it removed", err)
	}
}
