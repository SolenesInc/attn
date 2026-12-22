package daemon_test

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestABlockOfSeveralLinesInAShellThatTakesNoPasteIsTypedLineByLineAndNotRun(t *testing.T) {
	w := &world{World: prepareWorld(t, fakeagent.Claude)}
	shell := filepath.Join(w.Dir, "recorder", "bash")
	if err := os.MkdirAll(filepath.Dir(shell), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := fakeagent.WriteExecutable(shell, []byte(inputRecordingShell(prompt, "")), 0o755); err != nil {
		t.Fatal(err)
	}
	t.Setenv("SHELL", shell)
	w.start()
	app, cli := w.App(), w.Client()
	setSetting(t, app, "asks_enabled", "true")
	asker := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	asked, err := cli.AskOpen(protocol.SessionID(asker), "", fmt.Sprintf("Build it.\n\n~~~sh home:%s\ncd build\nmake\n~~~\n", w.Path("shop")), "", w.Path("shop"))
	if err != nil {
		t.Fatalf("ask: %v", err)
	}

	result, _, _ := w.RequestSpawn(app, shellHarness, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.Cwd = ""
		m.Placement = &protocol.SessionPlacement{AskID: protocol.Ptr(asked.ID), AskCommand: protocol.Ptr(1)}
	})
	if !result.Success {
		t.Fatalf("opening the block: %s", protocol.Deref(result.Error))
	}
	terminal := askHeldTerminal(app, result.ID)
	app.AwaitTerminalScreen(string(terminal), "")
	app.Send(protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: terminal, Data: "G", Source: protocol.Ptr("user")})
	w.awaitTimer(daemon.BracketedPasteGraceTimer)
	w.advance(daemon.BracketedPasteGrace)

	refused := testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool {
		return len(m.Asks) == 1 && len(m.Asks[0].Commands) == 1 && len(m.Asks[0].Commands[0].Runs) == 1 &&
			m.Asks[0].Commands[0].Runs[0].State != protocol.AskCommandRunStateRunning
	}).Asks[0].Commands[0].Runs[0]
	if refused.State != protocol.AskCommandRunStateRefused {
		t.Errorf("the run reads %+v; want refused, since the shell would mark each line as a command of its own", refused)
	}
	app.AwaitTerminalScreen(string(terminal), "received "+hexBytes("cd build\x16\nmake"))
	app.Send(protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: terminal, Data: "Z", Source: protocol.Ptr("user")})
	app.AwaitTerminalScreen(string(terminal), "received "+hexBytes("cd build\x16\nmakeZ"))
	told := inboxContents(readInbox(t, cli, asker, 10).Items)
	if !strings.Contains(told, "but nothing ran") || !strings.Contains(told, "without pressing Enter") {
		t.Errorf("the agent was told %q; want that nothing ran and its lines wait for the user", told)
	}
}
