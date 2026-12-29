package main_test

import (
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/faultpoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func attnsyncPair(t *testing.T) *testworld.OutpostPair {
	t.Helper()
	home, outpost := testworld.NewStack(t), testworld.NewStack(t)
	home.SyncNotebookWith(testworld.Attnsync)
	outpost.SyncNotebookWith(testworld.Attnsync)
	return testworld.PrepareOutpostPair(t, home, outpost)
}

func TestAPanicOfTheSyncEngineIsShownAndTheDaemonSyncsAgain(t *testing.T) {
	t.Parallel()
	pair := attnsyncPair(t)
	writeNotebookFile(t, pair.Home, "before.md", "synced before the panic")
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	copied := outpostCopyPlacement(pair.Outpost, "notebook", notebookPath(pair.Home))
	requireStdout(t, pair.Home.Attn("settings", "set", "analytics.enabled", "true"))
	for _, stack := range []*testworld.Stack{pair.Home, pair.Outpost} {
		go stack.Clock().FireEach(t.Context(), daemon.NotebookStreamRetryTimer)
	}

	for _, broken := range []struct {
		stack        *testworld.Stack
		name         string
		from, to     string
		shownByVents bool
	}{
		{pair.Outpost, "outpost", copied, notebookPath(pair.Home), false},
		{pair.Home, "home", notebookPath(pair.Home), copied, true},
	} {
		pid, mark := broken.stack.DaemonPID(), pair.App.EventCount()
		lift := broken.stack.Refuse(faultpoint.NotebookEngineClock)
		writeFileAt(t, filepath.Join(broken.from, broken.name+".md"), "written while the engine cannot run")
		var shown string
		testworld.AwaitSince(pair.App, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
			for _, row := range m.Outposts {
				if row.Notebook != nil && row.Notebook.State == protocol.OutpostNotebookStateError {
					shown = protocol.Deref(row.Notebook.Error)
				}
			}
			return strings.Contains(shown, "sync engine stopped: it panicked: the clock of the Notebook engine is broken")
		})
		if broken.shownByVents {
			vents := testworld.AwaitSince(pair.App, mark, protocol.EventVentsUpdated, func(m protocol.VentsUpdatedMessage) bool { return len(m.Vents) > 0 }).Vents
			if text := vents[0].Text; len(vents) != 1 || !strings.Contains(text, "the engine panicked at ") || strings.Contains(text, "clock") {
				t.Fatalf("vents after a panic at the home: %+v; want one that names the line of code and not the text of the panic", vents)
			}
		}
		lift()
		go broken.stack.Clock().FireEach(t.Context(), "notebook-sync-restart")
		if broken.stack == pair.Outpost {
			awaitHomeFile(t, pair.App, pair.Home, filepath.Join(broken.to, broken.name+".md"), "written while the engine cannot run", false)
		} else {
			awaitOutpostFile(t, pair, filepath.Join(broken.to, broken.name+".md"), "written while the engine cannot run", false)
		}
		awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
		if again := broken.stack.DaemonPID(); again != pid {
			t.Fatalf("the daemon of the %s is process %d, and was %d before the panic", broken.name, again, pid)
		}
		t.Logf("a panic at the %s read %q; the same daemon then synced what was written meanwhile", broken.name, shown)
	}
}

func TestMachinesWithDifferentSyncEnginesSayWhichToUpdateAndSyncNothing(t *testing.T) {
	t.Parallel()
	for _, mixed := range []struct {
		name, home, outpost string
		outpostIsOld        bool
	}{
		{"the outpost has the old engine", testworld.Attnsync, testworld.GoSync, true},
		{"the home has the old engine", testworld.GoSync, testworld.Attnsync, false},
	} {
		t.Run(mixed.name, func(t *testing.T) {
			t.Parallel()
			home, outpost := testworld.NewStack(t), testworld.NewStack(t)
			home.SyncNotebookWith(mixed.home)
			outpost.SyncNotebookWith(mixed.outpost)
			pair := testworld.PrepareOutpostPair(t, home, outpost)
			writeNotebookFile(t, home, "at-home.md", "only the home has this")
			pair.Start()
			state := awaitNotebookState(t, pair, protocol.OutpostNotebookStateError)
			reason := protocol.Deref(state.Error)
			namesOutpost := strings.Contains(reason, "outpost runs an attn")
			if !strings.Contains(reason, " runs an attn without this sync engine; update it") || namesOutpost != mixed.outpostIsOld {
				t.Fatalf("the home shows %q, which does not say which machine to update", reason)
			}
			app := outpost.App()
			awaitOutpostSyncState(t, app, 0, "error", "runs an attn without this sync engine; update it")
			copied := outpostCopyPlacement(outpost, "notebook", notebookPath(home))
			if fileHolds(filepath.Join(copied, "at-home.md"), "only the home has this", false) {
				t.Fatal("two different engines synced a file")
			}
			t.Logf("the home shows %q", reason)
		})
	}
}
