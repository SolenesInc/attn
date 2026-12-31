package daemon_test

import (
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"syscall"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/testworld"
)

func openCodeDBs(t *testing.T, w *world) map[string]fakeagent.OpenCodeDB {
	t.Helper()
	return openCodeDBsIn(t, filepath.Dir(w.Socket))
}

func openCodeDBsIn(t *testing.T, dataDir string) map[string]fakeagent.OpenCodeDB {
	t.Helper()
	servers, err := filepath.Glob(filepath.Join(dataDir, "opencode", "*"))
	if err != nil {
		t.Fatal(err)
	}
	dbs := map[string]fakeagent.OpenCodeDB{}
	for _, server := range servers {
		path := filepath.Join(server, "opencode.db")
		if _, err := os.Stat(path); errors.Is(err, os.ErrNotExist) {
			continue
		}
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

var openCodeViewLine = regexp.MustCompile(`opencode reports to (\S+) as launch (\S*)\.`)

type openCodeLaunch struct{ socket, launch string }

func openCodeLaunches(app *testworld.Peer, session string) []openCodeLaunch {
	var launches []openCodeLaunch
	for _, m := range openCodeViewLine.FindAllStringSubmatch(string(app.Screen(session)), -1) {
		launches = append(launches, openCodeLaunch{socket: m[1], launch: m[2]})
	}
	return launches
}

var openCodeBinaryLine = regexp.MustCompile(`opencode runs as (\S+)\r`)

func openCodeBinaries(app *testworld.Peer, session string) []string {
	var binaries []string
	for _, m := range openCodeBinaryLine.FindAllStringSubmatch(string(app.Screen(session)), -1) {
		binaries = append(binaries, m[1])
	}
	return binaries
}

func lastOpenCodeLaunch(app *testworld.Peer, session string) openCodeLaunch {
	launches := openCodeLaunches(app, session)
	if len(launches) == 0 {
		return openCodeLaunch{}
	}
	return launches[len(launches)-1]
}

func awaitOpenCodeRelaunch(app *testworld.Peer, session string, previous openCodeLaunch) string {
	app.T.Helper()
	app.AwaitTerminalScreenWhere(app.Terminal(session), "a new OpenCode launch", func(screen []byte) bool {
		launches := openCodeViewLine.FindAllSubmatch(screen, -1)
		return len(launches) > 0 && string(launches[len(launches)-1][2]) != previous.launch
	})
	binaries := openCodeBinaries(app, session)
	return binaries[len(binaries)-1]
}

func reloadOpenCode(app *testworld.Peer, session string) protocol.ReloadSessionResultMessage {
	app.T.Helper()
	return testworld.Request(app, protocol.ReloadSessionMessage{Cmd: protocol.CmdReloadSession, ID: protocol.SessionID(session), Cols: 80, Rows: 24},
		protocol.EventReloadSessionResult, func(r protocol.ReloadSessionResultMessage) bool { return string(r.ID) == session })
}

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
	launches := openCodeLaunches(app, checkout)

	path, db := onlyOpenCodeDBAt(t, w)
	boots := len(db.Boots)
	if len(db.Sessions) != 1 {
		t.Fatalf("the profile's server holds %d conversations, want one", len(db.Sessions))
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
	server := db.Boots[boots-1]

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
	if db := onlyOpenCodeDB(t, w); len(db.Boots) != boots || !running(server) {
		t.Fatalf("after attn restarted, the server booted %d times (the one before still running: %v), want it kept from boot %d", len(db.Boots), running(server), boots)
	}
	mark = len(app.Log())
	typeInto(app, terminal, "open "+root.ID+"\r")
	if got := awaitTerminalSessionChange(app, mark, terminal, forked); got != checkout {
		t.Fatalf("after opening the first conversation again, terminal %s shows %s, want %s", terminal, got, checkout)
	}

	mark = len(app.Log())
	if err := syscall.Kill(server, syscall.SIGKILL); err != nil {
		t.Fatal(err)
	}
	testworld.AwaitSince(app, mark, protocol.EventRuntimeRespawned, func(e protocol.WebSocketEvent) bool { return protocol.Deref(e.ID) == terminal })
	w.App().AwaitTerminalScreen(terminal, fmt.Sprintf("opencode attached to server boot %d", boots+1))
	stale := launches[len(launches)-1]
	var fork string
	for id, s := range onlyOpenCodeDB(t, w).Sessions {
		if s.Fork != nil {
			fork = id
		}
	}
	if status, err := fakeagent.ReportOpenCodeRoute(stale.socket, stale.launch, fork); err != nil || status != http.StatusConflict {
		t.Fatalf("a report from the interface the relaunch replaced answered %d (%v), want %d", status, err, http.StatusConflict)
	}
	if shown := sessionShownIn(t, w, app, terminal); shown != checkout {
		t.Fatalf("after a stale report, terminal %s shows %s, want %s", terminal, shown, checkout)
	}

	closeSessions(t, app, forked)
	closeSessions(t, app, checkout)
	fakeagent.AwaitOpenCodeServerGone(t, path)
	if reopened := reopenOverTheWebSocket(app, checkout, protocol.SessionReopenActionReopen); !reopened.Success {
		t.Fatalf("reopening %s from the Ledger answered %q", checkout, protocol.Deref(reopened.Error))
	}
	app.AwaitTerminalScreen(app.Terminal(checkout), "opencode session "+root.ID)
	if db := onlyOpenCodeDB(t, w); len(db.Sessions) != 3 {
		t.Errorf("after the Ledger reopened %s, the server holds %d conversations, want the root, its child and its fork", checkout, len(db.Sessions))
	}
}

func spawnOpenCode(w *world, app *testworld.Peer, dir string) string {
	w.T.Helper()
	return w.Spawn(app, fakeagent.OpenCode, dir, func(m *protocol.SpawnSessionMessage) {
		m.Kind = protocol.Ptr(protocol.SessionKindTerminal)
	})
}

func TestEachProfileRunsItsOwnOpenCodeServerOnlyWhileOpenCodeTerminalsAreOn(t *testing.T) {
	personal := t.TempDir()
	if err := os.MkdirAll(filepath.Join(personal, "data", "opencode"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(personal, "data", "opencode", "auth.json"), []byte(`{"fakeprov":{"type":"api","key":"personal"}}`), 0o600); err != nil {
		t.Fatal(err)
	}
	t.Setenv("XDG_DATA_HOME", filepath.Join(personal, "data"))
	t.Setenv("XDG_STATE_HOME", filepath.Join(personal, "state"))
	w := newWorld(t, fakeagent.OpenCode)
	app := w.App()
	shop := w.Path("shop")
	setSetting(t, app, "opencode_terminal_enabled", "false")

	if models := harnessCatalog(app, "opencode", protocol.SessionKindTerminal, true); models.Success {
		t.Errorf("with the feature off, the OpenCode catalog answered %d models", len(models.Models))
	}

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
	app.AwaitTerminalScreen(app.Terminal(first), "opencode session ses_attn")
	boots := len(onlyOpenCodeDB(t, w).Boots)
	second := spawnOpenCode(w, app, shop)
	app.AwaitTerminalScreen(app.Terminal(second), "opencode session ses_attn")
	if db := onlyOpenCodeDB(t, w); len(db.Boots) != boots || len(db.Sessions) != 2 {
		t.Fatalf("a second terminal in the folder booted %d more servers, and they hold %d conversations, want the first terminal's server holding two", len(db.Boots)-boots, len(db.Sessions))
	}

	models := harnessCatalog(app, "opencode", protocol.SessionKindTerminal, false)
	if !models.Success || len(models.Models) != len(fakeagent.OpenCodeModels) || models.Models[0].ID != "fakeprov/fake-large" || len(models.Models[0].EffortLevels) != 2 {
		t.Fatalf("the OpenCode catalog = %+v, want the server's models as provider/model with their efforts", models)
	}

	side := w.AppOn(string(createProfile(app, "Side").ID))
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
	for key, db := range dbs {
		if len(db.SignIns) != 0 {
			t.Errorf("OpenCode server %s took the user's own sign-ins: %s", key, db.SignIns)
		}
	}
	typeInto(app, app.Terminal(first), "from the main profile\r")
	typeInto(side, terminal, "from the side profile\r")
	typeInto(app, app.Terminal(first), "home\r")
	app.AwaitTerminalScreen(app.Terminal(first), "opencode home")
	typeInto(side, terminal, "home\r")
	side.AwaitTerminalScreen(terminal, "opencode home")
	if _, err := os.Stat(filepath.Join(personal, "state", "opencode", "prompt-history.jsonl")); !os.IsNotExist(err) {
		t.Errorf("an OpenCode terminal kept its prompts in the user's own history (%v)", err)
	}
	histories, err := filepath.Glob(filepath.Join(filepath.Dir(w.Socket), "opencode", "*", "state", "opencode", "prompt-history.jsonl"))
	if err != nil {
		t.Fatal(err)
	}
	if len(histories) != 2 {
		t.Fatalf("two profiles kept %d prompt histories, want one each", len(histories))
	}
	for _, path := range histories {
		history, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		if strings.Contains(string(history), "main profile") == strings.Contains(string(history), "side profile") {
			t.Errorf("prompt history %s holds %q, want one profile's prompts", path, history)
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
		if string(s.ProfileID) == side.SelectedProfile() && s.ID != protocol.SessionID(elsewhere) && s.ID != protocol.SessionID(forked) {
			t.Errorf("the side profile holds session %s besides its own and its fork, after its terminal named another profile's conversation", s.ID)
		}
	}

	id := uuid.NewString()
	machine := testworld.Request(app, protocol.HarnessModelsMessage{Cmd: protocol.CmdHarnessModels, Harness: "opencode", Kind: protocol.SessionKindTerminal, RequestID: id, MachineModels: protocol.Ptr(true)},
		protocol.EventHarnessModelsResult, func(r protocol.HarnessModelsResultMessage) bool { return r.RequestID == id })
	if !machine.Success || len(machine.Models) != len(fakeagent.OpenCodeModels) {
		t.Fatalf("the machine's OpenCode catalog = %+v, want the models of a server that holds no profile", machine)
	}
	machines := 0
	for key, db := range openCodeDBs(t, w) {
		if _, profiles := dbs[key]; !profiles {
			machines++
			if len(db.Sessions) != 0 {
				t.Errorf("the machine's OpenCode server holds %d conversations, want none", len(db.Sessions))
			}
			fakeagent.AwaitOpenCodeServerGone(t, filepath.Join(filepath.Dir(w.Socket), "opencode", key, "opencode.db"))
		}
	}
	if machines != 1 {
		t.Errorf("the machine's catalog ran %d servers of no profile, want 1", machines)
	}
}

func TestAnOpenCodeTerminalRefusesToResumeAConversationItsServerLost(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app := w.App()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	session := spawnOpenCode(w, app, w.Path("shop"))
	terminal := app.Terminal(session)
	app.AwaitTerminalScreen(terminal, "opencode session ses_attn")
	typeInto(app, terminal, "delete\r")
	app.AwaitTerminalScreen(terminal, "opencode home")

	reloaded := reloadOpenCode(app, session)
	if reloaded.Success || !strings.Contains(protocol.Deref(reloaded.Error), "is not in") {
		t.Errorf("reloading a terminal whose conversation its server lost answered success=%v error=%q, want the missing conversation named", reloaded.Success, protocol.Deref(reloaded.Error))
	}
	if db := onlyOpenCodeDB(t, w); len(db.Sessions) != 0 {
		t.Errorf("after the reload, the server holds %d conversations, want none recreated", len(db.Sessions))
	}
}

func TestAnOpenCodeServerMovesToANewExecutableOnlyOnceNoOtherTerminalUsesIt(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app := w.App()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	shop := w.Path("shop")
	first := spawnOpenCode(w, app, shop)
	second := spawnOpenCode(w, app, shop)
	app.AwaitTerminalScreen(app.Terminal(first), "opencode session ses_attn")
	app.AwaitTerminalScreen(app.Terminal(second), "opencode session ses_attn")
	started := onlyOpenCodeDB(t, w)
	original, boots := started.Binaries[0], len(started.Boots)

	upgraded := filepath.Join(w.Path("upgraded"), "opencode")
	if err := os.MkdirAll(filepath.Dir(upgraded), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(filepath.Join(w.Dir, "bin", "opencode"), upgraded); err != nil {
		t.Fatal(err)
	}
	setSetting(t, app, "opencode_terminal_executable", upgraded)

	before := lastOpenCodeLaunch(app, first)
	if reloaded := reloadOpenCode(app, first); !reloaded.Success {
		t.Fatalf("reload %s: %s", first, protocol.Deref(reloaded.Error))
	}
	if got := awaitOpenCodeRelaunch(app, first, before); got != original {
		t.Errorf("while another terminal uses the server, a relaunched interface runs %s, want the server's %s", got, original)
	}
	if db := onlyOpenCodeDB(t, w); len(db.Boots) != boots {
		t.Errorf("while another terminal uses the server, the server booted %d more times, want it kept", len(db.Boots)-boots)
	}

	closeSessions(t, app, second)
	before = lastOpenCodeLaunch(app, first)
	if reloaded := reloadOpenCode(app, first); !reloaded.Success {
		t.Fatalf("reload %s: %s", first, protocol.Deref(reloaded.Error))
	}
	if got := awaitOpenCodeRelaunch(app, first, before); got != upgraded {
		t.Errorf("once no other terminal uses the server, a relaunched interface runs %s, want %s", got, upgraded)
	}
	db := onlyOpenCodeDB(t, w)
	if len(db.Boots) != boots+1 || db.Binaries[boots] != upgraded {
		t.Errorf("once no other terminal uses the server, it ran %v, want %s then %s", db.Binaries, original, upgraded)
	}
	app.AwaitTerminalScreen(app.Terminal(first), fmt.Sprintf("opencode attached to server boot %d", boots+1))
	if len(db.Sessions) != 2 {
		t.Errorf("after the server moved, it holds %d conversations, want both terminals' kept", len(db.Sessions))
	}
}

func TestTurningOpenCodeTerminalsOffRefusesNewConversationsAndKeepsTheOnesAttnHolds(t *testing.T) {
	t.Setenv("ATTN_PTY_HOST_BINARY", testworld.SharedHostBinary(t))
	w := newWorld(t, fakeagent.OpenCode)
	t.Cleanup(func() { ptyhost.ReapDataDir(w.Dir) })
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "lead")
	setSetting(t, app, "opencode_terminal_enabled", "true")
	kept := spawnOpenCode(w, app, w.Path("shop"))
	terminal := app.Terminal(kept)
	app.AwaitTerminalScreen(terminal, "opencode follows the server")
	mark := len(app.Log())
	typeInto(app, terminal, "prompt say first\r")
	app.AwaitTerminalScreen(terminal, "opencode turn 1 succeeded")
	testworld.AwaitSessionSince(app, mark, kept, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	root := openCodeRoot(t, w).ID
	boots := len(onlyOpenCodeDB(t, w).Boots)
	setSetting(t, app, "opencode_terminal_enabled", "false")

	refused, _, _ := w.RequestSpawn(app, fakeagent.OpenCode, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.Kind = protocol.Ptr(protocol.SessionKindTerminal)
	})
	if refused.Success {
		t.Fatal("a new OpenCode conversation started with OpenCode terminals off")
	}
	if db := onlyOpenCodeDB(t, w); len(db.Sessions) != 1 || len(db.Boots) != boots {
		t.Fatalf("the refused start left %d conversations after %d more server boots, want the one held on the server that runs", len(db.Sessions), len(db.Boots)-boots)
	}

	mark = len(app.Log())
	sendPeerMessage(t, cli, "lead", kept, "say hello from lead")
	app.AwaitTerminalScreen(terminal, "opencode turn 2 succeeded")
	testworld.AwaitSessionSince(app, mark, kept, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if !slices.ContainsFunc(openCodeMessages(t, w, "synthetic"), func(m fakeagent.OpenCodeMessage) bool { return strings.Contains(m.Text, "attn inbox") }) {
		t.Fatalf("the message did not reach the conversation through its server: %+v", openCodeRoot(t, w).Messages)
	}

	w.restart()
	app = w.App()
	if db := onlyOpenCodeDB(t, w); len(db.Boots) != boots {
		t.Fatalf("after attn restarted with OpenCode terminals off, the server booted %d more times, want it kept", len(db.Boots)-boots)
	}
	mark = len(app.Log())
	typeInto(app, terminal, "prompt say after the restart\r")
	app.AwaitTerminalScreen(terminal, "opencode turn 3 succeeded")
	testworld.AwaitSessionSince(app, mark, kept, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateIdle && s.Label == "fake title: say first"
	})

	closeSessions(t, app, kept)
	awaitClosed(app, kept)
	resumed := w.Spawn(app, fakeagent.OpenCode, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.Kind = protocol.Ptr(protocol.SessionKindTerminal)
		m.ResumeSessionID = protocol.Ptr(root)
	})
	app.AwaitTerminalScreen(app.Terminal(resumed), "opencode session "+root)
}

func TestResumingAnOpenCodeConversationSucceedsWhileTheServersLastSessionCloses(t *testing.T) {
	t.Setenv("ATTN_PTY_HOST_BINARY", testworld.SharedHostBinary(t))
	w := newWorld(t, fakeagent.OpenCode)
	t.Cleanup(func() { ptyhost.ReapDataDir(w.Dir) })
	idle := w.PassesOf(pausepoint.OpenCodeServerIdle)
	app := w.App()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	earlier := spawnOpenCode(w, app, w.Path("shop"))
	terminal := app.Terminal(earlier)
	app.AwaitTerminalScreen(terminal, "opencode follows the server")
	typeInto(app, terminal, "prompt say first\r")
	app.AwaitTerminalScreen(terminal, "opencode turn 1 succeeded")
	conversation := openCodeRoot(t, w).ID
	last := spawnOpenCode(w, app, w.Path("shop"))
	app.AwaitTerminalScreen(app.Terminal(last), "opencode follows the server")
	closeSessions(t, app, earlier)
	awaitClosed(app, earlier)

	asking := w.PauseAt(pausepoint.OpenCodeServerAsking)
	resumer, resumed := w.App(), make(chan protocol.SpawnResultMessage, 1)
	go func() {
		result, _, _ := w.RequestSpawn(resumer, fakeagent.OpenCode, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
			m.Kind = protocol.Ptr(protocol.SessionKindTerminal)
			m.ResumeSessionID = protocol.Ptr(conversation)
		})
		resumed <- result
	}()
	asking.Await()
	closeSessions(t, app, last)
	awaitClosed(app, last)
	<-idle
	asking.Release()
	result := <-resumed
	if !result.Success {
		t.Fatalf("resume %s while the profile's last OpenCode session closed: %s", conversation, protocol.Deref(result.Error))
	}
	resumer.AwaitTerminalScreen(resumer.Terminal(string(result.ID)), "opencode session "+conversation)
}

func TestOpenCodeConfigChangesReloadLiveServerAndInvalidateCachedCatalogs(t *testing.T) {
	configRoot := t.TempDir()
	dotfiles := t.TempDir()
	if err := os.MkdirAll(filepath.Join(configRoot, "opencode"), 0o700); err != nil {
		t.Fatal(err)
	}
	realConfig := filepath.Join(dotfiles, "opencode.json")
	writeConfig := func(models ...string) {
		t.Helper()
		entries := map[string]any{}
		for _, m := range models {
			entries[m] = map[string]any{"name": strings.ToUpper(m)}
		}
		raw, err := json.Marshal(map[string]any{
			"provider": map[string]any{
				"acme": map[string]any{"models": entries},
			},
		})
		if err != nil {
			t.Fatal(err)
		}
		tmp := realConfig + ".tmp"
		if err := os.WriteFile(tmp, raw, 0o600); err != nil {
			t.Fatal(err)
		}
		if err := os.Rename(tmp, realConfig); err != nil {
			t.Fatal(err)
		}
	}
	writeConfig("m1")
	if err := os.Symlink(realConfig, filepath.Join(configRoot, "opencode", "opencode.json")); err != nil {
		t.Fatal(err)
	}
	t.Setenv("XDG_CONFIG_HOME", configRoot)

	w := newWorld(t, fakeagent.OpenCode)
	app := w.App()
	side := w.AppOn(string(createProfile(app, "Side").ID))
	setSetting(t, app, "opencode_terminal_enabled", "true")

	session := spawnOpenCode(w, app, w.Path("shop"))
	terminal := app.Terminal(session)
	app.AwaitTerminalScreen(terminal, "opencode follows the server")
	profileDBPath, started := onlyOpenCodeDBAt(t, w)

	hasModel := func(res protocol.HarnessModelsResultMessage, id string) bool {
		return res.Success && slices.ContainsFunc(res.Models, func(m protocol.HarnessModel) bool { return m.ID == id })
	}

	if initial := harnessCatalog(app, "opencode", protocol.SessionKindTerminal, false); !hasModel(initial, "acme/m1") {
		t.Fatalf("initial catalog missing acme/m1: %+v", initial)
	}

	writeConfig("m1", "m2")
	if refreshed := harnessCatalog(app, "opencode", protocol.SessionKindTerminal, true); !hasModel(refreshed, "acme/m2") {
		t.Fatalf("profile refresh missed acme/m2: %+v", refreshed)
	}
	db, err := fakeagent.ReadOpenCodeDB(profileDBPath)
	if err != nil {
		t.Fatal(err)
	}
	if len(db.Boots) != len(started.Boots) || db.Reloads != 1 {
		t.Fatalf("profile refresh booted the server %d times and reloaded it %d times, want 1 reload alone", len(db.Boots)-len(started.Boots), db.Reloads)
	}

	writeConfig("m1", "m2", "m3")
	appMark, sideMark := len(app.Log()), len(side.Log())
	typeInto(app, terminal, "reload\r")
	isOpenCodeChanged := func(m protocol.HarnessModelsChangedMessage) bool {
		return m.Harness == "opencode" && m.Kind == protocol.SessionKindTerminal
	}
	testworld.AwaitSince(app, appMark, protocol.EventHarnessModelsChanged, isOpenCodeChanged)
	testworld.AwaitSince(side, sideMark, protocol.EventHarnessModelsChanged, isOpenCodeChanged)
	if afterEvent := harnessCatalog(app, "opencode", protocol.SessionKindTerminal, false); !hasModel(afterEvent, "acme/m3") {
		t.Fatalf("profile catalog stayed stale after server model.updated event: %+v", afterEvent)
	}
}
