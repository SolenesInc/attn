package daemon_test

import (
	"context"
	"encoding/json"
	"strings"
	"testing"

	"nhooyr.io/websocket"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// Eight times the 4 MiB a connection whose client reads nothing takes before it blocks.
const sliceFloodBytes = "33554432"

func TestAnAppThatStopsReadingAFloodingShellIsDroppedWhileAnotherAppKeepsWorking(t *testing.T) {
	t.Setenv("ATTN_HARNESS_WS_WRITE_TIMEOUT", "200ms")
	t.Setenv("ATTN_HARNESS_WS_PING_INTERVAL", "1h")
	w := newWorld(t)
	app := w.App()
	flooding := w.Spawn(app, shellHarness, w.Path("flooding"))
	other := w.Spawn(app, shellHarness, w.Path("other"))
	terminal := protocol.TerminalID(app.Terminal(flooding))
	stalled := evictionStalledClient(t, w, "stopped-reading-a-flood")
	for _, cmd := range []any{
		protocol.AttachSessionMessage{Cmd: protocol.CmdAttachSession, ID: terminal},
		protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: terminal, Data: "yes flood | head -c " + sliceFloodBytes + "; echo flood-$((6*7))-ended\r"},
	} {
		payload, err := json.Marshal(cmd)
		if err != nil {
			t.Fatal(err)
		}
		ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
		err = stalled.Write(ctx, websocket.MessageText, payload)
		cancel()
		if err != nil {
			t.Fatalf("send to the daemon from the client that will stop reading: %v", err)
		}
	}

	for _, word := range []string{"first", "second", "third"} {
		app.TypeLine(other, "echo "+word+"-$((40+2))")
		app.AwaitScreen(other, word+"-42")
	}
	evictionAwaitDropped(t, stalled)

	app.AwaitScreen(flooding, "flood-42-ended")
	app.TypeLine(other, "echo still-$((40+2))")
	app.AwaitScreen(other, "still-42")
}

func TestADetachedShellSendsNothingAndAttachingAgainShowsWhatItPrintedMeanwhile(t *testing.T) {
	w := newWorld(t)
	watching, typing := w.App(), w.App()
	shell := w.Spawn(watching, shellHarness, w.Path("shop"))
	terminal := watching.Terminal(shell)
	watching.TypeLine(shell, "echo before-$((40+2))")
	watching.AwaitScreen(shell, "before-42")

	watching.Send(protocol.DetachSessionMessage{Cmd: protocol.CmdDetachSession, ID: protocol.TerminalID(terminal)})
	watching.Sync()
	detachedAt := len(watching.Screen(shell))
	typing.TypeLine(shell, "echo during-$((40+2))")
	typing.AwaitScreen(shell, "during-42")
	watching.Sync()
	if missed := string(watching.Screen(shell)[detachedAt:]); strings.Contains(missed, "during-42") {
		t.Fatalf("a detached app still received the shell's output: %q", missed)
	}

	attached := testworld.Request(watching, protocol.AttachSessionMessage{Cmd: protocol.CmdAttachSession, ID: protocol.TerminalID(terminal)},
		protocol.EventAttachResult, func(r protocol.AttachResultMessage) bool { return string(r.ID) == terminal && r.Snapshot != nil })
	if screen := strings.Join(restoredSnapshotLines(t, attached), "\n"); !strings.Contains(screen, "before-42") || !strings.Contains(screen, "during-42") {
		t.Fatalf("attaching again showed %q, want what the shell printed before and while the app was detached", screen)
	}
	watching.TypeLine(shell, "echo after-$((40+2))")
	watching.AwaitScreen(shell, "after-42")
}
