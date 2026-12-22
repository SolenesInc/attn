package daemon_test

import (
	"reflect"
	"slices"
	"testing"
	"testing/synctest"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const brokenHandler = "local ui = require(\"@rune/ui\")\n\nreturn {\n\trender = function()\n\t\treturn ui.button({ label = \"Go\", onPress = function() error(\"boom\") end })\n\tend,\n}\n"

func reportModuleScreen(w *world, app *testworld.Peer, version int, runs bool, problem string, line int) {
	app.T.Helper()
	report := protocol.ModuleScreenReportMessage{Cmd: protocol.CmdModuleScreenReport, DesktopID: "desktop-1", TileID: "tile-1", Module: "feed", Screen: "feed", Version: version, Runs: runs}
	if problem != "" {
		report.Problem, report.Line = protocol.Ptr(problem), protocol.Ptr(line)
	}
	app.Send(report)
	w.settle()
}

func feedScreen(t *testing.T, show protocol.ModuleShowResult) protocol.ModuleScreenShown {
	t.Helper()
	if len(show.Screens) != 1 || show.Screens[0].Name != "feed" {
		t.Fatalf("module show feed lists the screens %+v, want feed alone", show.Screens)
	}
	return show.Screens[0]
}

func TestModulesShowWhetherAnAppShowsEachScreenAndListItsProblemsUntilAFixedVersionRunsOrItsAppLeaves(t *testing.T) {
	inProcess(t, needsBubble)
	requireModuleChecker(t)
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "modules_enabled", "true")
		folder := newModuleFolder(t, cli, "feed")
		writeModuleFiles(t, folder, map[string]string{"feed.luau": brokenHandler})
		mark := len(app.Log())
		runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "feed"})
		awaitModuleSource(app, mark, "feed", 1)

		failed := "runtime error: feed.luau:5: boom"
		fix := "Fix the script in the module's folder and save it: each window runs the new version at once, and this problem goes once it runs well. attn module show feed says when a save has a problem and does not run."
		read := func(when string, shown bool, problems []protocol.ViewProblem) {
			t.Helper()
			got := feedScreen(t, runModule[protocol.ModuleShowResult](t, cli, "module show", command.ModuleShowArgs{Module: "feed"}))
			if problems == nil {
				problems = []protocol.ViewProblem{}
			}
			if got.Shown != shown || !reflect.DeepEqual(got.Problems, problems) {
				t.Fatalf("%s module show says feed is shown %v with problems %+v, want %v with %+v", when, got.Shown, got.Problems, shown, problems)
			}
		}

		read("before an app shows the screen", false, nil)
		reportModuleScreen(w, app, 1, true, "", 0)
		read("once an app runs the screen", true, nil)
		reportModuleScreen(w, app, 1, true, failed, 5)
		read("after its handler raised an error", true, []protocol.ViewProblem{{Line: 5, Text: failed, Fix: fix}})

		writeModuleFiles(t, folder, map[string]string{"feed.luau": "local ui = require(\"@rune/ui\")\n\nreturn {\n\trender = function()\n\t\treturn ui.button({ label = \"Go\", onPress = function() end })\n\tend,\n}\n"})
		mark = len(app.Log())
		runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "feed"})
		awaitModuleSource(app, mark, "feed", 2)
		read("once the corrected version is applied, before the app runs it", false, nil)
		reportModuleScreen(w, app, 2, true, "", 0)
		read("once the app runs the corrected version", true, nil)

		reportModuleScreen(w, app, 2, false, "", 0)
		read("after no window shows the screen", false, nil)

		reportModuleScreen(w, app, 2, true, failed, 5)
		app.Close()
		synctest.Wait()
		read("after the app that reported left", false, nil)
	})
}

func TestModulesShowEachWarningOfTheRunningVersionOnceUntilAnotherVersionRunsOrItsAppLeaves(t *testing.T) {
	inProcess(t, needsBubble)
	requireModuleChecker(t)
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "modules_enabled", "true")
		folder := newModuleFolder(t, cli, "feed")
		save := func(label string, version int) {
			t.Helper()
			writeModuleFiles(t, folder, map[string]string{"feed.luau": "local ui = require(\"@rune/ui\")\n\nreturn {\n\trender = function()\n\t\treturn ui.text(\"" + label + "\")\n\tend,\n}\n"})
			mark := len(app.Log())
			runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "feed"})
			awaitModuleSource(app, mark, "feed", version)
		}
		warn := func(tile string, version int, warnings ...string) {
			app.Send(protocol.ModuleScreenReportMessage{Cmd: protocol.CmdModuleScreenReport, DesktopID: "desktop-1", TileID: tile, Module: "feed", Screen: "feed", Version: version, Runs: true, Warnings: warnings})
			synctest.Wait()
		}
		read := func(when string, warnings ...string) {
			t.Helper()
			got := feedScreen(t, runModule[protocol.ModuleShowResult](t, cli, "module show", command.ModuleShowArgs{Module: "feed"}))
			if len(got.Problems) != 0 || !slices.Equal(got.Warnings, warnings) {
				t.Fatalf("%s module show lists the warnings %q and problems %+v, want the warnings %q alone", when, got.Warnings, got.Problems, warnings)
			}
		}

		save("one", 1)
		warn("tile-1", 1, "unknown colour nosuch")
		warn("tile-2", 1, "unknown colour other", "unknown colour nosuch")
		read("with the screen in two tiles", "unknown colour nosuch", "unknown colour other")

		save("two", 2)
		read("once another version is applied, before the app runs it")
		warn("tile-1", 2)
		warn("tile-2", 2)
		read("once the app runs a version that logs none")

		warn("tile-1", 2, "unknown colour nosuch")
		app.Close()
		synctest.Wait()
		read("after the app that reported left")
	})
}

func TestModulesRefuseAScreenReportForAModuleOfAnotherProfile(t *testing.T) {
	requireModuleChecker(t)
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "modules_enabled", "true")
		other := createProfile(app, "Other")
		if err := w.InjectSession("s-other", "s-other", w.Path("other-work"), "claude", other.ID); err != nil {
			t.Fatalf("inject other session: %v", err)
		}
		inOther := func(name string, args any, out any) {
			t.Helper()
			if err := cli.RunCommand(name, "s-other", args, out); err != nil {
				t.Fatalf("%s in the other profile: %v", name, err)
			}
		}
		var made protocol.ModuleResult
		inOther("module new", command.ModuleNewArgs{Module: "feed"}, &made)
		writeModuleFiles(t, protocol.Deref(made.Module.Folder), map[string]string{"feed.luau": brokenHandler})
		inOther("module apply", command.ModuleApplyArgs{Module: "feed"}, &protocol.ModuleApplyResult{})
		shownInOther := func() protocol.ModuleScreenShown {
			t.Helper()
			var show protocol.ModuleShowResult
			inOther("module show", command.ModuleShowArgs{Module: "feed"}, &show)
			return feedScreen(t, show)
		}

		failed := "runtime error: feed.luau:5: boom"
		reportModuleScreen(w, app, 2, true, failed, 5)
		if got := shownInOther(); got.Shown || len(got.Problems) != 0 {
			t.Fatalf("an app showing the first profile reported feed, and the other profile's module show says it is shown %v with problems %+v, want neither", got.Shown, got.Problems)
		}

		selectProfile(app, other.ID)
		reportModuleScreen(w, app, 2, true, failed, 5)
		if got := shownInOther(); !got.Shown || len(got.Problems) != 1 || got.Problems[0].Text != failed {
			t.Fatalf("once the app shows the other profile its report is shown %v with problems %+v, want shown with %q", got.Shown, got.Problems, failed)
		}
	})
}
