package daemon_test

import (
	"bytes"
	"os"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func awaitSharedCodex(app *testworld.Peer, match func(*protocol.SharedCodexState) bool) {
	app.T.Helper()
	testworld.Await(app, protocol.EventSharedCodexChanged, func(m protocol.SharedCodexChangedMessage) bool { return match(m.SharedCodex) })
}

func awaitSharedCodexFromConnect(app *testworld.Peer, match func(*protocol.SharedCodexState) bool) {
	app.T.Helper()
	if s := app.Initial.SharedCodex; s != nil && match(s) {
		return
	}
	awaitSharedCodex(app, match)
}

func sharedCodexVersions(s *protocol.SharedCodexState, running, installed, latest string, restart protocol.SharedCodexRestart) bool {
	return s != nil && protocol.Deref(s.RunningVersion) == running && protocol.Deref(s.InstalledVersion) == installed &&
		protocol.Deref(s.LatestVersion) == latest && s.Restart == restart
}

func TestSharedCodexReportsItsRunningInstalledAndNewestVersionsInsteadOfCodexsUpdatePrompt(t *testing.T) {
	w := &world{World: prepareWorld(t, fakeagent.Codex)}
	w.SetCodexVersion("0.162.1")
	w.SetCodexLatest("0.163.0")
	w.start()
	app := w.App()
	awaitSharedCodexFromConnect(app, func(s *protocol.SharedCodexState) bool {
		return sharedCodexVersions(s, "", "0.162.1", "0.163.0", protocol.SharedCodexRestartNone)
	})

	session := w.Spawn(app, fakeagent.Codex, w.Path("shop"))
	codex := w.Launched(session)
	app.TypeLine(session, "add a discount field")
	if got := codex.Prompted(); got != "add a discount field" {
		t.Fatalf("the shared Codex took %q, want the prompt typed into it", got)
	}
	app.AwaitScreen(session, "add a discount field")
	if screen := app.Screen(session); bytes.Contains(screen, []byte("Update available")) {
		t.Errorf("the shared Codex terminal showed Codex's own update prompt: %q", screen)
	}
	awaitSharedCodex(app, func(s *protocol.SharedCodexState) bool {
		return sharedCodexVersions(s, "0.162.1", "0.162.1", "0.163.0", protocol.SharedCodexRestartNone)
	})
	w.SetCodexVersion("0.163.0")
	second := w.Spawn(app, fakeagent.Codex, w.Path("cart"))
	w.Launched(second)
	awaitSharedCodex(app, func(s *protocol.SharedCodexState) bool {
		return sharedCodexVersions(s, "0.162.1", "0.163.0", "0.163.0", protocol.SharedCodexRestartPending)
	})
	if s := w.App().Initial.SharedCodex; !sharedCodexVersions(s, "0.162.1", "0.163.0", "0.163.0", protocol.SharedCodexRestartPending) {
		t.Errorf("a new connection was sent %+v, want the restart pending", s)
	}

	home := app.SelectedProfile()
	side := createProfile(app, "side")
	if s := w.AppOn(side.ID).Initial.SharedCodex; !sharedCodexVersions(s, "", "0.163.0", "0.163.0", protocol.SharedCodexRestartNone) {
		t.Errorf("a new connection to a profile with no Codex running was sent %+v", s)
	}
	selectProfile(app, side.ID)
	testworld.Await(app, protocol.EventSharedCodexChanged, func(m protocol.SharedCodexChangedMessage) bool {
		return m.ProfileID == side.ID && sharedCodexVersions(m.SharedCodex, "", "0.163.0", "0.163.0", protocol.SharedCodexRestartNone)
	})
	selectProfile(app, home)
	testworld.Await(app, protocol.EventSharedCodexChanged, func(m protocol.SharedCodexChangedMessage) bool {
		return m.ProfileID == home && sharedCodexVersions(m.SharedCodex, "0.162.1", "0.163.0", "0.163.0", protocol.SharedCodexRestartPending)
	})
}

func TestATerminalStillOnAnOlderCodexThanItsAppServerIsReported(t *testing.T) {
	w := &world{World: prepareWorld(t, fakeagent.Codex)}
	w.SetCodexVersion("0.162.1")
	w.SetCodexLatest("0.162.1")
	w.start()
	app := w.App()
	session := w.Spawn(app, fakeagent.Codex, w.Path("shop"))
	codex := w.Launched(session)
	terminal := w.Terminal(session)
	awaitSharedCodex(app, func(s *protocol.SharedCodexState) bool {
		return sharedCodexVersions(s, "0.162.1", "0.162.1", "0.162.1", protocol.SharedCodexRestartNone) && len(s.StaleSessions) == 0
	})

	w.SetCodexVersion("0.163.0")
	codex.CrashAppServer()
	app.TypeLine(session, "add a discount field")
	if got := codex.Prompted(); got != "add a discount field" {
		t.Fatalf("codex received %q after its app-server came back", got)
	}
	awaitSharedCodex(app, func(s *protocol.SharedCodexState) bool {
		return s != nil && protocol.Deref(s.RunningVersion) == "0.163.0" && slices.Equal(s.StaleSessions, []protocol.SessionID{protocol.SessionID(session)})
	})

	codex.Reply("Added. <!-- attn:state=idle -->")
	moveOn(t, app, codex, terminal, "/new", "add a tax field")
	moved := sessionShownIn(t, w, app, terminal)
	if moved == session {
		t.Fatalf("terminal %s still shows %s after /new and a prompt", terminal, session)
	}
	awaitSharedCodex(app, func(s *protocol.SharedCodexState) bool {
		return s != nil && slices.Equal(s.StaleSessions, []protocol.SessionID{protocol.SessionID(moved)})
	})
}

func TestSharedCodexRunsTheConfiguredCodexForItsAppServerAndItsTerminals(t *testing.T) {
	w := &world{World: prepareWorld(t, fakeagent.Codex)}
	w.SetCodexVersion("0.162.1")
	w.start()
	app := w.App()
	configured := w.InstallCodexAt("configured-codex", "0.170.0")
	awaitSharedCodexFromConnect(app, func(s *protocol.SharedCodexState) bool {
		return s != nil && protocol.Deref(s.InstalledVersion) == "0.162.1"
	})
	setSetting(t, app, "codex_executable", configured)
	awaitSharedCodex(app, func(s *protocol.SharedCodexState) bool {
		return s != nil && protocol.Deref(s.InstalledVersion) == "0.170.0"
	})
	session := w.Spawn(app, fakeagent.Codex, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.Executable = protocol.Ptr(configured)
	})
	if got := w.Launched(session).Argv[0]; got != configured {
		t.Errorf("the terminal ran %s, want the configured %s", got, configured)
	}
	if got := w.CodexServer().Argv()[0]; got != configured {
		t.Errorf("the app-server ran %s, want the configured %s", got, configured)
	}
	awaitSharedCodex(app, func(s *protocol.SharedCodexState) bool {
		return s != nil && protocol.Deref(s.RunningVersion) == "0.170.0" && protocol.Deref(s.InstalledVersion) == "0.170.0"
	})
}

func TestNewSharedCodexTerminalsRunTheAppServersCodexWhileItIsStillInstalled(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	codex := w.InstallStandaloneCodex("standalone", "0.162.1")
	setSetting(t, app, "codex_executable", codex)
	spawn := func(project string) string {
		return w.Spawn(app, fakeagent.Codex, w.Path(project), func(m *protocol.SpawnSessionMessage) {
			m.Executable = protocol.Ptr(codex)
		})
	}
	ran := func(session string) string { return w.Launched(session).Argv[0] }
	shop := spawn("shop")
	if got := ran(shop); got != codex {
		t.Fatalf("the first terminal ran %s, want the installed %s", got, codex)
	}
	awaitSharedCodex(app, func(s *protocol.SharedCodexState) bool {
		return s != nil && protocol.Deref(s.RunningVersion) == "0.162.1"
	})

	w.InstallStandaloneCodex("standalone", "0.163.0")
	running := w.Path("standalone", "releases", "0.162.1", "bin", "codex")
	if got := ran(spawn("cart")); got != running {
		t.Errorf("a terminal opened after 0.163.0 was installed ran %s, want the app-server's %s", got, running)
	}
	reloadRespawned(t, app, shop)
	if got := ran(shop); got != running {
		t.Errorf("a terminal reloaded after 0.163.0 was installed ran %s, want the app-server's %s", got, running)
	}
	awaitSharedCodex(app, func(s *protocol.SharedCodexState) bool {
		return s != nil && protocol.Deref(s.RunningVersion) == "0.162.1" && protocol.Deref(s.InstalledVersion) == "0.163.0" && len(s.StaleSessions) == 0
	})

	if err := os.RemoveAll(w.Path("standalone", "releases", "0.162.1")); err != nil {
		t.Fatal(err)
	}
	if got := ran(spawn("tax")); got != codex {
		t.Errorf("a terminal opened after 0.162.1 was removed ran %s, want the installed %s", got, codex)
	}
}

func TestNewSharedCodexTerminalsRunTheInstalledCodexWhenTheAppServerRanThroughAShim(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	shim := w.InstallMiseCodex("mise", "0.162.1")
	standalone := w.InstallStandaloneCodex("standalone", "0.163.0")
	spawn := func(project, codex string) string {
		setSetting(t, app, "codex_executable", codex)
		session := w.Spawn(app, fakeagent.Codex, w.Path(project), func(m *protocol.SpawnSessionMessage) {
			m.Executable = protocol.Ptr(codex)
		})
		return w.Launched(session).Argv[0]
	}
	if got := spawn("shop", shim); got != shim {
		t.Fatalf("the first terminal ran %s, want the mise shim %s", got, shim)
	}
	awaitSharedCodex(app, func(s *protocol.SharedCodexState) bool {
		return s != nil && protocol.Deref(s.RunningVersion) == "0.162.1"
	})

	if got := spawn("cart", standalone); got != standalone {
		t.Errorf("a terminal opened after switching to the standalone Codex ran %s, want %s", got, standalone)
	}
}
