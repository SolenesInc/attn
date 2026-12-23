package main_test

import (
	"os"
	"path/filepath"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestADaemonStoppedWhileItsShellsPrintAndTakeInputFindsThemRunningAgain(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	s.Start()
	app := s.App()
	shell := fakeagent.Harness(protocol.SessionAgentShell)
	printing := s.Spawn(app, shell, s.Path("printing"))
	reading := s.Spawn(app, shell, s.Path("reading"))
	stop := filepath.Join(s.Dir, "stop-printing")
	if err := syscall.Mkfifo(stop, 0o600); err != nil {
		t.Fatal(err)
	}
	app.TypeLine(reading, "echo reading-$((40+2))")
	app.AwaitScreen(reading, "reading-42")
	app.TypeLine(printing, "yes busy & read _ < "+stop+"; kill %1; wait; echo printed-$((40+2))")
	app.AwaitScreen(printing, "busy\r\nbusy")
	app.Send(protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: protocol.TerminalID(app.Terminal(reading)), Data: "echo typed-$((40+2))\r"})
	app.Send(protocol.PtyResizeMessage{Cmd: protocol.CmdPtyResize, ID: protocol.TerminalID(app.Terminal(reading)), Cols: 91, Rows: 21})
	s.Stop()

	s.Start()
	app = s.App()
	for _, id := range []string{printing, reading} {
		if x := initialSession(t, app, id); x.State == protocol.SessionStateRecoverable {
			t.Errorf("shell %s came back %s after a stop, want it live", id, x.State)
		}
	}
	app.AwaitScreen(reading, "reading-42")
	if err := os.WriteFile(stop, []byte("go\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	app.AwaitScreen(printing, "printed-42")
	for _, id := range []string{printing, reading} {
		closed := testworld.Request(app, protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(id)},
			protocol.EventSessionCloseResult, func(r protocol.SessionCloseResultMessage) bool { return string(r.SessionID) == id })
		if !closed.Accepted {
			t.Errorf("closing shell %s after the restart was refused: %s", id, protocol.Deref(closed.Error))
		}
	}
}
