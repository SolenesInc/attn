package daemon_test

import (
	"encoding/json"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
	"github.com/victorarias/attn/internal/viewlang"
)

const boardView = `# Board

:::data file="cards.json" as=cards
:::

:::script file="board.luau"
:::
`

const boardScript = "return function() return ui.text(\"board\") end\n"

func scriptOf(view *protocol.ViewDocument) *protocol.ViewPartScript {
	for _, part := range view.Parts {
		if part.Script != nil {
			return part.Script
		}
	}
	return nil
}

func readViewAt(t *testing.T, cli *client.Client, args command.ViewReadArgs) protocol.ViewReadResult {
	t.Helper()
	var read protocol.ViewReadResult
	if err := cli.RunCommand("view read", "s1", args, &read); err != nil {
		t.Fatalf("view read: %v", err)
	}
	return read
}

func problemTexts(problems []protocol.ViewProblem) string {
	var texts []string
	for _, p := range problems {
		texts = append(texts, p.Text+" "+p.Fix)
	}
	return strings.Join(texts, "\n")
}

func TestATileGetsAViewsScriptOnlyWhileScriptedTilesAreOnAndFollowsItsEdits(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "views_enabled", "true")
		folder := w.Path("board")
		view := filepath.Join(folder, "view.md")
		writeViewFolder(t, folder, map[string]string{"view.md": boardView, "board.luau": boardScript, "cards.json": `[]`})

		if _, err := cli.OpenMarkdown(view, "s1"); err != nil {
			t.Fatalf("open: %v", err)
		}
		off := awaitRunTile(app, view, 0, func(*protocol.ViewDocument) bool { return true })
		reserved := "\"script\" is reserved for programs that draw, which are not available Draw it with the parts a view has, such as \":::list\" or \":::chart\"."
		if got := problemTexts(off.View.Problems); got != reserved {
			t.Errorf("with scripted tiles off the view's problems are %q, want %q", got, reserved)
		}
		if script := scriptOf(off.View); script != nil {
			t.Errorf("with scripted tiles off the tile got the script %+v", script)
		}
		if read := readViewAt(t, cli, command.ViewReadArgs{Path: view}); read.Script != nil || problemTexts(read.Problems) != reserved {
			t.Errorf("with scripted tiles off view read shows script %v and problems %q, want none and %q", read.Script, problemTexts(read.Problems), reserved)
		}

		mark := len(app.Log())
		setSetting(t, app, "scripted_tiles_enabled", "true")
		w.advance(time.Second)
		on := awaitRunTile(app, view, mark, func(v *protocol.ViewDocument) bool { return scriptOf(v) != nil })
		if got := *scriptOf(on.View); got != (protocol.ViewPartScript{File: "board.luau", Source: boardScript}) {
			t.Errorf("with scripted tiles on the script part is %+v, want board.luau and its text", got)
		}
		if len(on.View.Problems) != 0 {
			t.Errorf("with scripted tiles on the view has problems %q", problemTexts(on.View.Problems))
		}
		if read := readViewAt(t, cli, command.ViewReadArgs{Path: view}); protocol.Deref(read.Script) != "board.luau" || len(read.Problems) != 0 {
			t.Errorf("with scripted tiles on view read shows script %q and problems %q, want board.luau and none", protocol.Deref(read.Script), problemTexts(read.Problems))
		}

		edited := "return function() return ui.text(\"edited\") end\n"
		mark = len(app.Log())
		writeViewFolder(t, folder, map[string]string{"board.luau": edited})
		w.advance(time.Second)
		awaitRunTile(app, view, mark, func(v *protocol.ViewDocument) bool {
			return scriptOf(v) != nil && scriptOf(v).Source == edited
		})
	})
}

func TestAKeptViewKeepsItsScriptThroughKeepExportForkAndRestore(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "views_enabled", "true")
		setSetting(t, app, "scripted_tiles_enabled", "true")
		must := func(name string, args, out any) {
			t.Helper()
			if out == nil {
				out = &json.RawMessage{}
			}
			if err := cli.RunCommand(name, "s1", args, out); err != nil {
				t.Fatalf("%s: %v", name, err)
			}
		}
		exportedScript := func(view string) string {
			t.Helper()
			var exported protocol.ViewExportResult
			must("view export", command.ViewExportArgs{View: view}, &exported)
			script, _ := exported.Files["board.luau"].(string)
			return script
		}
		keptRuns := func(view string) {
			t.Helper()
			if read := readViewAt(t, cli, command.ViewReadArgs{View: view}); protocol.Deref(read.Script) != "board.luau" || len(read.Problems) != 0 {
				t.Errorf("view read %s shows script %q and problems %q, want board.luau and none", view, protocol.Deref(read.Script), problemTexts(read.Problems))
			}
		}

		source := w.Path("board-src")
		writeViewFolder(t, source, map[string]string{"view.md": boardView, "board.luau": boardScript, "cards.json": `[]`})
		must("view keep", command.ViewKeepArgs{Path: source, Name: "board"}, nil)
		keptRuns("board")
		if got := exportedScript("board"); got != boardScript {
			t.Errorf("the export of the kept view holds board.luau %q, want %q", got, boardScript)
		}

		must("view fork", command.ViewForkArgs{View: "board", Name: "board-copy"}, nil)
		keptRuns("board-copy")
		if got := exportedScript("board-copy"); got != boardScript {
			t.Errorf("the fork holds board.luau %q, want %q", got, boardScript)
		}

		var exported protocol.ViewExportResult
		must("view export", command.ViewExportArgs{View: "board"}, &exported)
		edit := w.Path("board-edit")
		files := map[string]string{}
		for name, text := range exported.Files {
			files[name], _ = text.(string)
		}
		files["board.luau"] = "return function() return ui.text(\"v2\") end\n"
		writeViewFolder(t, edit, files)
		must("view edit", command.ViewEditArgs{View: "board", From: edit, Note: "v2"}, nil)
		if got := exportedScript("board"); got != files["board.luau"] {
			t.Fatalf("after the edit board.luau is %q, want %q", got, files["board.luau"])
		}

		must("view restore", command.ViewRestoreArgs{View: "board"}, nil)
		keptRuns("board")
		if got := exportedScript("board"); got != boardScript {
			t.Errorf("after the restore board.luau is %q, want the first version's %q", got, boardScript)
		}
	})
}

func reportScript(w *world, app *testworld.Peer, tile protocol.DesktopTileContentMessage, runs bool, problem string, line int) {
	app.T.Helper()
	report := protocol.ViewScriptReportMessage{Cmd: protocol.CmdViewScriptReport, DesktopID: tile.DesktopID, TileID: tile.TileID, Runs: runs}
	if problem != "" {
		report.Problem, report.Line = protocol.Ptr(problem), protocol.Ptr(line)
	}
	app.Send(report)
	w.settle()
}

func TestViewReadSaysWhetherAnAppRunsTheScriptAndListsItsProblemUntilItRunsAgainOrItsAppLeaves(t *testing.T) {
	inProcess(t, needsBubble)
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "views_enabled", "true")
		setSetting(t, app, "scripted_tiles_enabled", "true")
		folder := w.Path("board")
		view := filepath.Join(folder, "view.md")
		writeViewFolder(t, folder, map[string]string{"view.md": boardView, "board.luau": boardScript, "cards.json": `[]`})
		if _, err := cli.OpenMarkdown(view, "s1"); err != nil {
			t.Fatalf("open: %v", err)
		}
		tile := awaitRunTile(app, view, 0, func(v *protocol.ViewDocument) bool { return scriptOf(v) != nil })
		failed := "runtime error: board.luau:3: attempt to index nil with 'q'"
		want := []protocol.ViewProblem{{Line: 3, Text: failed, Fix: "Fix board.luau and save it: the tile runs the new script at once, and this problem goes when it runs."}}
		read := func(when string, runs bool, problems []protocol.ViewProblem) {
			t.Helper()
			got := readViewAt(t, cli, command.ViewReadArgs{Path: view})
			if protocol.Deref(got.ScriptRuns) != runs || len(got.Problems)+len(problems) > 0 && !reflect.DeepEqual(got.Problems, problems) {
				t.Fatalf("%s view read says the script runs %v with problems %+v, want %v with %+v", when, protocol.Deref(got.ScriptRuns), got.Problems, runs, problems)
			}
		}

		read("before the app started the script", false, nil)
		reportScript(w, app, tile, true, "", 0)
		read("once the app runs the script", true, nil)
		reportScript(w, app, tile, true, failed, 3)
		read("after the script failed", true, want)
		reportScript(w, app, tile, true, "", 0)
		read("after the script runs again", true, nil)
		reportScript(w, app, tile, false, "", 0)
		read("after the tile closed", false, nil)

		reportScript(w, app, tile, true, failed, 3)
		app.Close()
		w.settle()
		read("after the app that reported left", false, nil)
	})
}

func TestTwoProfilesShowingOneViewEachHearOnlyTheScriptReportsOfTheirOwnTile(t *testing.T) {
	inProcess(t, needsBubble)
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "views_enabled", "true")
		setSetting(t, app, "scripted_tiles_enabled", "true")
		folder := w.Path("board")
		view := filepath.Join(folder, "view.md")
		writeViewFolder(t, folder, map[string]string{"view.md": boardView, "board.luau": boardScript, "cards.json": `[]`})
		if _, err := cli.OpenMarkdown(view, "s1"); err != nil {
			t.Fatalf("open: %v", err)
		}
		first := awaitRunTile(app, view, 0, func(v *protocol.ViewDocument) bool { return scriptOf(v) != nil })
		failed := "runtime error: board.luau:3: attempt to index nil with 'q'"
		reportScript(w, app, first, true, failed, 3)

		other := createProfile(app, "Other")
		if err := w.InjectSession("s-other", "s-other", w.Path("other-work"), "claude", other.ID); err != nil {
			t.Fatalf("inject other session: %v", err)
		}
		selectProfile(app, other.ID)
		mark := len(app.Log())
		if _, err := cli.OpenMarkdown(view, "s-other"); err != nil {
			t.Fatalf("open in the other profile: %v", err)
		}
		second := awaitRunTile(app, view, mark, func(v *protocol.ViewDocument) bool { return scriptOf(v) != nil })
		if second.TileID != first.TileID || second.DesktopID == first.DesktopID {
			t.Fatalf("the profiles show the view at %s/%s and %s/%s, want one tile id on two desktops", first.DesktopID, first.TileID, second.DesktopID, second.TileID)
		}
		reportScript(w, app, first, true, failed, 3)
		reportScript(w, app, second, true, "", 0)
		read := func(when, session string, runs bool, problems int) {
			t.Helper()
			var got protocol.ViewReadResult
			if err := cli.RunCommand("view read", protocol.SessionID(session), command.ViewReadArgs{Path: view}, &got); err != nil {
				t.Fatalf("view read as %s: %v", session, err)
			}
			if protocol.Deref(got.ScriptRuns) != runs || len(got.Problems) != problems {
				t.Errorf("%s, view read as %s says the script runs %v with problems %q, want %v with %d", when, session, protocol.Deref(got.ScriptRuns), problemTexts(got.Problems), runs, problems)
			}
		}
		read("with both tiles running", "s1", true, 1)
		read("with both tiles running", "s-other", true, 0)

		reportScript(w, app, first, false, "", 0)
		read("once the first profile's tile stopped", "s1", false, 0)
		read("once the first profile's tile stopped", "s-other", true, 0)
	})
}

func TestAScriptsAnswerIsReadAndSentAsAQuestionsAnswerIs(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "views_enabled", "true")
		setSetting(t, app, "scripted_tiles_enabled", "true")
		folder := w.Path("board")
		view := filepath.Join(folder, "view.md")
		writeViewFolder(t, folder, map[string]string{"view.md": boardView, "board.luau": boardScript, "cards.json": `[]`})
		if _, err := cli.OpenMarkdown(view, "s1"); err != nil {
			t.Fatalf("open: %v", err)
		}
		shown := awaitRunTile(app, view, 0, func(v *protocol.ViewDocument) bool { return scriptOf(v) != nil })
		tile := viewTileOf{desktop: shown.DesktopID, tile: shown.TileID}
		answerView(t, app, tile, protocol.ViewAnswer{Part: protocol.Ptr("move"), Text: protocol.Ptr(`{"card":"c-1","column":2}`)})
		answerView(t, app, tile, protocol.ViewAnswer{Part: protocol.Ptr("best"), Text: protocol.Ptr(`655`)})
		want := map[string]any{"move": map[string]any{"card": "c-1", "column": float64(2)}, "best": float64(655)}

		if got := map[string]any(readViewAt(t, cli, command.ViewReadArgs{Path: view}).Answers); !reflect.DeepEqual(got, want) {
			t.Errorf("view read holds the answers %#v, want %#v", got, want)
		}
		sent := sendView(t, app, tile)
		if got := readResponses(t, sent.Responses)["answers"]; !reflect.DeepEqual(got, want) {
			t.Errorf("the responses file holds the answers %#v, want %#v", got, want)
		}
	})
}

func TestViewReadNamesEachWayAScriptPartGoesWrong(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "views_enabled", "true")
		setSetting(t, app, "scripted_tiles_enabled", "true")
		oversized := strings.Repeat("-", viewlang.MaxScriptBytes+1)
		for _, tc := range []struct {
			name, view, want string
		}{
			{"a second script", ":::script file=\"board.luau\"\n:::\n\n:::script file=\"board.luau\"\n:::\n", "the view already runs the script of line 1, and a view runs one"},
			{"a drawing part beside the script", "# Board\n\nDrag a card.\n\n:::script file=\"board.luau\"\n:::\n\n:::facts\nLead | Ana\n:::\n", "prose draws beside the script of line 5, and a view with a script draws nothing else Begin the view with one \"# Title\" line at most, and draw the rest from the script.\n\":::facts\" draws beside the script of line 5"},
			{"a missing file", ":::script file=\"gone.luau\"\n:::\n", "\"gone.luau\" is not in the view's folder"},
			{"an oversized file", ":::script file=\"big.luau\"\n:::\n", "\"big.luau\" holds more than the 262144 bytes a tile script may hold"},
			{"a file that is not Luau", ":::script file=\"board.lua\"\n:::\n", "file=\"board.lua\" is not a Luau file"},
		} {
			folder := w.Path(strings.ReplaceAll(tc.name, " ", "-"))
			writeViewFolder(t, folder, map[string]string{"view.md": tc.view, "board.luau": boardScript, "big.luau": oversized})
			read := readViewAt(t, cli, command.ViewReadArgs{Path: filepath.Join(folder, "view.md")})
			if got := problemTexts(read.Problems); !strings.Contains(got, tc.want) {
				t.Errorf("%s: view read's problems are %q, want %q", tc.name, got, tc.want)
			}
		}
	})
}
