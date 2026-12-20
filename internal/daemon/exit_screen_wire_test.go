package daemon_test

import (
	"context"
	"errors"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/jobs"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAnExitReleasesItsRuntimeAtOnceAndReportsTheExitOnceStorageReturns(t *testing.T) {
	inProcess(t, needsSteppedClock)
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app := w.App()
		launched := make(chan *testworld.Terminal, 1)
		w.terms.OnNextSpawn(func(terminal *testworld.Terminal) { launched <- terminal })
		session := w.Spawn(app, fakeagent.Claude, w.Path("exit-storage"))
		terminal := <-launched
		w.settle()
		restore := w.RefuseDatabaseCommits()
		defer restore()
		terminal.Exit(1)
		w.settle()
		if _, err := w.terms.SessionInfo(context.Background(), terminal.Options.ID); !errors.Is(err, pty.ErrSessionNotFound) {
			t.Fatalf("exited runtime remains after storage failure: %v", err)
		}
		restore()
		w.elapse(jobs.DefaultBackoffBase)
		exited := testworld.Await(app, protocol.EventSessionExited, func(e protocol.SessionExitedMessage) bool { return string(e.SessionID) == session })
		if exited.ExitCode != 1 {
			t.Fatalf("exit code = %d, want 1", exited.ExitCode)
		}
	})
}

func exitedSince(app *testworld.Peer, mark int, session string) {
	app.T.Helper()
	testworld.AwaitSince(app, mark, protocol.EventSessionExited, func(e protocol.SessionExitedMessage) bool { return string(e.SessionID) == session })
}

func peekExit(t *testing.T, cli *client.Client, session, showing string) (protocol.AgentPeekExit, string) {
	t.Helper()
	peek, err := cli.AgentPeek(session)
	if err != nil {
		t.Fatalf("peek %s: %v", session, err)
	}
	if peek.Exit == nil {
		t.Fatalf("peek of the exited %s = %+v, want its exit", session, peek)
	}
	if peek.Screen == nil || !strings.Contains(peek.Screen.Text, showing) {
		t.Fatalf("peek screen = %+v, want the final screen showing %q", peek.Screen, showing)
	}
	return *peek.Exit, peek.Screen.Text
}

func TestASpawnThatExitsImmediatelyKeepsItsNewScreenAcrossRestart(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app := w.App()
		w.terms.OnNextSpawn(func(term *testworld.Terminal) {
			term.PaintScreen("Cannot start: missing credentials")
			term.Exit(1)
		})
		mark := app.EventCount()
		session := w.Spawn(app, fakeagent.Claude, w.Path("quick-exit"))
		exitedSince(app, mark, session)
		for _, restart := range []bool{false, true} {
			if restart {
				w.restart()
			}
			exit, _ := peekExit(t, w.Client(), session, "missing credentials")
			if exit.Code != 1 {
				t.Errorf("quick exit after restart=%v = %+v", restart, exit)
			}
		}
		w.terms.OnNextSpawn(func(term *testworld.Terminal) {
			term.PaintScreen("Cannot start: provider unavailable")
			term.Exit(1)
		})
		app = w.App()
		mark = app.EventCount()
		w.Spawn(app, fakeagent.Claude, w.Path("quick-exit"), func(m *protocol.SpawnSessionMessage) {
			m.ID = protocol.SessionID(session)
		})
		exitedSince(app, mark, session)
		for _, restart := range []bool{false, true} {
			if restart {
				w.restart()
			}
			exit, screen := peekExit(t, w.Client(), session, "provider unavailable")
			if exit.Code != 1 || strings.Contains(screen, "missing credentials") {
				t.Errorf("same-code respawn after restart=%v = %+v %q, want its new screen", restart, exit, screen)
			}
		}
	})
}
