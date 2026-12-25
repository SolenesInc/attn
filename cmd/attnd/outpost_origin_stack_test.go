package main_test

import (
	"encoding/json"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestACallFromAnOutpostMeansItsOwnFilesWhateverMachineItNames(t *testing.T) {
	t.Parallel()
	if runtime.GOOS != "linux" {
		t.Skip("gives each daemon its own file at one path through /proc/self/cwd, which only Linux has")
	}
	home, outpost := testworld.NewStack(t), testworld.NewStack(t)
	home.DaemonDir, outpost.DaemonDir = t.TempDir(), t.TempDir()
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	defer home.FireTimers(machinevitals.WindowTimer)()
	defer outpost.FireTimers(machinevitals.WindowTimer)()
	requireStdout(t, home.Attn("settings", "set", "machines_enabled", "true"), "true")
	var listed protocol.MachinesResult
	home.Attn("machine", "ls", "--json").JSON(t, &listed)
	seed := plant(t, home, "Files of two machines", "-m", "Kept at the home")
	atHome := protocol.SessionID(home.Spawn(pair.App, fakeagent.Harness(protocol.SessionAgentShell), home.Path("shell")))

	for name, machine := range map[string]*string{"left out": nil, "the home": &listed.Machines[0].ID} {
		t.Run(name, func(t *testing.T) {
			file := strings.ReplaceAll(name, " ", "-") + ".md"
			path := "/proc/self/cwd/" + file
			writeFileAt(t, filepath.Join(home.DaemonDir, file), "# home "+name+"\n")
			writeFileAt(t, filepath.Join(outpost.DaemonDir, file), "# outpost "+name+"\n")
			if opened := askSocket(t, outpost, protocol.OpenMarkdownMessage{Cmd: protocol.CmdOpenMarkdown, Path: path, Host: machine}); !opened.Ok {
				t.Fatalf("open %s from the outpost: %s", path, protocol.Deref(opened.Error))
			}
			awaitOutpostTileContent(pair.App, pair.Host, "# outpost "+name+"\n")

			secret := "home-only-" + file
			writeFileAt(t, filepath.Join(home.DaemonDir, secret), "a file of the home")
			source := "/proc/self/cwd/" + secret
			carried := askSocket(t, outpost, protocol.SeedFileTransferMessage{Cmd: protocol.CmdSeedFileTransfer, SeedID: seed.ID, Operation: "copy", SourcePath: &source, Host: machine})
			if _, err := os.Stat(notebookPath(home, "seeds", seed.ID, secret)); carried.Ok || !os.IsNotExist(err) {
				t.Fatalf("a call from the outpost attached the home's own file (%v): %+v", err, carried)
			}
		})
	}

	source := "/proc/self/cwd/left-out.md"
	borrowed := askSocket(t, outpost, protocol.SeedFileTransferMessage{Cmd: protocol.CmdSeedFileTransfer, SeedID: seed.ID, Operation: "copy", SourcePath: &source, SourceSessionID: &atHome})
	if borrowed.Ok || !strings.Contains(protocol.Deref(borrowed.Error), "does not run on outpost") {
		t.Fatalf("the outpost attached a file for a session of the home: %+v", borrowed)
	}
}

func askSocket(t *testing.T, s *testworld.Stack, message any) protocol.Response {
	t.Helper()
	conn, err := s.DialUnix()
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	if err := json.NewEncoder(conn).Encode(message); err != nil {
		t.Fatal(err)
	}
	var answer protocol.Response
	if err := json.NewDecoder(conn).Decode(&answer); err != nil {
		t.Fatal(err)
	}
	return answer
}
