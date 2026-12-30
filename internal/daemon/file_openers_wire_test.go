package daemon_test

import (
	"encoding/json"
	"os"
	"path/filepath"
	"reflect"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
)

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

func TestAFileOpensInTheTileThatFileOpenersNames(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	folder := t.TempDir()
	script := writeWords(t, filepath.Join(folder, "setup.sh"))
	setSetting(t, app, "modules_enabled", "true")
	for _, refused := range []string{`["csv"]`, `{"CSV":"notebook"}`, `{"exe":"system"}`, `{"exe":"notebook"}`, `{"csv":"browser"}`, `{"csv":"grid"}`} {
		if result := trySetSetting(app, "file_openers", refused); protocol.Deref(result.Success) {
			t.Errorf("file_openers took %s", refused)
		}
	}

	setSetting(t, app, "file_openers", `{"sh":"notebook"}`)
	assertTile(t, w, cli, script, "notebook", map[string]any{"root": folder, "path": "setup.sh"})
	setSetting(t, app, "modules_enabled", "false")
	if tile, docked := openedTile(t, w, cli, script); !docked || tile.TileKind != "markdown" {
		t.Errorf("with modules_enabled off, open docked %q, want a markdown tile", tile.TileKind)
	}
}
