package daemon_test

import (
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/testworld"
)

func openCodeDBs(t *testing.T, w *world) map[string]fakeagent.OpenCodeDB {
	t.Helper()
	paths, err := filepath.Glob(filepath.Join(filepath.Dir(w.Socket), "opencode", "*", "opencode.db"))
	if err != nil {
		t.Fatal(err)
	}
	dbs := map[string]fakeagent.OpenCodeDB{}
	for _, path := range paths {
		db, err := fakeagent.ReadOpenCodeDB(path)
		if err != nil {
			t.Fatal(err)
		}
		dbs[filepath.Base(filepath.Dir(path))] = db
	}
	return dbs
}

func onlyOpenCodeDB(t *testing.T, w *world) fakeagent.OpenCodeDB {
	t.Helper()
	_, db := onlyOpenCodeDBAt(t, w)
	return db
}

func onlyOpenCodeDBAt(t *testing.T, w *world) (string, fakeagent.OpenCodeDB) {
	t.Helper()
	dbs := openCodeDBs(t, w)
	if len(dbs) != 1 {
		t.Fatalf("found %d OpenCode servers' databases, want 1", len(dbs))
	}
	for key, db := range dbs {
		return filepath.Join(filepath.Dir(w.Socket), "opencode", key, "opencode.db"), db
	}
	return "", fakeagent.OpenCodeDB{}
}

func running(pid int) bool { return !processGone(pid) }

func TestAnOpenCodeTerminalRunsInItsProfilesServerAndFollowsItsConversationThroughRestarts(t *testing.T) {
	t.Setenv("ATTN_PTY_HOST_BINARY", testworld.SharedHostBinary(t))
	w := newWorld(t, fakeagent.OpenCode)
	t.Cleanup(func() { ptyhost.ReapDataDir(w.Dir) })
	app := w.App()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	shop := w.Path("shop")
	checkout := w.Spawn(app, fakeagent.OpenCode, shop, func(m *protocol.SpawnSessionMessage) {
		m.Kind = protocol.Ptr(protocol.SessionKindTerminal)
		m.Model = protocol.Ptr("fakeprov/fake-large")
		m.Effort = protocol.Ptr("high")
		m.InitialPrompt = protocol.Ptr("add a coupon field")
	})
	terminal := app.Terminal(checkout)
	app.AwaitTerminalScreen(terminal, "opencode session ses_attn")

	path, db := onlyOpenCodeDBAt(t, w)
	if len(db.Sessions) != 1 || len(db.Boots) != 1 {
		t.Fatalf("the profile's server booted %d times and holds %d conversations, want one of each", len(db.Boots), len(db.Sessions))
	}
	var root *fakeagent.OpenCodeSession
	for _, s := range db.Sessions {
		root = s
	}
	if root.Location.Directory != shop || !strings.Contains(string(root.Model), `"variant":"high"`) || !strings.Contains(string(root.Model), `"id":"fake-large"`) {
		t.Errorf("the conversation is in %q with model %s, want %q with fake-large at high", root.Location.Directory, root.Model, shop)
	}
	prompts := 0
	for _, m := range root.Messages {
		if !m.Synthetic && m.Text == "add a coupon field" {
			prompts++
		}
	}
	if prompts != 1 {
		t.Errorf("the conversation holds the initial prompt %d times, want once: %+v", prompts, root.Messages)
	}
	server := db.Boots[0]

	typeInto(app, terminal, "child\r")
	app.AwaitTerminalScreen(terminal, "opencode session ses_fakechild")
	mark := len(app.Log())
	typeInto(app, terminal, "fork\r")
	forked := awaitTerminalSessionChange(app, mark, terminal, checkout)
	if forked == checkout {
		t.Fatalf("after a fork, terminal %s still shows %s", terminal, checkout)
	}
	if left := queriedSession(t, w.Client(), checkout); !protocol.Deref(left.Hidden) {
		t.Errorf("session %s, which the terminal forked away from, is not hidden", checkout)
	}

	w.restart()
	app = w.App()
	if db := onlyOpenCodeDB(t, w); len(db.Boots) != 1 || !running(server) {
		t.Fatalf("after attn restarted, the server booted %d times (first still running: %v), want the first kept", len(db.Boots), running(server))
	}
	mark = len(app.Log())
	typeInto(app, terminal, "open "+root.ID+"\r")
	if got := awaitTerminalSessionChange(app, mark, terminal, forked); got != checkout {
		t.Fatalf("after opening the first conversation again, terminal %s shows %s, want %s", terminal, got, checkout)
	}

	closeSessions(t, app, checkout, forked)
	fakeagent.AwaitOpenCodeServerGone(t, path)
}

func spawnOpenCode(w *world, app *testworld.Peer, dir string) string {
	w.T.Helper()
	return w.Spawn(app, fakeagent.OpenCode, dir, func(m *protocol.SpawnSessionMessage) {
		m.Kind = protocol.Ptr(protocol.SessionKindTerminal)
	})
}

func TestEachProfileRunsItsOwnOpenCodeServerOnlyWhileOpenCodeTerminalsAreOn(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app := w.App()
	shop := w.Path("shop")

	off, _, _ := w.RequestSpawn(app, fakeagent.OpenCode, shop, func(m *protocol.SpawnSessionMessage) {
		m.Kind = protocol.Ptr(protocol.SessionKindTerminal)
	})
	if off.Success {
		t.Fatal("an OpenCode terminal spawned with the feature off")
	}
	if dbs := openCodeDBs(t, w); len(dbs) != 0 {
		t.Fatalf("with the feature off, %d OpenCode servers ran", len(dbs))
	}

	setSetting(t, app, "opencode_terminal_enabled", "true")
	first := spawnOpenCode(w, app, shop)
	second := spawnOpenCode(w, app, shop)
	app.AwaitTerminalScreen(app.Terminal(first), "opencode session ses_attn")
	app.AwaitTerminalScreen(app.Terminal(second), "opencode session ses_attn")
	if db := onlyOpenCodeDB(t, w); len(db.Boots) != 1 || len(db.Sessions) != 2 {
		t.Fatalf("two terminals in one folder booted %d servers holding %d conversations, want one server holding two", len(db.Boots), len(db.Sessions))
	}

	models := harnessCatalog(app, "opencode", protocol.SessionKindTerminal, false)
	if !models.Success || len(models.Models) != len(fakeagent.OpenCodeModels) || models.Models[0].ID != "fakeprov/fake-large" || len(models.Models[0].EffortLevels) != 2 {
		t.Fatalf("the OpenCode catalog = %+v, want the server's models as provider/model with their efforts", models)
	}

	side := w.AppOn(createProfile(app, "Side").ID)
	elsewhere := spawnOpenCode(w, side, shop)
	terminal := side.Terminal(elsewhere)
	side.AwaitTerminalScreen(terminal, "opencode session ses_attn")
	dbs := openCodeDBs(t, w)
	if len(dbs) != 2 {
		t.Fatalf("two profiles run %d OpenCode servers, want one each", len(dbs))
	}
	var firstRoot, sideRoot string
	for _, db := range dbs {
		for id := range db.Sessions {
			if len(db.Sessions) == 2 {
				firstRoot = id
			} else {
				sideRoot = id
			}
		}
	}
	typeInto(side, terminal, "open "+firstRoot+"\r")
	side.AwaitTerminalScreen(terminal, "opencode session "+firstRoot)
	typeInto(side, terminal, "open "+sideRoot+"\r")
	mark := len(side.Log())
	typeInto(side, terminal, "fork\r")
	forked := awaitTerminalSessionChange(side, mark, terminal, elsewhere)
	listed, err := w.Client().Query("")
	if err != nil {
		t.Fatal(err)
	}
	for _, s := range listed {
		if s.ProfileID == side.SelectedProfile() && s.ID != protocol.SessionID(elsewhere) && s.ID != protocol.SessionID(forked) {
			t.Errorf("the side profile holds session %s besides its own and its fork, after its terminal named another profile's conversation", s.ID)
		}
	}
}
