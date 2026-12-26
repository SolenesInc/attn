package main_test

import (
	"encoding/json"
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
`

const tablesData = "\n[data.shown]\n"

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

func TestAModuleScreenWithRemoteFilesShowsAnOutpostsFileFromThere(t *testing.T) {
	t.Parallel()
	o := newOutpostTools(t, fakeagent.Claude)
	folder := filepath.Join(t.TempDir(), "tables")
	person := func(args ...string) {
		t.Helper()
		if ran := o.home.Run(testworld.Invocation{Args: args}); ran.Code != 0 {
			t.Fatalf("attn %q exited %d: %s", args, ran.Code, ran.Stderr)
		}
	}
	push := func(manifest string) {
		t.Helper()
		writeFileAt(t, filepath.Join(folder, "module.toml"), manifest)
		person("module", "push", folder)
	}
	for _, enabled := range []string{"modules_enabled", "tile_calls_enabled", "surfaces_enabled"} {
		person("settings", "set", enabled, "true")
	}
	push(tablesManifest + tablesData)

	shop := o.outpost.Path("shop")
	started, desktop, _ := o.home.RequestSpawn(o.pair.App, fakeagent.Claude, shop, func(m *protocol.SpawnSessionMessage) { m.Host = &o.pair.Host })
	terminal := o.pair.App.Terminal(string(started.ID))
	o.outpost.LaunchedCarrying(terminal)
	cities, towns := filepath.Join(shop, "cities.csv"), filepath.Join(shop, "towns.csv")
	for _, path := range []string{cities, towns} {
		writeFileAt(t, path, "name,people\n")
	}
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

	attnOpen("towns.csv")
	if shown := tiles("module"); len(shown) != 0 {
		t.Fatalf("without remote_files, attn open docked %v, want the file opened as before", shown)
	}
	if copied := broughtTo(t, o.home.TrustedApp(), testworld.PathOn(o.pair.Host, towns), nil); filesNamed(t, o.home, "towns.csv") != 1 {
		t.Fatalf("without remote_files, the file was not brought to the home (%s)", copied)
	}

	push(tablesManifest + "remote_files = true\n" + tablesData)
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
	writeFileAt(t, filepath.Join(shop, "villages.csv"), "name,people\n")
	attnOpen("villages.csv")
	requireSubjects("after attn open of another file", of(cities), of(filepath.Join(shop, "villages.csv")))
	for _, name := range []string{"cities.csv", "villages.csv"} {
		if found := filesNamed(t, o.home, name); found != 0 {
			t.Errorf("%s was copied to the home %d times, want none", name, found)
		}
	}
}
