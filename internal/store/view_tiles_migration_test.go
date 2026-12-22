package store

import (
	"path/filepath"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
)

const settingBeforeViewsLeft = 1797979570576162 - 1

func TestDesktopsSavedWithViewTilesOpenWithoutThem(t *testing.T) {
	path := filepath.Join(t.TempDir(), "attn.db")
	old, err := newStoreAtVersion(path, settingBeforeViewsLeft)
	if err != nil {
		t.Fatal(err)
	}
	work, first := mustCreateProfile(t, old, "work")
	_, second, err := old.CreateDesktop(work.ID, "Only a view", 0, false)
	if err != nil {
		t.Fatal(err)
	}
	const attn = `{"type":"tile","tile_id":"tile-view-attn","tile_kind":"markdown","tile_params":"{\"view\":\"attn\"}"}`
	const sessions = `{"type":"tile","tile_id":"tile-view-sessions","tile_kind":"markdown","tile_params":"{\"view\":\"sessions\"}"}`
	const pullRequests = `{"type":"tile","tile_id":"tile-view-pull-requests","tile_kind":"markdown","tile_params":"{\"view\":\"pull-requests\"}"}`
	const glance = `{"type":"tile","tile_id":"tile-view-glance","tile_kind":"markdown","tile_params":"{\"view\":\"glance\"}"}`
	const file = `{"type":"tile","tile_id":"tile-markdown-1","tile_kind":"markdown","tile_params":"{\"path\":\"/w/view.md\"}"}`
	const sessionsModule = `{"type":"tile","tile_id":"tile-module-sessions-home","tile_kind":"module","tile_params":"{\"module\":\"sessions\",\"screen\":\"home\"}"}`
	row := func(id, a, b string) string {
		return `{"type":"split","split_id":"` + id + `","direction":"vertical","ratio":0.5,"children":[` + a + `,` + b + `]}`
	}
	for _, desktop := range []struct{ id, tree, active, focus string }{
		{profiles.HomeDesktopID(work.ID), row("home-row", `{"type":"split","split_id":"home-first-column","direction":"horizontal","ratio":0.32,"children":[`+attn+`,`+sessions+`]}`, row("r2", pullRequests, glance)), "tile-view-sessions", `["tile-view-glance","tile-view-sessions"]`},
		{first.ID, row("r1", glance, row("r3", file, row("r4", sessions, sessionsModule))), "tile-view-glance", `["tile-view-glance","tile-markdown-1"]`},
		{second.ID, glance, "tile-view-glance", `["tile-view-glance"]`},
	} {
		if _, err := old.home.db.Exec(`UPDATE desktops SET tree_json = ?, active_pane_id = ?, focus_history = ? WHERE id = ?`, desktop.tree, desktop.active, desktop.focus, desktop.id); err != nil {
			t.Fatal(err)
		}
	}
	if err := old.Close(); err != nil {
		t.Fatal(err)
	}

	s, err := NewWithDB(path)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	for _, want := range []struct {
		id     string
		leaves []string
		active string
		focus  []string
	}{
		{profiles.HomeDesktopID(work.ID), []string{"tile-module-about-attn", "tile-module-sessions-home", "tile-module-pull-requests-pull-requests"}, "tile-module-sessions-home", []string{"tile-module-sessions-home"}},
		{first.ID, []string{"tile-markdown-1", "tile-module-sessions-home"}, "tile-markdown-1", []string{"tile-markdown-1"}},
		{second.ID, nil, "", nil},
	} {
		desktop, err := s.GetDesktop(want.id)
		if err != nil {
			t.Fatal(err)
		}
		if got := layouttree.LeafIDs(desktop.Tree); !slices.Equal(got, want.leaves) {
			t.Errorf("desktop %s holds %v, want %v", want.id, got, want.leaves)
		}
		if !layouttree.LayoutEmpty(desktop.Tree) {
			if err := layouttree.Validate(desktop.Tree); err != nil {
				t.Errorf("desktop %s: %v", want.id, err)
			}
		}
		if desktop.ActivePaneID != want.active || !slices.Equal(desktop.FocusHistory, want.focus) {
			t.Errorf("desktop %s has %q in focus after %v, want %q after %v", want.id, desktop.ActivePaneID, desktop.FocusHistory, want.active, want.focus)
		}
	}
	home, err := s.HomeDesktop(work.ID)
	if err != nil {
		t.Fatal(err)
	}
	for _, tile := range layouttree.TileLeaves(home.Tree) {
		if !profiles.HomeBuiltInTile(tile) {
			t.Errorf("Home does not know %s as one of its own tiles", tile.TileID)
		}
	}
}

func TestAnAskThatLinkedAViewLinksItsFile(t *testing.T) {
	path := filepath.Join(t.TempDir(), "attn.db")
	old, err := newStoreAtVersion(path, settingBeforeViewsLeft)
	if err != nil {
		t.Fatal(err)
	}
	for _, statement := range []string{
		`INSERT INTO ask_references (ask_id, amendment, seq, kind, text, host, path, line) VALUES ('a-1', 0, 0, 'view', 'try it', 'studio', '/w/switcher.md', 3)`,
		`INSERT INTO settings (key, value) VALUES ('scripted_tiles_enabled', 'true')`,
	} {
		if _, err := old.home.db.Exec(statement); err != nil {
			t.Fatal(err)
		}
	}
	if err := old.Close(); err != nil {
		t.Fatal(err)
	}
	s, err := NewWithDB(path)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	references, err := referencesOf(s.home.db, "a-1")
	if err != nil {
		t.Fatal(err)
	}
	if got := references[0]; len(got) != 1 || got[0].Kind != protocol.AskReferenceKindFile || got[0].Path != "/w/switcher.md" {
		t.Errorf("the ask's links are %+v, want the view's file as a file", got)
	}
	if value := s.GetSetting("scripted_tiles_enabled"); value != "" {
		t.Errorf("scripted_tiles_enabled is still stored as %q", value)
	}
}
