package daemon_test

import (
	"encoding/json"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const tablesManifest = `name  = "tables"
title = "Tables"

[screen.grid]
script = "tables.luau"
place  = "tile"
opens  = ["csv"]

[screen.chart]
script = "tables.luau"
place  = "tile"
opens  = ["csv"]
`

// openedTile is the tile that attn open of path from s1 puts on the desktop, and false when it goes to one already there.
func openedTile(t *testing.T, w *world, cli *client.Client, path string) (layoutNode, bool) {
	t.Helper()
	before := desktopTree(t, currentDesktop(t, w)).tiles()
	var opened protocol.OpenResult
	if err := cli.RunCommand("open", "s1", command.OpenArgs{Path: path}, &opened); err != nil {
		t.Fatalf("open %s: %v", path, err)
	}
	for id, tile := range desktopTree(t, currentDesktop(t, w)).tiles() {
		if _, had := before[id]; !had {
			return tile, true
		}
	}
	return layoutNode{}, false
}

func writeWords(t *testing.T, path string) string {
	t.Helper()
	if err := os.WriteFile(path, []byte("city,people\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	return path
}

func assertTile(t *testing.T, w *world, cli *client.Client, path, kind string, params map[string]any) {
	t.Helper()
	tile, docked := openedTile(t, w, cli, path)
	if !docked {
		t.Fatalf("open %s docked no tile, want a %s tile", path, kind)
	}
	var shown map[string]any
	if err := json.Unmarshal([]byte(tile.TileParams), &shown); err != nil || tile.TileKind != kind || !reflect.DeepEqual(shown, params) {
		t.Fatalf("open %s docked %s %s, want %s %v", path, tile.TileKind, tile.TileParams, kind, params)
	}
	if again, docked := openedTile(t, w, cli, path); docked {
		t.Fatalf("open %s again docked %s %s, want its own tile shown", path, again.TileKind, again.TileParams)
	}
}

func TestModulesOpenTheFileTypesTheirScreensDeclare(t *testing.T) {
	requireModuleChecker(t)
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	path := writeWords(t, filepath.Join(t.TempDir(), "cities.csv"))
	setSetting(t, app, "tile_calls_enabled", "true")
	folder := newModuleFolder(t, cli, "tables")
	mark := len(app.Log())
	writeModuleFiles(t, folder, map[string]string{"module.toml": tablesManifest})
	runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "tables"})
	testworld.AwaitSince(app, mark, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
		return m.Settings["file_openers.effective"] == `{"csv":{"opener":"tables/chart","default":"tables/chart","options":["tables/chart","tables/grid","notebook"]}}`
	})
	screen := func(name string) map[string]any {
		return map[string]any{"module": "tables", "screen": name, "subject": map[string]any{"path": path}}
	}

	assertTile(t, w, cli, path, "module", screen("chart"))
	setSetting(t, app, "file_openers", `{"csv":"tables/grid"}`)
	assertTile(t, w, cli, path, "module", screen("grid"))
	setSetting(t, app, "file_openers", "")
	if tile, docked := openedTile(t, w, cli, path); docked {
		t.Fatalf("back on the default, open docked %s %s, want the chart that shows the file", tile.TileKind, tile.TileParams)
	}
	setSetting(t, app, "file_openers", `{"csv":"gone/screen"}`)
	if tile, docked := openedTile(t, w, cli, path); docked {
		t.Fatalf("with the chosen screen gone, open docked %s %s, want the default", tile.TileKind, tile.TileParams)
	}

	writeModuleFiles(t, folder, map[string]string{"module.toml": strings.ReplaceAll(tablesManifest, `["csv"]`, `[".CSV"]`)})
	if code, message := refusedModule(t, cli, "module apply", command.ModuleApplyArgs{Module: "tables"}); code != "bad_manifest" || !strings.Contains(message, "screen.grid: opens") {
		t.Errorf("opens = [\".CSV\"] was refused with %s %q, want bad_manifest naming the screen", code, message)
	}
	writeModuleFiles(t, folder, map[string]string{"module.toml": strings.Replace(tablesManifest, `"tile"`, `"chat"`, 1)})
	if code, message := refusedModule(t, cli, "module apply", command.ModuleApplyArgs{Module: "tables"}); code != "bad_manifest" || !strings.Contains(message, "opens is only for a tile or sidebar screen") {
		t.Errorf("opens on a chat screen was refused with %s %q, want bad_manifest saying where opens goes", code, message)
	}
}

func TestOneListDecidesWhichFilesOpen(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	seed := plantDelegationSeed(t, cli, "s1", "Tables")
	folder := t.TempDir()
	script := writeWords(t, filepath.Join(folder, "setup.sh"))
	setSetting(t, app, "tile_calls_enabled", "true")
	linkRefused := func(name string) bool { return !seedFilesTarget(app, seed, name, "link").Success }
	links := map[string]bool{"plan.md": false, "plan.pdf": false, "setup.sh": true, "setup.exe": true, "linked.pdf": true}
	seedFolder := filepath.Join(fsNotebookRoot(t, w), "seeds", seed)
	if err := os.MkdirAll(seedFolder, 0o755); err != nil {
		t.Fatal(err)
	}
	for name := range links {
		if name != "linked.pdf" {
			writeWords(t, filepath.Join(seedFolder, name))
		}
	}
	if err := os.Symlink(filepath.Join(seedFolder, "plan.pdf"), filepath.Join(seedFolder, "linked.pdf")); err != nil {
		t.Fatal(err)
	}

	for name, refused := range links {
		if got := linkRefused(name); got != refused {
			t.Errorf("a link to a seed's %s is refused %t, want %t", name, got, refused)
		}
	}
	for _, refused := range []string{`["csv"]`, `{"CSV":"notebook"}`, `{"exe":"system"}`, `{"exe":"notebook"}`, `{"csv":"browser"}`, `{"csv":"grid"}`} {
		if result := trySetSetting(app, "file_openers", refused); protocol.Deref(result.Success) {
			t.Errorf("file_openers took %s", refused)
		}
	}

	setSetting(t, app, "file_openers", `{"sh":"notebook"}`)
	if linkRefused("setup.sh") {
		t.Error("a link to a seed's setup.sh is refused while the Editor opens .sh files")
	}
	assertTile(t, w, cli, script, "notebook", map[string]any{"root": folder, "path": "setup.sh"})
	setSetting(t, app, "tile_calls_enabled", "false")
	if !linkRefused("setup.sh") {
		t.Error("a link to a seed's setup.sh opens with tile_calls_enabled off")
	}
	if tile, docked := openedTile(t, w, cli, script); !docked || tile.TileKind != "markdown" {
		t.Errorf("with tile_calls_enabled off, open docked %q, want a markdown tile", tile.TileKind)
	}
}
