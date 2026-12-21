package daemon_test

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"testing/synctest"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const watchManifest = `name  = "feed"
title = "Feed"

[screen.feed]
script = "feed.luau"
place  = "tile"

[data.inbox]

[program.watch]
run   = ["./watch"]
every = "10s"
when  = "shown"
`

// watchedModule is feed with watch, a program with every = "10s" and when = "shown" that counts its runs in a file.
type watchedModule struct {
	t      *testing.T
	cli    *client.Client
	folder string
	runs   string
}

func newWatchedModule(t *testing.T, w *world, cli *client.Client) *watchedModule {
	t.Helper()
	m := &watchedModule{t: t, cli: cli, folder: newModuleFolder(t, cli, "feed"), runs: w.Path("watch-runs")}
	writeModuleFiles(t, m.folder, map[string]string{"watch": fmt.Sprintf("#!/bin/sh\necho \"$ATTN_MODULE_PROGRAM\" >> %q\n", m.runs)})
	if err := os.Chmod(filepath.Join(m.folder, "watch"), 0o755); err != nil {
		t.Fatal(err)
	}
	m.apply(watchManifest)
	return m
}

func (m *watchedModule) apply(manifest string) {
	m.t.Helper()
	writeModuleFiles(m.t, m.folder, map[string]string{"module.toml": manifest})
	if applied := runModule[protocol.ModuleApplyResult](m.t, m.cli, "module apply", command.ModuleApplyArgs{Module: "feed"}); !applied.Applied {
		m.t.Fatalf("apply = %+v, want a new version", applied)
	}
	synctest.Wait()
}

func (m *watchedModule) start() {
	m.t.Helper()
	asPerson[protocol.ModuleProgramsResult](m.t, m.cli, "module start", command.ModuleStartArgs{Module: "feed"})
	synctest.Wait()
}

func (m *watchedModule) ran(program string, want int, when string) {
	m.t.Helper()
	content, err := os.ReadFile(m.runs)
	if err != nil && !os.IsNotExist(err) {
		m.t.Fatal(err)
	}
	if got := strings.Count(string(content), program+"\n"); got != want {
		m.t.Fatalf("%s, %s ran %d times in all, want %d", when, program, got, want)
	}
}

func (m *watchedModule) listed(program string) protocol.ModuleProgramListing {
	m.t.Helper()
	for _, listing := range asPerson[protocol.ModuleProgramsResult](m.t, m.cli, "module programs", command.ModuleProgramsArgs{Module: "feed"}).Programs {
		if listing.Program == program {
			return listing
		}
	}
	m.t.Fatalf("module programs feed does not list %s", program)
	return protocol.ModuleProgramListing{}
}

func reportFeed(app *testworld.Peer, desktop, tile string, runs bool) {
	app.T.Helper()
	app.Send(protocol.ModuleScreenReportMessage{Cmd: protocol.CmdModuleScreenReport, DesktopID: desktop, TileID: tile, Module: "feed", Screen: "feed", Version: 1, Runs: runs})
	synctest.Wait()
}

func TestModulesRunAShownProgramAtItsIntervalWhileATileShowsThemAndOnceMoreWhenTheyAreBack(t *testing.T) {
	inProcess(t, needsBubble)
	requireModuleChecker(t)
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "modules_enabled", "true")
		m := newWatchedModule(t, w, cli)
		show := func(runs bool) { t.Helper(); reportFeed(app, "desktop-1", "tile-1", runs) }

		m.start()
		w.advance(time.Minute)
		m.ran("watch", 0, "started a minute ago with no screen shown")
		show(true)
		m.ran("watch", 1, "once a tile shows the module")
		w.advance(10 * time.Second)
		w.advance(10 * time.Second)
		m.ran("watch", 3, "after two intervals shown")

		show(false)
		w.advance(time.Minute)
		m.ran("watch", 3, "after a minute not shown")
		show(true)
		m.ran("watch", 4, "shown again after its time came")
		show(false)
		show(true)
		m.ran("watch", 4, "hidden and shown again before its time came")
		w.advance(9 * time.Second)
		m.ran("watch", 4, "a second before its time")
		w.advance(time.Second)
		m.ran("watch", 5, "at its time")

		for range 100 {
			app.Send(protocol.ModuleScreenReportMessage{Cmd: protocol.CmdModuleScreenReport, DesktopID: "desktop-1", TileID: "tile-1", Module: "feed", Screen: "feed", Version: 1, Runs: true})
		}
		app.Close()
		synctest.Wait()
		w.advance(time.Minute)
		m.ran("watch", 5, "a minute after the app that showed it left with reports still queued")
		reportFeed(w.App(), "desktop-1", "tile-1", true)
		m.ran("watch", 6, "once an app shows it again")
	})
}

func TestModulesRunAShownProgramForTheSidebarAndForAnyAppButNotForATitleBar(t *testing.T) {
	inProcess(t, needsBubble)
	requireModuleChecker(t)
	inBubble(t, func(t *testing.T, w *world) {
		first, second, cli := w.App(), w.App(), w.Client()
		placeSessions(t, w, first, cli, "s1")
		setSetting(t, first, "modules_enabled", "true")
		m := newWatchedModule(t, w, cli)
		m.apply(watchManifest + "\n[program.steady]\nrun   = [\"./watch\"]\nevery = \"10s\"\n")
		m.start()
		m.ran("steady", 1, "started with nothing shown")

		reportFeed(first, "module.title-bar", "feed/feed", true)
		w.advance(10 * time.Second)
		m.ran("watch", 0, "with a title bar alone showing the module")
		m.ran("steady", 2, "with a title bar alone showing the module")

		reportFeed(first, "module.sidebar", "feed/feed", true)
		m.ran("watch", 1, "once the sidebar shows the module")
		reportFeed(second, "desktop-1", "tile-1", true)
		first.Close()
		synctest.Wait()
		w.advance(10 * time.Second)
		m.ran("watch", 2, "after one of two apps that showed the module left")

		second.Send(protocol.ViewScriptReportMessage{Cmd: protocol.CmdViewScriptReport, DesktopID: "desktop-1", TileID: "tile-1"})
		synctest.Wait()
		w.advance(time.Minute)
		m.ran("watch", 2, "a minute after the module's last tile closed")
		m.ran("steady", 9, "a minute after the module's last tile closed")
	})
}

func TestModulesRunNoShownProgramAfterTheHomeRestartsUntilAnAppShowsThem(t *testing.T) {
	inProcess(t, needsBubble)
	requireModuleChecker(t)
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "modules_enabled", "true")
		m := newWatchedModule(t, w, cli)
		reportFeed(app, "desktop-1", "tile-1", true)
		m.start()
		m.ran("watch", 1, "started while its module is shown")

		w.restart()
		app, m.cli = w.App(), w.Client()
		w.advance(time.Minute)
		m.ran("watch", 1, "a minute after the home restarted with nothing shown")
		reportFeed(app, "desktop-1", "tile-1", true)
		m.ran("watch", 2, "once an app shows its module to the restarted home")
	})
}

func TestModulesListAShownProgramAsWaitingWhileItIsDueAndStopItWhenItsLineChanges(t *testing.T) {
	inProcess(t, needsBubble)
	requireModuleChecker(t)
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "modules_enabled", "true")
		m := newWatchedModule(t, w, cli)
		mark := len(app.Log())
		m.start()
		awaitScreenPrograms(app, mark, screenPrograms{"watch": protocol.ModuleProgramStatusStarted})
		due := m.listed("watch")
		if due.State != protocol.ModuleProgramStateWaiting || due.NextStartAt != nil || protocol.Deref(due.When) != protocol.ModuleProgramWhenShown {
			t.Fatalf("due with its module not shown, module programs lists %+v, want waiting when shown with no next start", due)
		}

		reportFeed(app, "desktop-1", "tile-1", true)
		if between := m.listed("watch"); between.State != protocol.ModuleProgramStateWaiting || between.NextStartAt == nil {
			t.Fatalf("between runs with its module shown, module programs lists %+v, want waiting with its next start", between)
		}
		reportFeed(app, "desktop-1", "tile-1", false)
		w.advance(10 * time.Second)
		if due := m.listed("watch"); due.State != protocol.ModuleProgramStateWaiting || due.NextStartAt != nil {
			t.Fatalf("due again with its module not shown, module programs lists %+v, want waiting with no next start", due)
		}

		always := strings.Replace(watchManifest, "when  = \"shown\"\n", "", 1)
		m.apply(always)
		w.advance(time.Minute)
		m.ran("watch", 1, "a minute after a version without the line")
		if got := m.listed("watch"); got.State != protocol.ModuleProgramStateChanged || got.When != nil {
			t.Fatalf("after a version without the line, module programs lists %+v, want changed with no when", got)
		}
		m.start()
		m.ran("watch", 2, "started again without the line")

		m.apply(watchManifest)
		reportFeed(app, "desktop-1", "tile-1", true)
		w.advance(time.Minute)
		m.ran("watch", 2, "shown for a minute after a version with the line back")
		if got := m.listed("watch"); got.State != protocol.ModuleProgramStateChanged {
			t.Fatalf("after a version with the line back, module programs lists %+v, want changed", got)
		}
		m.start()
		m.ran("watch", 3, "started again while its module is shown")

		writeModuleFiles(t, m.folder, map[string]string{"module.toml": strings.Replace(watchManifest, "every = \"10s\"\n", "", 1)})
		if code, message := refusedModule(t, cli, "module apply", command.ModuleApplyArgs{Module: "feed"}); code != "bad_manifest" || !strings.Contains(message, "program.watch") {
			t.Fatalf("applying when = \"shown\" without every = %s %q, want bad_manifest naming program.watch", code, message)
		}
	})
}
