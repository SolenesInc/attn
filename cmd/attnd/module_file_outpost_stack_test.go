package main_test

import (
	"encoding/json"
	"net/http"
	"os"
	"path/filepath"
	"reflect"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const tablesManifest = `name  = "tables"
title = "Tables"

[screen.grid]
surface = "shown"
place   = "tile"
opens   = ["csv"]

[data.shown]

[program.reader]
run  = ["./reader"]
when = "always"

[command.rows]
effect  = "read"
allow   = ["person", "agent"]
program = "reader"
result  = "string"
`

// reader answers with the last line of the file that the calling tile shows.
const tablesReader = `#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s\n' "$line" | sed 's/.*"run":"\([^"]*\)".*/\1/')
  path=$(printf '%s\n' "$line" | sed 's/.*"path":"\([^"]*\)".*/\1/')
  case "$line" in *'"machine"'*) path=/dev/null ;; esac
  printf '{"run":"%s","outcome":"ok","result":"last row %s"}\n' "$id" "$(tail -n 1 "$path")"
done
`

type dockedTile struct {
	Kind     string       `json:"tile_kind"`
	Params   string       `json:"tile_params"`
	Children []dockedTile `json:"children"`
}

func (n dockedTile) tiles() []dockedTile {
	var found []dockedTile
	if n.Kind != "" {
		found = append(found, n)
	}
	for _, child := range n.Children {
		found = append(found, child.tiles()...)
	}
	return found
}

func TestAModuleScreenShowsAnOutpostsFileFromThereAndItsProgramReadsACopy(t *testing.T) {
	t.Parallel()
	o := newOutpostTools(t, fakeagent.Claude)
	folder := filepath.Join(t.TempDir(), "tables")
	person := func(args ...string) {
		t.Helper()
		if ran := o.home.Run(testworld.Invocation{Args: args}); ran.Code != 0 {
			t.Fatalf("attn %q exited %d: %s", args, ran.Code, ran.Stderr)
		}
	}
	for _, enabled := range []string{"modules_enabled", "tile_calls_enabled", "surfaces_enabled"} {
		person("settings", "set", enabled, "true")
	}
	writeFileAt(t, filepath.Join(folder, "module.toml"), tablesManifest)
	writeFileAt(t, filepath.Join(folder, "reader"), tablesReader)
	if err := os.Chmod(filepath.Join(folder, "reader"), 0o755); err != nil {
		t.Fatal(err)
	}
	person("module", "push", folder)
	person("module", "start", "tables")

	shop := o.outpost.Path("shop")
	started, desktop, _ := o.home.RequestSpawn(o.pair.App, fakeagent.Claude, shop, func(m *protocol.SpawnSessionMessage) { m.Host = &o.pair.Host })
	terminal := o.pair.App.Terminal(string(started.ID))
	tools := claudeToolEndpoint(t, o.outpost.LaunchedCarrying(terminal))
	cities := filepath.Join(shop, "cities.csv")
	writeFileAt(t, cities, "name\nOslo\n")
	attnOpen := func(name string) {
		t.Helper()
		if ran := o.outpost.Run(testworld.Invocation{Terminal: terminal, Dir: shop, Args: []string{"open", name}}); ran.Code != 0 {
			t.Fatalf("attn open %s on the outpost exited %d: %s", name, ran.Code, ran.Stderr)
		}
	}
	tiles := func(kind string) []string {
		t.Helper()
		shown := o.home.App().Initial.Desktops
		at := slices.IndexFunc(shown, func(d protocol.Desktop) bool { return d.ID == desktop })
		var tree dockedTile
		if err := json.Unmarshal([]byte(shown[at].TreeJson), &tree); err != nil {
			t.Fatal(err)
		}
		var params []string
		for _, tile := range tree.tiles() {
			if tile.Kind == kind {
				params = append(params, tile.Params)
			}
		}
		return params
	}

	opened := testworld.OpenFile(o.home.TrustedApp(), testworld.PathOn(o.pair.Host, cities))
	if !opened.Success || opened.File.Place == nil {
		t.Fatalf("the link's file opened as %+v (%s)", opened.File, protocol.Deref(opened.Error))
	}
	subject := map[string]any{"path": opened.File.Place.Path, "machine": protocol.Deref(opened.File.Place.Host)}
	params, err := json.Marshal(map[string]any{"module": "tables", "screen": "grid", "subject": subject})
	if err != nil {
		t.Fatal(err)
	}
	request := uuid.NewString()
	docked := testworld.Request(o.pair.App, protocol.DesktopDockTileMessage{
		Cmd: protocol.CmdDesktopDockTile, RequestID: request, DesktopID: desktop, Edge: protocol.LayoutDockEdgeRight,
		TileID: "tile-by-link", TileKind: "module", TileParams: protocol.Ptr(string(params)),
	}, protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool { return r.RequestID == request })
	if !docked.Success {
		t.Fatalf("docking the link's tile: %s", protocol.Deref(docked.Error))
	}
	requireSubjects := func(when string, want ...map[string]any) {
		t.Helper()
		var subjects []map[string]any
		for _, shown := range tiles("module") {
			var tile struct{ Subject map[string]any }
			if err := json.Unmarshal([]byte(shown), &tile); err != nil {
				t.Fatal(err)
			}
			subjects = append(subjects, tile.Subject)
		}
		slices.SortFunc(subjects, func(a, b map[string]any) int { return strings.Compare(a["path"].(string), b["path"].(string)) })
		if !reflect.DeepEqual(subjects, want) {
			t.Fatalf("%s, the module's tiles show %v, want %v", when, subjects, want)
		}
	}
	of := func(path string) map[string]any { return map[string]any{"path": path, "machine": o.pair.Host} }

	requireSubjects("by link", of(cities))
	attnOpen("cities.csv")
	requireSubjects("by attn open of the link's file", of(cities))
	writeFileAt(t, filepath.Join(shop, "villages.csv"), "name\nReine\n")
	attnOpen("villages.csv")
	requireSubjects("after attn open of another file", of(cities), of(filepath.Join(shop, "villages.csv")))
	for _, name := range []string{"cities.csv", "villages.csv"} {
		if found := filesNamed(t, o.home, name); found != 0 {
			t.Errorf("%s was copied to the home %d times, want none", name, found)
		}
	}

	rows := func(when, want string) {
		t.Helper()
		status, reply := tools.post(t, "attn_record", map[string]any{"script": `return tile_call({tile: "tile-by-link", method: "rows"})`})
		if status != http.StatusOK || !strings.Contains(string(reply), want) {
			t.Fatalf("%s, the program of the tile answered %d %s, want %s", when, status, reply, want)
		}
	}
	rows("called for a file on the outpost", "last row Oslo")
	rows("called again", "last row Oslo")
	if found := filesNamed(t, o.home, "cities.csv"); found != 1 {
		t.Errorf("two calls for one file copied it to the home %d times, want once", found)
	}
	writeFileAt(t, cities, "name\nOslo\nTromsø\n")
	rows("after the file changed", "last row Tromsø")
	if err := os.Remove(cities); err != nil {
		t.Fatal(err)
	}
	rows("after the file was deleted", "attn could not copy "+cities)
	requireSubjects("after the program's calls", of(cities), of(filepath.Join(shop, "villages.csv")))
}
