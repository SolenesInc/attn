package daemon_test

import (
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestASessionKeepsTheKindItLaunchedAsThroughAReloadARestartAndAReopen(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.ClaudeChat)
	app := w.App()
	terminal := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	run := w.Launched(terminal)
	app.TypeLine(terminal, "price the cart")
	run.Prompted()
	run.Reply("Priced. <!-- attn:state=idle -->")
	chat := acpChat(t, w, app, fakeagent.ClaudeChat, "")
	testworld.AwaitSession(app, chat, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	requireKinds(t, w, app, "launch", terminal, chat)

	launchIntentReload(t, app, terminal)
	w.Launched(terminal)
	launchIntentReload(t, app, chat)
	requireKinds(t, w, app, "reload", terminal, chat)

	w.restart()
	app = w.App()
	requireKinds(t, w, app, "daemon restart", terminal, chat)

	closeSession(t, w.Client(), terminal, "done")
	awaitClosed(app, terminal)
	if reopened := reopenOverTheWebSocket(app, terminal); !reopened.Success {
		t.Fatalf("reopening the terminal session failed: %s", protocol.Deref(reopened.Error))
	}
	w.Launched(terminal)
	requireKinds(t, w, app, "reopen", terminal, chat)
}

func requireKinds(t *testing.T, w *world, app *testworld.Peer, after, terminal, chat string) {
	t.Helper()
	if got := queriedSession(t, w.Client(), terminal).Kind; got != protocol.SessionKindTerminal {
		t.Errorf("after the %s the terminal session's kind is %q, want terminal", after, got)
	}
	if got := app.Pane(terminal).Kind; got != protocol.LayoutPaneKindAgent {
		t.Errorf("after the %s the terminal session shows in a pane of kind %q, want agent", after, got)
	}
	if got := queriedSession(t, w.Client(), chat).Kind; got != protocol.SessionKindChat {
		t.Errorf("after the %s the chat's kind is %q, want chat", after, got)
	}
	if got := app.Pane(chat).Kind; got != protocol.LayoutPaneKindChat {
		t.Errorf("after the %s the chat shows in a pane of kind %q, want chat", after, got)
	}
	desktop, pane := placedPane(t, w, chat)
	mustProfileRequest(app, protocol.DesktopRemoveLeafMessage{Cmd: protocol.CmdDesktopRemoveLeaf, RequestID: "unplace-" + after, DesktopID: desktop.ID, LeafID: pane}, "unplace-"+after)
	if hidden := queriedSession(t, w.Client(), chat); !protocol.Deref(hidden.Hidden) {
		t.Fatalf("after the %s the chat whose pane went shows hidden=%v, want it open and hidden: its conversation runs in the server", after, protocol.Deref(hidden.Hidden))
	}
	if shown := requestShowSession(app, chat); !shown.Success {
		t.Fatalf("after the %s showing the hidden chat failed: %s", after, protocol.Deref(shown.Error))
	}
	if got := app.Pane(chat).Kind; got != protocol.LayoutPaneKindChat {
		t.Errorf("after the %s the chat shown again is in a pane of kind %q, want chat", after, got)
	}
}
