package store

import (
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
)

const (
	settingBeforeViewsLeft = 1797979570576162 - 1
	storedViewsDropped     = 1797985168201440
)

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

func TestUpgradingDeletesEverythingStoredForViews(t *testing.T) {
	dataDir, elsewhere := t.TempDir(), t.TempDir()
	t.Setenv("ATTN_DATA_DIR", dataDir)
	saved := func(path ...string) string {
		file := filepath.Join(path...)
		if err := os.MkdirAll(filepath.Dir(file), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(file, []byte("kept"), 0o644); err != nil {
			t.Fatal(err)
		}
		return file
	}
	view, values := saved(dataDir, "views", "p-1", "release", "view.md"), saved(dataDir, "view-values", "1f", "view")
	notOurs := saved(elsewhere, "views", "p-1", "release", "view.md")
	checks := docstore.CollectionSchema{Namespace: "views/p-1", Collection: "release_checks", Text: []string{"title"}}
	notes := docstore.CollectionSchema{Namespace: "viewsmith/p-1", Collection: "notes", Text: []string{"title"}}
	upgrade := func(dir string) *Store {
		path := filepath.Join(dir, "attn.db")
		old, err := newStoreAtVersion(path, storedViewsDropped-1)
		if err != nil {
			t.Fatal(err)
		}
		for _, schema := range []docstore.CollectionSchema{checks, notes} {
			if _, err := old.DefineDocumentCollection(schema, time.Now()); err != nil {
				t.Fatal(err)
			}
		}
		for _, row := range []string{
			`INSERT INTO views (profile_id, name, version, machine_id) VALUES ('p-1', 'release', 1, '')`,
			`INSERT INTO attachments (attachment_id, profile_id, owner_kind, owner_id, name, state) VALUES
				('of-a-view', 'p-1', 'view', 'p-1:m-1:/release.md', 'a.png', 'committed'),
				('of-a-seed', 'p-1', 'seed', 's-1', 'b.png', 'committed')`,
		} {
			if _, err := old.home.db.Exec(row); err != nil {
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
		t.Cleanup(func() { s.Close() })
		return s
	}

	upgrade(elsewhere)
	for _, path := range []string{view, values, notOurs} {
		if _, err := os.Stat(path); err != nil {
			t.Errorf("upgrading a database outside the data folder touched %s: %v", path, err)
		}
	}

	s := upgrade(dataDir)
	for _, folder := range []string{"views", "view-values"} {
		if _, err := os.Stat(filepath.Join(dataDir, folder)); !errors.Is(err, fs.ErrNotExist) {
			t.Errorf("the folder %s is still there: %v", folder, err)
		}
	}
	if _, err := os.Stat(notOurs); err != nil {
		t.Errorf("the upgrade reached outside its data folder: %v", err)
	}
	var tables int
	if err := s.home.db.QueryRow(`SELECT COUNT(*) FROM sqlite_master WHERE name GLOB 'view*'`).Scan(&tables); err != nil {
		t.Fatal(err)
	}
	if tables != 0 {
		t.Errorf("%d tables of views are still there", tables)
	}

	collections, err := s.ListDocumentCollections()
	if err != nil {
		t.Fatal(err)
	}
	if len(collections) != 1 || collections[0].Namespace != notes.Namespace {
		t.Errorf("collections after the upgrade = %+v, want only %s", collections, notes.Namespace)
	}
	var documents int
	if err := s.home.db.QueryRow(`SELECT COUNT(*) FROM sqlite_master WHERE name IN (?, ?)`, docstore.TableName(1), docstore.TableName(1)+"_text").Scan(&documents); err != nil {
		t.Fatal(err)
	}
	if documents != 0 {
		t.Errorf("%d tables of a view's documents are still there", documents)
	}
	discarded, err := s.AttachmentsIn(AttachmentDiscarded)
	if err != nil {
		t.Fatal(err)
	}
	if len(discarded) != 1 || discarded[0].Attachment.ID != "of-a-view" {
		t.Errorf("files to delete at the next start = %+v, want the view's alone", discarded)
	}
}
