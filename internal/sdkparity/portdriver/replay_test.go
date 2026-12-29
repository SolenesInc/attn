package portdriver_test

import (
	"bytes"
	"encoding/json"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
)

// driverEnv names a build of the port's port_driver example.
const driverEnv = "ATTN_CLAUDESDK_DRIVER"

// TestMain runs this test binary as the stand-in claude when the out-of-process replay starts it under that name.
func TestMain(m *testing.M) {
	switch filepath.Base(os.Args[0]) {
	case "claude", fakeagent.ClaudeExitObserverName:
		fakeagent.Main()
	}
	os.Exit(m.Run())
}

// TestInForceScenariosReplayThroughTheRustDriver: the port starts the stand-in claude, and every replay channel, the
// lifecycle's signals and deaths among them, must match the reference's recording.
func TestInForceScenariosReplayThroughTheRustDriver(t *testing.T) {
	bin := os.Getenv(driverEnv)
	if bin == "" {
		t.Skipf("%s names no build of the port's port_driver example; make test-rust-claude-sdk builds one", driverEnv)
	}
	for _, e := range corpus.InForce(t) {
		t.Run(e.Name, func(t *testing.T) {
			if e.Scenario.Has(sdkparity.TagSlow) {
				t.Skip("a slow scenario waits on real timers for minutes")
			}
			t.Parallel()
			replayThrough(t, e, func(stand standInRun) channels { return driveRust(t, bin, e, stand) })
		})
	}
}

func driveRust(t *testing.T, bin string, e corpus.Entry, stand standInRun) channels {
	t.Helper()
	out := t.TempDir()
	run, err := json.Marshal(map[string]any{
		"scenario": stand.scenario, "executable": stand.claude, "cwd": stand.work, "out": out,
		"mcpServers": replayMCPServers(e.Scenario),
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
		t.Fatalf("the port driver: %v\n%s", err, output)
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
	return channels{yielded: read("yielded"), callbacks: read("callbacks"), calls: read("calls"), errors: read("errors")}
}

type channels struct {
	yielded, callbacks, calls, errors []json.RawMessage
}

// standInRun is a run root where the test binary stands in for claude, and what a driver is given to run in it.
type standInRun struct {
	scenario, claude, work string
	env                    []string
}

func replayThrough(t *testing.T, e corpus.Entry, drive func(standInRun) channels) {
	t.Helper()
	self, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	corpusDir, err := filepath.Abs("../corpus")
	if err != nil {
		t.Fatal(err)
	}
	root := t.TempDir()
	bin, tap, work := filepath.Join(root, "bin"), filepath.Join(root, "tap"), filepath.Join(root, "work")
	for _, dir := range []string{bin, tap, work} {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			t.Fatal(err)
		}
	}
	for name, content := range e.Scenario.Files {
		path := filepath.Join(root, name)
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(content), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	claude := filepath.Join(bin, "claude")
	if err := os.Symlink(self, claude); err != nil {
		t.Fatal(err)
	}
	stream := fakeagent.ClaudeStream{Scenario: filepath.Join(corpusDir, "scenarios", e.Name+".json"), Out: tap}
	if e.Scenario.CLI == nil {
		stream.Recording = filepath.Join(corpusDir, "recordings", e.Name)
	}
	if err := fakeagent.WriteClaudeStream(bin, stream); err != nil {
		t.Fatal(err)
	}
	env := append(hostEnv(e.Scenario), "CLAUDE_CONFIG_DIR="+filepath.Join(root, "home", ".claude"))
	out := drive(standInRun{scenario: stream.Scenario, claude: claude, work: work, env: env})
	if left, _ := os.ReadDir(filepath.Join(root, "home", ".claude", "spares")); len(left) > 0 {
		t.Errorf("%d spare folders outlive the run, the first %s", len(left), left[0].Name())
	}
	if err := sdkparity.AwaitProcessLogs(tap); err != nil {
		t.Fatal(err)
	}
	spawns, wires, err := sdkparity.ReadProcessLogs(tap)
	if err != nil {
		t.Fatal(err)
	}
	meta := e.Recording.Meta
	meta.SDK = pinnedSDK(t)
	got := sdkparity.Recording{Meta: meta, Wire: sdkparity.MergeWire(spawns, wires)}
	for _, s := range spawns {
		got.Spawns = append(got.Spawns, sdkparity.Spawn{Argv: s.Argv[1:], Env: sdkparity.EnvDelta(env, s.Env), Cwd: s.Cwd})
	}
	got.Yielded, got.Callbacks, got.Calls, got.Errors = out.yielded, out.callbacks, out.calls, out.errors
	got = withoutSpawnHook(sdkparity.Portable(got, root))
	sdkparity.Compare(t, withoutSpawnHook(*e.Recording), got, sdkparity.Replay)
}

func pinnedSDK(t testing.TB) string {
	t.Helper()
	data, err := corpus.FS.ReadFile("pin.json")
	if err != nil {
		t.Fatal(err)
	}
	var pin struct {
		SDK string `json:"sdk"`
	}
	if err := json.Unmarshal(data, &pin); err != nil {
		t.Fatal(err)
	}
	return pin.SDK
}

func withoutSpawnHook(r sdkparity.Recording) sdkparity.Recording {
	r.Callbacks = slices.DeleteFunc(slices.Clone(r.Callbacks), func(line json.RawMessage) bool {
		var c struct {
			Callback string `json:"callback"`
		}
		return json.Unmarshal(line, &c) == nil && c.Callback == "spawnClaudeCodeProcess"
	})
	return r
}

// hostEnv is the environment a replay gives the port: a fixed stand-in for the base environment with the
// scenario's parent variables on top.
func hostEnv(sc sdkparity.Scenario) []string {
	env := []string{
		"PATH=/usr/bin:/bin", "HOME=/sdk-parity/home", "USER=sdk-parity", "CLAUDE_CODE_ENTRYPOINT=attn",
	}
	for k, v := range sc.ParentEnv {
		env = slices.DeleteFunc(env, func(kv string) bool { return len(kv) > len(k) && kv[:len(k)+1] == k+"=" })
		env = append(env, k+"="+v)
	}
	slices.Sort(env)
	return env
}

func replayMCPServers(sc sdkparity.Scenario) map[string]json.RawMessage {
	entries := map[string]json.RawMessage{}
	for name, spec := range sc.MCP {
		var e any
		switch spec.Transport {
		case sdkparity.MCPStdio:
			e = map[string]any{"type": "stdio", "command": "<root>/bin/fake-mcp", "args": []string{name, "<root>/mcp/" + name + ".json"}}
		case sdkparity.MCPHTTP, sdkparity.MCPSSE:
			c := map[string]any{"type": string(spec.Transport), "url": "http://127.0.0.1:<port>/mcp/" + name}
			if len(spec.Headers) > 0 {
				c["headers"] = spec.Headers
			}
			e = c
		default:
			continue
		}
		entries[name], _ = json.Marshal(e)
	}
	return entries
}
