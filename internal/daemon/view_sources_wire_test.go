package daemon_test

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const liveView = `# main

:::data run="scripts/status.sh" every="10s"
:::

:::status state
:::
`

const statusScript = "#!/bin/sh\necho ran >> runs.log\necho \"{\\\"state\\\": \\\"green\\\", \\\"runs\\\": $(wc -l < runs.log)}\"\n"

func writeStatusScript(t *testing.T, folder, script string) {
	t.Helper()
	path := filepath.Join(folder, "scripts", "status.sh")
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(script), 0o755); err != nil {
		t.Fatal(err)
	}
}

func viewRuns(t *testing.T, folder string) int {
	t.Helper()
	log, err := os.ReadFile(filepath.Join(folder, "runs.log"))
	if os.IsNotExist(err) {
		return 0
	}
	if err != nil {
		t.Fatal(err)
	}
	return strings.Count(string(log), "\n")
}

func awaitRunTile(app *testworld.Peer, path string, from int, want func(*protocol.ViewDocument) bool) protocol.DesktopTileContentMessage {
	app.T.Helper()
	return testworld.AwaitSince(app, from, protocol.EventDesktopTileContent, func(e protocol.DesktopTileContentMessage) bool {
		return e.Path == path && e.View != nil && want(e.View)
	})
}

func startView(app *testworld.Peer, tile protocol.DesktopTileContentMessage) {
	app.T.Helper()
	app.Send(protocol.ViewStartMessage{Cmd: protocol.CmdViewStart, DesktopID: tile.DesktopID, TileID: tile.TileID})
}

func runCommandState(view *protocol.ViewDocument) string {
	if len(view.Commands) != 1 {
		return ""
	}
	return string(view.Commands[0].State) + " " + protocol.Deref(view.Commands[0].Change)
}

func TestAViewRunsItsCommandOnlyOnceTheUserStartsItAndStopsWhenTheScriptChanges(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "views_enabled", "true")
		folder := w.Path("main")
		view := filepath.Join(folder, "view.md")
		writeViewFolder(t, folder, map[string]string{"view.md": liveView})
		writeStatusScript(t, folder, statusScript)

		if _, err := cli.OpenMarkdown(view, "s1"); err != nil {
			t.Fatalf("open: %v", err)
		}
		opened := awaitRunTile(app, view, 0, func(*protocol.ViewDocument) bool { return true })
		if opened.View == nil || runCommandState(opened.View) != "waiting " || viewSourceStates(opened.View)["scripts/status.sh"] != "waiting " {
			t.Fatalf("the opened view is %+v, want its one command waiting and its source waiting", opened.View)
		}
		w.advance(time.Minute)
		if runs := viewRuns(t, folder); runs != 0 {
			t.Fatalf("opening the view ran its command %d times before the user started it", runs)
		}

		mark := len(app.Log())
		startView(app, opened)
		live := awaitRunTile(app, view, mark, func(v *protocol.ViewDocument) bool {
			return viewValues(v)["scripts/status.sh"] == `{"runs":1,"state":"green"}`
		})
		if runCommandState(live.View) != "started " || viewSourceStates(live.View)["scripts/status.sh"] != "ok " {
			t.Errorf("after the user started it the view is %q with source %q, want started and ok", runCommandState(live.View), viewSourceStates(live.View)["scripts/status.sh"])
		}
		mark = len(app.Log())
		w.advance(10 * time.Second)
		awaitRunTile(app, view, mark, func(v *protocol.ViewDocument) bool {
			return viewValues(v)["scripts/status.sh"] == `{"runs":2,"state":"green"}`
		})

		mark = len(app.Log())
		writeStatusScript(t, folder, statusScript+"echo changed >&2\n")
		w.advance(time.Second)
		stopped := awaitRunTile(app, view, mark, func(v *protocol.ViewDocument) bool {
			return runCommandState(v) == "changed changed since you started it"
		})
		if got := viewSourceStates(stopped.View)["scripts/status.sh"]; got != "out_of_date " {
			t.Errorf("after the script changed its source is %q, want out_of_date", got)
		}
		if got := viewValues(stopped.View)["scripts/status.sh"]; got != `{"runs":2,"state":"green"}` {
			t.Errorf("after the script changed the view's values are %s, want the last ones kept", got)
		}
		w.advance(time.Minute)
		if runs := viewRuns(t, folder); runs != 2 {
			t.Fatalf("the changed script ran %d times, want the 2 runs from before it changed", runs)
		}

		mark = len(app.Log())
		startView(app, opened)
		awaitRunTile(app, view, mark, func(v *protocol.ViewDocument) bool {
			return runCommandState(v) == "started " && viewValues(v)["scripts/status.sh"] == `{"runs":3,"state":"green"}`
		})

		app.Close()
		w.advance(10 * time.Minute)
		if runs := viewRuns(t, folder); runs != 3 {
			t.Errorf("with no window showing the view its command ran %d times, want the 3 runs from before", runs)
		}
	})
}

func TestARunThatFailsKeepsTheLastValuesAndSaysWhy(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "views_enabled", "true")
		folder := w.Path("main")
		view := filepath.Join(folder, "view.md")
		writeViewFolder(t, folder, map[string]string{"view.md": liveView})
		writeStatusScript(t, folder, statusScript+"[ $(wc -l < runs.log) -lt 2 ] || { echo 'GitHub said no' >&2; exit 3; }\n")

		if _, err := cli.OpenMarkdown(view, "s1"); err != nil {
			t.Fatalf("open: %v", err)
		}
		opened := awaitRunTile(app, view, 0, func(*protocol.ViewDocument) bool { return true })
		mark := len(app.Log())
		startView(app, opened)
		awaitRunTile(app, view, mark, func(v *protocol.ViewDocument) bool {
			return viewValues(v)["scripts/status.sh"] == `{"runs":1,"state":"green"}`
		})
		mark = len(app.Log())
		w.advance(10 * time.Second)
		failed := awaitRunTile(app, view, mark, func(v *protocol.ViewDocument) bool {
			return strings.HasPrefix(viewSourceStates(v)["scripts/status.sh"], "failed ")
		})
		if got, want := viewSourceStates(failed.View)["scripts/status.sh"], "failed scripts/status.sh exited with status 3: GitHub said no"; got != want {
			t.Errorf("the failed run reads %q, want %q", got, want)
		}
		if got := viewValues(failed.View)["scripts/status.sh"]; got != `{"runs":1,"state":"green"}` {
			t.Errorf("after the failed run the values are %s, want the last good ones", got)
		}
	})
}

func tileContentSentSince(app *testworld.Peer, path string, mark int) int {
	sent := 0
	for _, raw := range app.Log()[mark:] {
		var frame struct {
			Event string `json:"event"`
			Path  string `json:"path"`
		}
		if json.Unmarshal(raw, &frame) == nil && frame.Event == protocol.EventDesktopTileContent && frame.Path == path {
			sent++
		}
	}
	return sent
}

func openLiveView(t *testing.T, app *testworld.Peer, cli *client.Client, view string) protocol.DesktopTileContentMessage {
	t.Helper()
	if _, err := cli.OpenMarkdown(view, "s1"); err != nil {
		t.Fatalf("open: %v", err)
	}
	return awaitRunTile(app, view, 0, func(*protocol.ViewDocument) bool { return true })
}

func TestARunThatPrintsWhatItPrintedLastTimeSendsTheTileNothing(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "views_enabled", "true")
		folder := w.Path("main")
		view := filepath.Join(folder, "view.md")
		writeViewFolder(t, folder, map[string]string{"view.md": liveView})
		writeStatusScript(t, folder, "#!/bin/sh\necho ran >> runs.log\necho '{\"state\": \"green\"}'\n")
		opened := openLiveView(t, app, cli, view)

		mark := len(app.Log())
		startView(app, opened)
		awaitRunTile(app, view, mark, func(v *protocol.ViewDocument) bool {
			return viewValues(v)["scripts/status.sh"] == `{"state":"green"}`
		})
		w.advance(0)
		mark = len(app.Log())
		w.advance(10 * time.Second)
		w.advance(10 * time.Second)
		if runs := viewRuns(t, folder); runs != 3 {
			t.Fatalf("the command ran %d times in 20 s at every=10s, want 3", runs)
		}
		if sent := tileContentSentSince(app, view, mark); sent != 0 {
			t.Errorf("two runs that printed the same values sent the tile %d times, want none", sent)
		}
	})
}

func TestACommandAddedAboveAStartedOneWaitsWithNoValuesWhileTheStartedOneKeepsItsOwn(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "views_enabled", "true")
		folder := w.Path("main")
		view := filepath.Join(folder, "view.md")
		writeViewFolder(t, folder, map[string]string{"view.md": liveView})
		writeStatusScript(t, folder, statusScript)
		opened := openLiveView(t, app, cli, view)
		mark := len(app.Log())
		startView(app, opened)
		awaitRunTile(app, view, mark, func(v *protocol.ViewDocument) bool {
			return viewValues(v)["scripts/status.sh"] == `{"runs":1,"state":"green"}`
		})

		mark = len(app.Log())
		writeViewFolder(t, folder, map[string]string{"view.md": ":::data run=\"scripts/other.sh\" as=\"other\"\n:::\n\n" + liveView})
		w.advance(time.Second)
		edited := awaitRunTile(app, view, mark, func(v *protocol.ViewDocument) bool { return len(v.Commands) == 2 })
		states := map[string]string{}
		for _, command := range edited.View.Commands {
			states[command.Line] = string(command.State)
		}
		if states["scripts/other.sh"] != "waiting" || states["scripts/status.sh"] != "started" {
			t.Errorf("after adding a command above the started one the commands are %v, want the new one waiting and the started one started", states)
		}
		values := viewValues(edited.View)
		if _, shown := values["scripts/other.sh"]; shown {
			t.Errorf("the added command shows values %s before it ever ran", values["scripts/other.sh"])
		}
		if got := values["scripts/status.sh"]; got != `{"runs":1,"state":"green"}` {
			t.Errorf("the started command shows %s, want its own last values", got)
		}
		if runs := viewRuns(t, folder); runs != 1 {
			t.Errorf("adding a command above the started one reran it: %d runs, want 1", runs)
		}
	})
}

func TestAScriptWrittenAfterTheViewOpenedStartsWithTheUsersKey(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "views_enabled", "true")
		folder := w.Path("main")
		view := filepath.Join(folder, "view.md")
		writeViewFolder(t, folder, map[string]string{"view.md": liveView})
		opened := openLiveView(t, app, cli, view)

		mark := len(app.Log())
		writeStatusScript(t, folder, statusScript)
		w.advance(time.Second)
		written := awaitRunTile(app, view, mark, func(v *protocol.ViewDocument) bool {
			return len(v.Commands) == 1 && v.Commands[0].ScriptSHA256 != opened.View.Commands[0].ScriptSHA256
		})
		mark = len(app.Log())
		startView(app, written)
		awaitRunTile(app, view, mark, func(v *protocol.ViewDocument) bool {
			return viewValues(v)["scripts/status.sh"] == `{"runs":1,"state":"green"}`
		})
	})
}

func TestOneShotRunCommandRunsOnceAndStaysOkWithoutRerunning(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "views_enabled", "true")
		folder := w.Path("oneshot")
		view := filepath.Join(folder, "view.md")
		writeViewFolder(t, folder, map[string]string{"view.md": "# main\n\n:::data run=\"scripts/status.sh\"\n:::\n\n:::status state\n:::\n"})
		writeStatusScript(t, folder, statusScript)
		opened := openLiveView(t, app, cli, view)

		mark := len(app.Log())
		startView(app, opened)
		live := awaitRunTile(app, view, mark, func(v *protocol.ViewDocument) bool {
			return viewValues(v)["scripts/status.sh"] == `{"runs":1,"state":"green"}`
		})
		if runCommandState(live.View) != "started " || viewSourceStates(live.View)["scripts/status.sh"] != "ok " {
			t.Errorf("after starting one-shot run the view is %q with source %q, want started and ok", runCommandState(live.View), viewSourceStates(live.View)["scripts/status.sh"])
		}
		w.advance(time.Minute)
		if runs := viewRuns(t, folder); runs != 1 {
			t.Fatalf("one-shot run executed %d times, want 1", runs)
		}
	})
}

func viewTilesSince(app *testworld.Peer, path string, mark int) []protocol.DesktopTileContentMessage {
	var tiles []protocol.DesktopTileContentMessage
	for _, raw := range app.Log()[mark:] {
		var tile protocol.DesktopTileContentMessage
		if json.Unmarshal(raw, &tile) == nil && tile.Event == protocol.EventDesktopTileContent && tile.Path == path && tile.View != nil {
			tiles = append(tiles, tile)
		}
	}
	return tiles
}

func TestAViewShowsItsLastValuesAsSoonAsTheUserComesBackToItsDesktop(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		profileID := app.SelectedProfile()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "views_enabled", "true")
		folder := w.Path("main")
		view := filepath.Join(folder, "view.md")
		writeViewFolder(t, folder, map[string]string{"view.md": liveView})
		writeStatusScript(t, folder, statusScript)
		opened := openLiveView(t, app, cli, view)
		mark := len(app.Log())
		startView(app, opened)
		awaitRunTile(app, view, mark, func(v *protocol.ViewDocument) bool {
			return viewValues(v)["scripts/status.sh"] == `{"runs":1,"state":"green"}`
		})

		elsewhere := createDesktop(app, profileID)
		switchDesktop(app, profileID, elsewhere.ID)
		w.advance(time.Minute)
		if runs := viewRuns(t, folder); runs != 1 {
			t.Fatalf("with another desktop shown the view's command ran %d times, want the 1 run from before", runs)
		}

		mark = len(app.Log())
		switchDesktop(app, profileID, opened.DesktopID)
		awaitRunTile(app, view, mark, func(v *protocol.ViewDocument) bool {
			return viewValues(v)["scripts/status.sh"] == `{"runs":2,"state":"green"}`
		})
		for _, tile := range viewTilesSince(app, view, mark) {
			if _, shown := viewValues(tile.View)["scripts/status.sh"]; !shown {
				t.Errorf("back on its desktop the view was sent with no values and source %q, want its last values until the command ran again", viewSourceStates(tile.View)["scripts/status.sh"])
			}
		}
	})
}

func TestAViewsLastValuesOutliveADaemonRestart(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "views_enabled", "true")
		folder := w.Path("main")
		view := filepath.Join(folder, "view.md")
		writeViewFolder(t, folder, map[string]string{"view.md": liveView})
		writeStatusScript(t, folder, statusScript+"[ $(wc -l < runs.log) -lt 2 ] || { echo 'GitHub said no' >&2; exit 3; }\n")
		opened := openLiveView(t, app, cli, view)
		mark := len(app.Log())
		startView(app, opened)
		awaitRunTile(app, view, mark, func(v *protocol.ViewDocument) bool {
			return viewValues(v)["scripts/status.sh"] == `{"runs":1,"state":"green"}`
		})

		w.restart()
		app = w.App()
		failed := awaitRunTile(app, view, 0, func(v *protocol.ViewDocument) bool {
			return strings.HasPrefix(viewSourceStates(v)["scripts/status.sh"], "failed ")
		})
		if got := viewValues(failed.View)["scripts/status.sh"]; got != `{"runs":1,"state":"green"}` {
			t.Errorf("after the restart the view whose command now fails shows %q, want the values of its last good run", got)
		}
		for _, tile := range viewTilesSince(app, view, 0) {
			if _, shown := viewValues(tile.View)["scripts/status.sh"]; !shown {
				t.Errorf("after the restart the view was sent with no values and source %q, want its last values", viewSourceStates(tile.View)["scripts/status.sh"])
			}
		}
	})
}

func TestACommandWhoseLineChangedStillShowsItsLastValuesWhenTheUserComesBackToItsDesktop(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		profileID := app.SelectedProfile()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "views_enabled", "true")
		folder := w.Path("main")
		view := filepath.Join(folder, "view.md")
		writeViewFolder(t, folder, map[string]string{"view.md": liveView})
		writeStatusScript(t, folder, statusScript)
		opened := openLiveView(t, app, cli, view)
		mark := len(app.Log())
		startView(app, opened)
		awaitRunTile(app, view, mark, func(v *protocol.ViewDocument) bool {
			return viewValues(v)["scripts/status.sh"] == `{"runs":1,"state":"green"}`
		})
		changed := func(v *protocol.ViewDocument) bool {
			return runCommandState(v) == `changed was "scripts/status.sh" when you started it`
		}
		mark = len(app.Log())
		writeViewFolder(t, folder, map[string]string{"view.md": strings.Replace(liveView, "scripts/status.sh", "scripts/status.sh --all", 1)})
		w.advance(time.Second)
		awaitRunTile(app, view, mark, changed)

		elsewhere := createDesktop(app, profileID)
		switchDesktop(app, profileID, elsewhere.ID)
		mark = len(app.Log())
		switchDesktop(app, profileID, opened.DesktopID)
		back := awaitRunTile(app, view, mark, changed)
		if got := viewValues(back.View)["scripts/status.sh --all"]; got != `{"runs":1,"state":"green"}` {
			t.Errorf("back on its desktop the view whose command line changed shows %q, want the last values of the line the user started", got)
		}
		if got := viewSourceStates(back.View)["scripts/status.sh --all"]; got != "out_of_date " {
			t.Errorf("back on its desktop the changed command's source is %q, want out_of_date", got)
		}
		if runs := viewRuns(t, folder); runs != 1 {
			t.Errorf("the changed command ran %d times, want only the 1 run the user started", runs)
		}
	})
}

const twoRunsView = `# main

:::data run="scripts/status.sh" every="10s"
:::

:::data run="scripts/other.sh" as="other" every="10s"
:::

:::status state
:::
`

func TestACommandThatStaysShowsItsOwnLastValuesAfterAnotherCommandLeftTheView(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		profileID := app.SelectedProfile()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "views_enabled", "true")
		folder := w.Path("main")
		view := filepath.Join(folder, "view.md")
		writeViewFolder(t, folder, map[string]string{"view.md": twoRunsView})
		writeStatusScript(t, folder, statusScript)
		if err := os.WriteFile(filepath.Join(folder, "scripts", "other.sh"), []byte("#!/bin/sh\necho '{\"name\": \"other\"}'\n"), 0o755); err != nil {
			t.Fatal(err)
		}
		opened := openLiveView(t, app, cli, view)
		mark := len(app.Log())
		startView(app, opened)
		awaitRunTile(app, view, mark, func(v *protocol.ViewDocument) bool {
			values := viewValues(v)
			return values["scripts/status.sh"] == `{"runs":1,"state":"green"}` && values["scripts/other.sh"] == `{"name":"other"}`
		})
		scriptChanged := func(v *protocol.ViewDocument) bool {
			return runCommandState(v) == "changed changed since you started it"
		}
		mark = len(app.Log())
		writeViewFolder(t, folder, map[string]string{"view.md": liveView})
		writeStatusScript(t, folder, statusScript+"echo changed >&2\n")
		w.advance(time.Second)
		awaitRunTile(app, view, mark, scriptChanged)

		elsewhere := createDesktop(app, profileID)
		switchDesktop(app, profileID, elsewhere.ID)
		mark = len(app.Log())
		switchDesktop(app, profileID, opened.DesktopID)
		back := awaitRunTile(app, view, mark, scriptChanged)
		if got := viewValues(back.View)["scripts/status.sh"]; got != `{"runs":1,"state":"green"}` {
			t.Errorf("back on its desktop the command that stayed shows %q, want its own last values", got)
		}
	})
}
