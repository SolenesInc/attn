package query_test

import (
	"bytes"
	"encoding/json"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
	"github.com/victorarias/attn/internal/sdkparity/portdriver"
)

// rustDriverEnv names a build of rust/attn-claude-sdk's port_driver example.
const rustDriverEnv = "ATTN_CLAUDESDK_DRIVER"

// TestInForceScenariosReplayThroughTheRustDriver is the out-of-process replay with the Rust port in the Go port's
// place: it starts the stand-in claude, and every replay channel must match the reference's recording.
func TestInForceScenariosReplayThroughTheRustDriver(t *testing.T) {
	bin := os.Getenv(rustDriverEnv)
	if bin == "" {
		t.Skipf("%s names no Rust port driver; make test-rust-claude-sdk builds one", rustDriverEnv)
	}
	for _, e := range corpus.InForce(t) {
		t.Run(e.Name, func(t *testing.T) {
			if e.Scenario.Has(sdkparity.TagSlow) {
				t.Skip("a slow scenario waits on real timers for minutes")
			}
			t.Parallel()
			replayThrough(t, e, func(stand standInRun) portdriver.Channels { return driveRust(t, bin, e, stand) })
		})
	}
}

func driveRust(t *testing.T, bin string, e corpus.Entry, stand standInRun) portdriver.Channels {
	t.Helper()
	out := t.TempDir()
	run, err := json.Marshal(map[string]any{
		"scenario": stand.scenario, "executable": stand.claude, "cwd": stand.work, "out": out,
		"mcpServers": portdriver.ReplayMCPServers(e.Scenario),
	})
	if err != nil {
		t.Fatal(err)
	}
	runFile := filepath.Join(out, "run.json")
	if err := os.WriteFile(runFile, run, 0o644); err != nil {
		t.Fatal(err)
	}
	cmd := exec.CommandContext(t.Context(), bin, runFile)
	cmd.Env, cmd.Dir = stand.env, stand.work
	if output, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("the Rust port driver: %v\n%s", err, output)
	}
	read := func(name string) []json.RawMessage {
		data, err := os.ReadFile(filepath.Join(out, name+".jsonl"))
		if err != nil {
			t.Fatal(err)
		}
		var lines []json.RawMessage
		for _, line := range slices.Collect(bytes.Lines(data)) {
			lines = append(lines, bytes.TrimRight(line, "\n"))
		}
		return lines
	}
	return portdriver.Channels{Yielded: read("yielded"), Callbacks: read("callbacks"), Calls: read("calls"), Errors: read("errors")}
}
