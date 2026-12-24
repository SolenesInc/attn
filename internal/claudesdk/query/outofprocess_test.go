package query_test

import (
	"os"
	"path/filepath"
	"slices"
	"syscall"
	"testing"

	"golang.org/x/sys/unix"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/claudesdk/query"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
	"github.com/victorarias/attn/internal/sdkparity/portdriver"
)

// TestMain runs this test binary as the stand-in claude when the out-of-process replay starts it under that name.
func TestMain(m *testing.M) {
	switch filepath.Base(os.Args[0]) {
	case "claude", fakeagent.ClaudeExitObserverName:
		fakeagent.Main()
	}
	os.Exit(m.Run())
}

// TestInForceScenariosReplayOutOfProcess is the process replay with real processes: the query driver starts the
// stand-in executable through os/exec, ends stdin and sends signals on its real timers, and every replay channel, the
// lifecycle's signals and deaths among them, must match the reference's recording. A slow scenario waits on real
// timers for minutes, such as the 600 s run ceiling in frames/result-without-idle, so only the in-process tier
// replays it, on the bubble's clock.
func TestInForceScenariosReplayOutOfProcess(t *testing.T) {
	for _, e := range corpus.InForce(t) {
		t.Run(e.Name, func(t *testing.T) {
			if e.Scenario.Has(sdkparity.TagSlow) {
				t.Skip("a slow scenario replays in process only")
			}
			t.Parallel()
			replayOutOfProcess(t, e, nil)
		})
	}
}

// TestStdinEndsBeforeSIGTERMWhileAForkHoldsAStdinCopy: a child another goroutine is starting holds a copy of every
// descriptor from its fork to its exec, and the CLI must still see stdin end before the SIGTERM sent after it.
func TestStdinEndsBeforeSIGTERMWhileAForkHoldsAStdinCopy(t *testing.T) {
	t.Parallel()
	const name = "settings/initialize-settings-unconfirmed-stubborn-cli"
	entries := corpus.InForce(t)
	i := slices.IndexFunc(entries, func(e corpus.Entry) bool { return e.Name == name })
	if i < 0 {
		t.Fatalf("no scenario %s in force", name)
	}
	replayOutOfProcess(t, entries[i], func(o claudesdk.SpawnOptions) (claudesdk.SpawnedProcess, error) {
		p, err := query.Exec(o)
		if err == nil {
			holdCopy(t, p.Stdin().(syscall.Conn))
		}
		return p, err
	})
}

func holdCopy(t *testing.T, c syscall.Conn) {
	t.Helper()
	conn, err := c.SyscallConn()
	if err != nil {
		t.Fatal(err)
	}
	var held int
	var dupErr error
	if err := conn.Control(func(fd uintptr) { held, dupErr = unix.FcntlInt(fd, unix.F_DUPFD_CLOEXEC, 0) }); err != nil {
		t.Fatal(err)
	}
	if dupErr != nil {
		t.Fatal(dupErr)
	}
	t.Cleanup(func() { _ = unix.Close(held) })
}

func replayOutOfProcess(t *testing.T, e corpus.Entry, spawn claudesdk.SpawnClaudeCodeProcess) {
	t.Helper()
	replayThrough(t, e, func(stand standInRun) portdriver.Channels {
		out, err := portdriver.Drive(e.Scenario, portdriver.Host{Executable: stand.claude, Cwd: stand.work, Env: stand.env, Spawn: spawn, MCPServers: portdriver.ReplayMCPServers(e.Scenario)})
		if err != nil {
			t.Fatal(err)
		}
		return out
	})
}

// standInRun is a run root where the test binary stands in for claude, and what a driver is given to run in it.
type standInRun struct {
	scenario, claude, work string
	env                    []string
}

func replayThrough(t *testing.T, e corpus.Entry, drive func(standInRun) portdriver.Channels) {
	t.Helper()
	self, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	corpusDir, err := filepath.Abs("../../sdkparity/corpus")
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
	env := append(portdriver.HostEnv(e.Scenario), "CLAUDE_CONFIG_DIR="+filepath.Join(root, "home", ".claude"))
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
	got := sdkparity.Recording{Meta: e.Recording.Meta, Wire: sdkparity.MergeWire(spawns, wires)}
	for _, s := range spawns {
		got.Spawns = append(got.Spawns, sdkparity.Spawn{Argv: s.Argv[1:], Env: sdkparity.EnvDelta(env, s.Env), Cwd: s.Cwd})
	}
	got.Yielded, got.Callbacks, got.Calls, got.Errors = out.Yielded, out.Callbacks, out.Calls, out.Errors
	got = portdriver.WithoutSpawnHook(sdkparity.Portable(got, root))
	sdkparity.Compare(t, portdriver.WithoutSpawnHook(*e.Recording), got, sdkparity.Replay)
}
