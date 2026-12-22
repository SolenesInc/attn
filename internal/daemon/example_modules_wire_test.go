package daemon_test

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
)

func calledTile[T any](t *testing.T, cli *client.Client, session protocol.SessionID, tile, method string, args any) T {
	t.Helper()
	encoded, err := json.Marshal(args)
	if err != nil {
		t.Fatal(err)
	}
	var out T
	if err := cli.RunCommand("tile call", session, command.TileCallArgs{Tile: tile, Method: method, Args: encoded}, &out); err != nil {
		t.Fatalf("tile call %s %s %s: %v", tile, method, encoded, err)
	}
	return out
}

func TestModulesInExamplesBrowseFilesAndShowATableThroughTheirTiles(t *testing.T) {
	requireModuleChecker(t)
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	for _, key := range []string{"modules_enabled", "tile_calls_enabled"} {
		setSetting(t, app, key, "true")
	}
	person := cli.WithGardenProfile(app.SelectedProfile(), "")
	examples, err := filepath.Abs(filepath.Join("..", "..", "examples", "modules"))
	if err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{"files", "table"} {
		asPerson[protocol.ModulePushResult](t, person, "module push", command.ModulePushArgs{Folder: filepath.Join(examples, name)})
		asPerson[protocol.ModuleProgramsResult](t, person, "module start", command.ModuleStartArgs{Module: name})
	}
	folder, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(filepath.Join(folder, "maps"), 0o755); err != nil {
		t.Fatal(err)
	}
	cities := filepath.Join(folder, "städer 東京.csv")
	words := "city,note\n\"Lund, Skåne\",\"old\nand \"\"small\"\"\"\nOslo,big"
	if err := os.WriteFile(cities, []byte(words), 0o644); err != nil {
		t.Fatal(err)
	}
	desktop, _ := placedPane(t, w, "s1")
	dockTile(t, app, desktop, "tile-browser", "module", `{"module":"files","screen":"browser"}`)

	type listing struct {
		Version, Parent string
		Entries         []struct {
			Name, Path string
			Folder     bool
			Size       int
		}
	}
	shown := calledTile[listing](t, person, "", "tile-browser", "look", map[string]any{"folder": folder})
	if len(shown.Entries) != 2 || !shown.Entries[0].Folder || shown.Entries[1].Path != cities || shown.Entries[1].Size != len(words) || shown.Parent != filepath.Dir(folder) {
		t.Fatalf("the browser shows %+v, want maps, then the table with its size", shown)
	}
	if again := calledTile[listing](t, person, "", "tile-browser", "look", map[string]any{"version": shown.Version}); again.Version != shown.Version || again.Entries != nil {
		t.Errorf("a look at an unchanged folder answered %+v, want its version alone", again)
	}

	var unread any
	relative := command.TileCallArgs{Tile: "tile-browser", Method: "look", Args: json.RawMessage(`{"folder":"~/maps"}`)}
	if _, message := docRefusal(person.RunCommand("tile call", "", relative, &unread)); !strings.Contains(message, "whole path") {
		t.Errorf("a look at ~/maps was refused with %q, want to be asked for its whole path", message)
	}
	if run := runModule[map[string]any](t, cli, "module run", command.ModuleRunArgs{Module: "files", Command: "selected"}); run["outcome"] != "refused" {
		t.Errorf("selected without a tile answered %v, want it refused", run)
	}

	selected := command.TileCallArgs{Tile: "tile-browser", Method: "selected"}
	if _, message := refusedModule(t, cli, "tile call", selected); !strings.Contains(message, "Nothing is selected.") {
		t.Errorf("before a selection, selected was refused with %q", message)
	}
	heard := (&filesWorld{world: w}).wait(t, cli, command.TileWaitArgs{Tile: "tile-browser", Event: "selected"})
	calledTile[map[string]any](t, person, "", "tile-browser", "select", map[string]any{"path": cities})
	encoded, _ := json.Marshal(map[string]string{"path": cities})
	wantHeard(t, "a waiting agent", heard, string(encoded))
	type file struct {
		Path string
		Size int
	}
	if got := calledTile[file](t, cli, "s1", "tile-browser", "selected", map[string]any{}); got != (file{cities, len(words)}) {
		t.Errorf("the selected file is %+v, want %s of %d bytes", got, cities, len(words))
	}
	restartFiles := func() {
		asPerson[protocol.ModuleProgramsResult](t, person, "module stop", command.ModuleStopArgs{Module: "files"})
		asPerson[protocol.ModuleProgramsResult](t, person, "module start", command.ModuleStartArgs{Module: "files"})
	}
	restartFiles()
	if again := calledTile[listing](t, person, "", "tile-browser", "look", map[string]any{}); again.Version != shown.Version {
		t.Errorf("a look as the program starts again shows %+v, want the folder the tile showed", again)
	}
	restartFiles()
	if got := calledTile[file](t, cli, "s1", "tile-browser", "selected", map[string]any{}); got.Path != cities {
		t.Errorf("as the program starts again, the selected file is %+v, want %s", got, cities)
	}

	assertTile(t, w, cli, cities, "module", map[string]any{"module": "table", "screen": "viewer", "subject": map[string]any{"path": cities}})
	viewer := ""
	for id, tile := range listedTiles(t, cli) {
		if tile.Title == "table/viewer städer 東京.csv" {
			viewer = id
		}
	}
	if viewer == "" {
		t.Fatalf("tile ls names no viewer by its file: %+v", listedTiles(t, cli))
	}
	type table struct {
		Version string
		Count   int
		Columns int
		Header  []string
		Rows    [][]string
	}
	page := calledTile[table](t, person, "", viewer, "rows", map[string]any{"first": 1, "last": 200})
	if got := jsonOf(t, page.Rows); page.Count != 2 || strings.Join(page.Header, "|") != "city|note" || got != `[["Lund, Skåne","old↵and \"small\""],["Oslo","big"]]` {
		t.Errorf("the viewer reads %d rows under %v: %s", page.Count, page.Header, got)
	}
	if notes := calledTile[table](t, person, "", viewer, "rows", map[string]any{"first": 2, "last": 2, "left": 2, "right": 9}); notes.Columns != 2 || jsonOf(t, notes.Header)+jsonOf(t, notes.Rows) != `["note"][["big"]]` {
		t.Errorf("the second row from the second column on is %+v, want its note alone", notes)
	}
	if again := calledTile[table](t, person, "", viewer, "rows", map[string]any{"first": 1, "last": 0, "version": page.Version}); again.Version != page.Version || again.Header != nil {
		t.Errorf("an unchanged table answered %+v, want its version alone", again)
	}

	if err := os.Remove(cities); err != nil {
		t.Fatal(err)
	}
	for tile, method := range map[string]string{"tile-browser": "selected", viewer: "rows"} {
		args := map[string]string{"selected": "{}", "rows": `{"first":1,"last":1}`}[method]
		var out any
		err := person.RunCommand("tile call", "", command.TileCallArgs{Tile: tile, Method: method, Args: json.RawMessage(args)}, &out)
		if _, message := docRefusal(err); !strings.Contains(message, "städer 東京.csv is gone.") {
			t.Errorf("%s of a removed file answered %v, %q, want that it is gone", method, out, message)
		}
	}
}
