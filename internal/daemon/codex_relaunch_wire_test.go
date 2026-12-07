package daemon_test

import (
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/testworld"
)

func TestReloadingASharedCodexWhoseTerminalExitedRelaunchesItOnTheAppServer(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	session := w.Spawn(app, fakeagent.Codex, w.Path("shop"))
	first := w.Launched(session)
	reloadConverse(t, app, session, first)
	first.Exit(143)
	testworld.Await(app, protocol.EventSessionExited, func(e protocol.SessionExitedMessage) bool { return string(e.SessionID) == session })

	launchIntentReload(t, app, session)
	wantOnTheAppServerResuming(t, w.Launched(session), first.ConversationID)
}

func TestAStoredPlainCodexSessionMovesOntoTheAppServerAtItsNextLaunch(t *testing.T) {
	for _, c := range []struct {
		name       string
		relaunch   func(t *testing.T, w *world, app *testworld.Peer, session string)
		sharedHost bool
	}{
		{"a reload", func(t *testing.T, w *world, app *testworld.Peer, session string) { reloadRespawned(t, app, session) }, true},
		{"a daemon restart that revives it", func(t *testing.T, w *world, app *testworld.Peer, session string) {}, false},
	} {
		t.Run(c.name, func(t *testing.T) {
			if c.sharedHost {
				t.Setenv("ATTN_PTY_HOST_BINARY", testworld.SharedHostBinary(t))
			}
			w := newWorld(t, fakeagent.Codex)
			if c.sharedHost {
				t.Cleanup(func() { ptyhost.ReapDataDir(w.Dir) })
			}
			app := w.App()
			session := w.Spawn(app, fakeagent.Codex, w.Path("shop"))
			first := w.Launched(session)
			reloadConverse(t, app, session, first)
			terminal := app.Terminal(session)

			w.stop()
			storeAsLaunchedByAnAttnBeforeSharedCodex(t, w, session, terminal)
			w.start()
			app = w.App()
			c.relaunch(t, w, app, session)
			moved := w.Launched(session)
			wantOnTheAppServerResuming(t, moved, first.ConversationID)

			reloadRespawned(t, app, session)
			wantOnTheAppServerResuming(t, w.Launched(session), first.ConversationID)

			closeCompacting(t, w.Client(), session)
			awaitClosed(app, session)
			if got := w.CodexServer().Compactions(first.ConversationID); got != 1 {
				t.Errorf("closing with --compact compacted the moved conversation %d times, want once", got)
			}
		})
	}
}

func storeAsLaunchedByAnAttnBeforeSharedCodex(t *testing.T, w *world, session, terminal string) {
	t.Helper()
	db, err := store.OpenDB(filepath.Join(w.Dir, "attn.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	if _, err := db.Exec("UPDATE sessions SET lifetime = 'terminal' WHERE id = ?", session); err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec("DELETE FROM terminal_views WHERE terminal_id = ?", terminal); err != nil {
		t.Fatal(err)
	}
}

func wantOnTheAppServerResuming(t *testing.T, run *fakeagent.Run, conversation string) {
	t.Helper()
	if at := slices.Index(run.Argv, "--remote"); at < 0 || at+1 == len(run.Argv) || !strings.HasPrefix(run.Argv[at+1], "unix://") {
		t.Errorf("Codex ran %q, want it connected to the app server with --remote unix://…", run.Argv[:min(5, len(run.Argv))])
	}
	if !run.Resumed || run.ConversationID != conversation {
		t.Errorf("Codex ran on conversation %s (resumed %v), want it resuming %s", run.ConversationID, run.Resumed, conversation)
	}
}
