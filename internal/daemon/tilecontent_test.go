package daemon

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
)

func TestOpenMarkdownReusesATileAlreadyShowingTheFile(t *testing.T) {
	d, desktop := setupAgentDesktop(t)
	file := filepath.Join(t.TempDir(), "legacy.md")
	if err := os.WriteFile(file, []byte("# Legacy"), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, err := d.store.EditDesktopArrangement(desktop.ID, func(desktop profiles.Desktop) (profiles.Desktop, error) {
		return dockTileOnDesktop(desktop, desktopTileDock{tileID: "tile-markdown", tileKind: string(layouttree.TileKindMarkdown), params: file, edge: protocol.LayoutDockEdgeRight})
	}); err != nil {
		t.Fatalf("dock the existing tile: %v", err)
	}

	gotDesktop, gotTile, _, err := d.openMarkdownTile("", file, "session-1", true)
	if err != nil {
		t.Fatalf("openMarkdownTile: %v", err)
	}
	if gotDesktop != desktop.ID || gotTile != "tile-markdown" {
		t.Fatalf("open = (%q, %q), want the existing tile reused on %q", gotDesktop, gotTile, desktop.ID)
	}
	if leaves := layouttree.TileLeaves(desktopTree(t, d, desktop.ID)); len(leaves) != 1 {
		t.Fatalf("tile leaves = %+v, want the existing tile only (no hashed duplicate)", leaves)
	}
	if tile := desktopTile(t, d, desktop.ID, "tile-markdown"); tile.TileSessionID != "session-1" {
		t.Fatalf("existing tile binding = %q, want session-1", tile.TileSessionID)
	}
}
