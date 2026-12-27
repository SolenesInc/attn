package daemon_test

import (
	"os"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// workerWorld has an idle bot whose chat shows on a desktop. Every chat and headless task answers at once.
type workerWorld struct {
	*world
	t   *testing.T
	app *testworld.Peer
	cli *client.Client
	bot protocol.Bot
	cwd string
}

func newWorkerWorld(t *testing.T) *workerWorld {
	t.Helper()
	w := newTitlingWorld(t, fakeagent.Claude, fakeagent.Codex)
	w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
		if task.JudgesATurn() {
			task.Answer(`{"verdict":"DONE"}`)
			return
		}
		task.Answer("Done.")
	})
	b := &workerWorld{world: w, t: t, cwd: w.Path("shop")}
	if err := os.MkdirAll(b.cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	w.SetCodexFolderTrust(b.cwd, "trusted")
	b.app, b.cli, b.bot = idleBot(t, w, fakeagent.Claude)
	b.shows(string(b.bot.SessionID))
	return b
}

func (b *workerWorld) starts(dispatcher, task string, kind protocol.SessionKind) string {
	b.t.Helper()
	return b.startsOn(fakeagent.Claude, dispatcher, task, kind)
}

func (b *workerWorld) startsOn(harness fakeagent.Harness, dispatcher, task string, kind protocol.SessionKind) string {
	b.t.Helper()
	request := delegateFrom(dispatcher, b.cwd, task, harness)
	request.Kind = protocol.Ptr(kind)
	delegated, err := b.cli.Delegate(request)
	if err != nil {
		b.t.Fatalf("delegate %q: %v", task, err)
	}
	return string(delegated.SessionID)
}

func (b *workerWorld) shows(session string) {
	b.t.Helper()
	if shown := requestShowSession(b.app, session); !shown.Success {
		b.t.Fatalf("showing %s: %s", session, protocol.Deref(shown.Error))
	}
}

// tilesOf are the desktops and panes that show the session, as an app that connects now sees them.
func (b *workerWorld) tilesOf(session string) (desktops []string, panes []protocol.DesktopPane) {
	b.t.Helper()
	for _, desktop := range b.App().Initial.Desktops {
		for _, pane := range desktop.Panes {
			if string(pane.SessionID) == session {
				desktops, panes = append(desktops, desktop.ID), append(panes, pane)
			}
		}
	}
	return desktops, panes
}

func hiddenIs(want bool) func(protocol.Session) bool {
	return func(s protocol.Session) bool { return protocol.Deref(s.Hidden) == want }
}

func TestAWorkerRunsOnWithoutItsTileAndOpensAgainBesideItsBotsChat(t *testing.T) {
	for _, kind := range []protocol.SessionKind{protocol.SessionKindTerminal, protocol.SessionKindChat} {
		t.Run(string(kind), func(t *testing.T) {
			b := newWorkerWorld(t)
			worker := b.starts(string(b.bot.SessionID), "Migrate the first table", kind)
			b.shows(worker)
			var agent *fakeagent.Run
			if kind == protocol.SessionKindTerminal {
				agent = b.Launched(worker)
				agent.Prompted()
			}
			_, before := b.tilesOf(worker)
			botDesktops, _ := b.tilesOf(string(b.bot.SessionID))

			onlooker := b.App()
			desktop, pane := placedPane(t, b.world, worker)
			if closed := closeTileFromApp(b.app, desktop.ID, pane); !closed.Success || closed.ClosedSessionID != nil {
				t.Fatalf("closing the worker's tile = %+v, want the tile gone and the worker kept", closed)
			}
			testworld.AwaitSession(onlooker, worker, hiddenIs(true))
			testworld.Await(onlooker, protocol.EventProfileArrangementChanged, func(e protocol.ProfileArrangementChangedMessage) bool {
				return !slices.ContainsFunc(e.Desktops, func(d protocol.Desktop) bool {
					return slices.ContainsFunc(d.Panes, func(p protocol.DesktopPane) bool { return string(p.SessionID) == worker })
				})
			})
			b.restart()
			b.app = b.App()
			if desktops, _ := b.tilesOf(worker); len(desktops) != 0 {
				t.Fatalf("after a restart the closed tile shows on %q", desktops)
			}
			if agent != nil {
				agent.Reply("Half of the table is migrated. <!-- attn:state=idle -->")
				testworld.AwaitSession(b.app, worker, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
			}
			elsewhere := createDesktop(b.app, desktop.ProfileID)
			switchDesktop(b.app, desktop.ProfileID, elsewhere.ID)
			b.shows(worker)
			testworld.AwaitSession(b.app, worker, hiddenIs(false))
			desktops, after := b.tilesOf(worker)
			if !slices.Equal(desktops, botDesktops) || after[0].RuntimeID != before[0].RuntimeID || after[0].Kind != before[0].Kind {
				t.Errorf("the worker opened on %q in %+v, want its own %+v beside its bot on %q", desktops, after, before, botDesktops)
			}
		})
	}
}

func TestClosingADesktopLeavesTheWorkersOnItRunning(t *testing.T) {
	b := newWorkerWorld(t)
	worker := b.starts(string(b.bot.SessionID), "Migrate the first table", protocol.SessionKindTerminal)
	agent := b.Launched(worker)
	agent.Prompted()
	desktop, pane := placedPane(t, b.world, worker)
	elsewhere := createDesktop(b.app, desktop.ProfileID)
	moved := mustProfileRequest(b.app, protocol.DesktopMoveLeafMessage{Cmd: protocol.CmdDesktopMoveLeaf, RequestID: "move", SourceDesktopID: desktop.ID, LeafID: pane, TargetDesktopID: protocol.Ptr(elsewhere.ID)}, "move")
	at := slices.IndexFunc(moved.Desktops, func(d protocol.Desktop) bool { return d.ID == elsewhere.ID })
	mustProfileRequest(b.app, protocol.DesktopCloseMessage{Cmd: protocol.CmdDesktopClose, RequestID: "close", DesktopID: elsewhere.ID, ExpectedRevision: moved.Desktops[at].Revision}, "close")
	if desktops, _ := b.tilesOf(worker); len(desktops) != 0 {
		t.Fatalf("the worker still shows on %q", desktops)
	}
	b.shows(worker)
	b.app.TypeLine(worker, "go on")
	agent.Prompted()
}

func TestAWorkerWithoutATileComesBackFromARebootWithoutOne(t *testing.T) {
	for _, harness := range []fakeagent.Harness{fakeagent.Claude, fakeagent.Codex} {
		t.Run(string(harness), func(t *testing.T) {
			terminalsEndWithDaemon(t)
			b := newWorkerWorld(t)
			worker := b.startsOn(harness, string(b.bot.SessionID), "Migrate the first table", protocol.SessionKindTerminal)
			agent := b.Launched(worker)
			agent.Prompted()
			agent.Reply("Half of the table is migrated. <!-- attn:state=idle -->")
			testworld.AwaitSession(b.app, worker, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
			terminal := b.Terminal(worker)
			desktop, pane := placedPane(t, b.world, worker)
			if closed := closeTileFromApp(b.app, desktop.ID, pane); !closed.Success {
				t.Fatalf("closing the worker's tile: %s", protocol.Deref(closed.Error))
			}

			b.restart()
			b.app = b.App()
			revived := b.LaunchedCarrying(terminal)
			if !revived.Resumed {
				t.Error("the worker came back without its conversation")
			}
			testworld.AwaitSessionFromConnect(b.app, worker, func(s protocol.Session) bool {
				return s.State != protocol.SessionStateRecoverable && s.State != protocol.SessionStateLaunching
			})
			if desktops, _ := b.tilesOf(worker); len(desktops) != 0 {
				t.Fatalf("the worker came back with a tile on %q", desktops)
			}
			b.shows(worker)
			b.app.TypeLine(worker, "go on")
			revived.Prompted()
		})
	}
}
