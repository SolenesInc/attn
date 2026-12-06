package daemon

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"testing"
	"testing/synctest"
	"time"

	"github.com/victorarias/attn/internal/enrollment"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
)

type desktopTilesWorld struct {
	*profilesTestDaemon
	client    *wsClient
	profileID string
	desktop   protocol.Desktop
}

func newDesktopTilesWorld(t *testing.T) *desktopTilesWorld {
	t.Helper()
	w := newProfilesTestDaemon(t)
	client, _ := w.connect("")
	created := w.mustSend(client, map[string]any{"cmd": protocol.CmdProfileCreate, "name": "attn"})
	w.mustSend(client, map[string]any{"cmd": protocol.CmdProfileSelect, "profile_id": created.Profile.ID})
	drainClientPayloads(t, client)
	return &desktopTilesWorld{profilesTestDaemon: w, client: client, profileID: created.Profile.ID, desktop: created.Desktops[0]}
}

func tileContentWorld(t *testing.T, test func(*testing.T, *desktopTilesWorld)) {
	synctest.Test(t, func(t *testing.T) {
		w := newDesktopTilesWorld(t)
		w.d.rootWatch = func(*stepclock.Clock, string, func([]string)) (*notebook.Watcher, error) { return nil, nil }
		daemonID, err := enrollment.EnsureDaemonID(w.d.dataRoot)
		if err != nil {
			t.Fatal(err)
		}
		w.d.daemonInstanceID = daemonID
		if err := w.d.ensureEnrollment(); err != nil {
			t.Fatal(err)
		}
		ctx, cancel := context.WithCancel(context.Background())
		watched := make(chan struct{})
		go func() { defer close(watched); w.d.keepTileDocumentsWatched(ctx, "", nil) }()
		watching := make(chan struct{})
		go func() { defer close(watching); w.d.runTileDocumentWatcher(ctx.Done()) }()
		defer func() {
			cancel()
			<-watched
			<-watching
			w.d.stop()
		}()
		test(t, w)
	})
}

func (w *desktopTilesWorld) deliver() {
	w.d.deliverDesktopTileContent()
	time.Sleep(time.Second)
	synctest.Wait()
	w.d.deliverDesktopTileContent()
}

func (w *desktopTilesWorld) apply(command map[string]any) protocol.ProfileActionResultMessage {
	w.t.Helper()
	command["desktop_id"] = w.desktop.ID
	result := w.mustSend(w.client, command)
	w.desktop = result.Desktops[0]
	return result
}

func (w *desktopTilesWorld) tree() layouttree.Node {
	w.t.Helper()
	tree, err := layouttree.DecodeLayout(w.desktop.TreeJson)
	if err != nil {
		w.t.Fatalf("decode desktop tree %q: %v", w.desktop.TreeJson, err)
	}
	return tree
}

func (w *desktopTilesWorld) tile(tileID string) layouttree.TileLeaf {
	w.t.Helper()
	tile, found := tileLeafByID(w.tree(), tileID)
	if !found {
		w.t.Fatalf("desktop tree %s has no tile %s", w.desktop.TreeJson, tileID)
	}
	return tile
}

func tileContents(t *testing.T, client *wsClient) []protocol.DesktopTileContentMessage {
	t.Helper()
	var contents []protocol.DesktopTileContentMessage
	for _, payload := range drainClientPayloads(t, client) {
		if eventName(t, payload) != protocol.EventDesktopTileContent {
			continue
		}
		var content protocol.DesktopTileContentMessage
		decodeInto(t, payload, &content)
		contents = append(contents, content)
	}
	return contents
}

func TestUpdatingATileValidatesItsParamsByKind(t *testing.T) {
	w := newDesktopTilesWorld(t)
	w.agent("agent-a", w.profileID)
	notes := filepath.Join(t.TempDir(), "notes.md")
	w.apply(map[string]any{"cmd": protocol.CmdDesktopDockTile, "tile_id": "tile-web", "tile_kind": "browser", "tile_params": "https://example.com", "edge": "right"})
	w.apply(map[string]any{"cmd": protocol.CmdDesktopDockTile, "tile_id": "tile-md", "tile_kind": "markdown", "tile_params": notes, "edge": "right"})

	w.apply(map[string]any{"cmd": protocol.CmdDesktopUpdateTile, "tile_id": "tile-web", "tile_params": "https://attn.example/docs"})
	if got := w.tile("tile-web").TileParams; got != "https://attn.example/docs" {
		t.Fatalf("browser tile params are %q after the update", got)
	}

	badURL := w.send(w.client, map[string]any{
		"cmd": protocol.CmdDesktopUpdateTile, "desktop_id": w.desktop.ID,
		"tile_id": "tile-web", "tile_params": "javascript:alert(1)",
	})
	wantErrorCode(t, badURL, protocol.ProfileErrorCodeInvalid)

	markdownPath := w.send(w.client, map[string]any{
		"cmd": protocol.CmdDesktopUpdateTile, "desktop_id": w.desktop.ID,
		"tile_id": "tile-md", "tile_params": "/elsewhere.md",
	})
	wantErrorCode(t, markdownPath, protocol.ProfileErrorCodeInvalid)

	unknownSession := w.send(w.client, map[string]any{
		"cmd": protocol.CmdDesktopUpdateTile, "desktop_id": w.desktop.ID,
		"tile_id": "tile-md", "tile_session_id": "agent-that-never-was",
	})
	wantErrorCode(t, unknownSession, protocol.ProfileErrorCodeNotFound)

	w.apply(map[string]any{"cmd": protocol.CmdDesktopUpdateTile, "tile_id": "tile-md", "tile_session_id": "agent-a"})
	if tile := w.tile("tile-md"); tile.TileSessionID != "agent-a" || tile.TileParams != notes {
		t.Fatalf("rebinding the markdown tile gave %+v", tile)
	}
}

func TestABrowserTileDocksWithoutAnAddressAndTakesOneLater(t *testing.T) {
	w := newDesktopTilesWorld(t)
	w.apply(map[string]any{"cmd": protocol.CmdDesktopDockTile, "tile_id": "tile-browser", "tile_kind": "browser", "edge": "right"})
	if tile := w.tile("tile-browser"); tile.TileKind != "browser" || tile.TileParams != "" {
		t.Fatalf("an empty browser dock gave %+v", tile)
	}

	w.apply(map[string]any{"cmd": protocol.CmdDesktopUpdateTile, "tile_id": "tile-browser", "tile_params": "https://example.com/typed"})
	if got := w.tile("tile-browser").TileParams; got != "https://example.com/typed" {
		t.Fatalf("the typed address stored %q", got)
	}
}

func TestATileCanOnlyFollowAnAgentOfItsOwnProfile(t *testing.T) {
	w := newDesktopTilesWorld(t)
	elsewhere := w.mustSend(w.client, map[string]any{"cmd": protocol.CmdProfileCreate, "name": "elsewhere"})
	w.agent("their-agent", elsewhere.Profile.ID)
	w.agent("my-agent", w.profileID)
	notes := filepath.Join(t.TempDir(), "notes.md")

	docked := w.send(w.client, map[string]any{
		"cmd": protocol.CmdDesktopDockTile, "desktop_id": w.desktop.ID,
		"tile_id": "tile-md", "tile_kind": "markdown", "tile_params": notes, "tile_session_id": "their-agent", "edge": "right",
	})
	wantErrorCode(t, docked, protocol.ProfileErrorCodeCrossProfile)

	w.apply(map[string]any{"cmd": protocol.CmdDesktopDockTile, "tile_id": "tile-md", "tile_kind": "markdown", "tile_params": notes, "tile_session_id": "my-agent", "edge": "right"})
	rebound := w.send(w.client, map[string]any{
		"cmd": protocol.CmdDesktopUpdateTile, "desktop_id": w.desktop.ID,
		"tile_id": "tile-md", "tile_session_id": "their-agent",
	})
	wantErrorCode(t, rebound, protocol.ProfileErrorCodeCrossProfile)
	if tile := w.tile("tile-md"); tile.TileSessionID != "my-agent" {
		t.Fatalf("a refused rebind left the tile following %q", tile.TileSessionID)
	}
}

func TestDockingATileValidatesItsParamsLikeAnUpdate(t *testing.T) {
	w := newDesktopTilesWorld(t)
	before := w.desktop

	for name, command := range map[string]struct {
		kind, params string
		want         protocol.ProfileErrorCode
	}{
		"a script URL":                   {"browser", "javascript:alert(1)", protocol.ProfileErrorCodeInvalid},
		"a missing seed":                 {"seed", "s-thatneverwas", protocol.ProfileErrorCodeNotFound},
		"an unknown kind":                {"spreadsheet", "/tmp/sheet.csv", protocol.ProfileErrorCodeInvalid},
		"an empty kind":                  {"", "https://example.com", protocol.ProfileErrorCodeInvalid},
		"a seed without an id":           {"seed", "", protocol.ProfileErrorCodeNotFound},
		"a markdown tile without a file": {"markdown", "", protocol.ProfileErrorCodeInvalid},
		"a retired app view":             {"app:kanban/board", `{"board":"work"}`, protocol.ProfileErrorCodeInvalid},
	} {
		refused := w.send(w.client, map[string]any{
			"cmd": protocol.CmdDesktopDockTile, "desktop_id": w.desktop.ID,
			"tile_id": "tile-new", "tile_kind": command.kind, "tile_params": command.params, "edge": "right",
		})
		if refused.Success || refused.ErrorCode == nil || *refused.ErrorCode != command.want {
			t.Fatalf("docking %s answered %+v, want %s", name, refused, command.want)
		}
	}
	if after, _ := w.d.store.GetDesktop(before.ID); after.Revision != int64(before.Revision) {
		t.Fatalf("refused docks moved desktop %s from revision %d to %d", before.ID, before.Revision, after.Revision)
	}

	w.apply(map[string]any{"cmd": protocol.CmdDesktopDockTile, "tile_id": "tile-web", "tile_kind": "browser", "tile_params": "https://example.com/docs", "edge": "right"})
	if got := w.tile("tile-web").TileParams; got != "https://example.com/docs" {
		t.Fatalf("a valid browser dock stored params %q", got)
	}
	w.apply(map[string]any{"cmd": protocol.CmdDesktopDockTile, "tile_id": "tile-machines", "tile_kind": "machines", "edge": "right"})
	if tile := w.tile("tile-machines"); tile.TileKind != "machines" || tile.TileParams != "" {
		t.Fatalf("a machines dock stored %+v", tile)
	}

	notes := filepath.Join(t.TempDir(), "notes.md")
	w.apply(map[string]any{"cmd": protocol.CmdDesktopDockTile, "tile_id": "tile-md", "tile_kind": "markdown", "tile_params": notes, "edge": "right"})
	for _, kind := range []string{"browser", "seed"} {
		retyped := w.send(w.client, map[string]any{
			"cmd": protocol.CmdDesktopDockTile, "desktop_id": w.desktop.ID,
			"tile_id": "tile-md", "tile_kind": kind, "edge": "left",
		})
		wantErrorCode(t, retyped, protocol.ProfileErrorCodeInvalid)
	}
	elsewhere := w.send(w.client, map[string]any{
		"cmd": protocol.CmdDesktopDockTile, "desktop_id": w.desktop.ID,
		"tile_id": "tile-md", "tile_kind": "markdown", "tile_params": "/elsewhere.md", "edge": "left",
	})
	wantErrorCode(t, elsewhere, protocol.ProfileErrorCodeInvalid)
	if tile := w.tile("tile-md"); tile.TileKind != "markdown" || tile.TileParams != notes {
		t.Fatalf("refused re-docks changed the markdown tile to %+v", tile)
	}
	w.apply(map[string]any{"cmd": protocol.CmdDesktopDockTile, "tile_id": "tile-md", "tile_kind": "markdown", "tile_params": notes, "edge": "left"})
}

func (w *desktopTilesWorld) dockMarkdown(tileID, content string) string {
	w.t.Helper()
	path := filepath.Join(w.t.TempDir(), tileID+".md")
	if err := os.WriteFile(path, []byte(content), 0o600); err != nil {
		w.t.Fatal(err)
	}
	w.apply(map[string]any{"cmd": protocol.CmdDesktopDockTile, "tile_id": tileID, "tile_kind": "markdown", "tile_params": path, "edge": "right"})
	return path
}

func (w *desktopTilesWorld) deliveredTiles(client *wsClient) int {
	w.d.desktopTiles.mu.Lock()
	defer w.d.desktopTiles.mu.Unlock()
	return len(w.d.desktopTiles.delivered[client])
}

func contentsOf(messages []protocol.DesktopTileContentMessage) []string {
	contents := make([]string, 0, len(messages))
	for _, message := range messages {
		contents = append(contents, message.Content)
	}
	return contents
}

func TestTheDaemonSendsMarkdownContentToEveryClientOnTheCurrentDesktopOnce(t *testing.T) {
	tileContentWorld(t, func(t *testing.T, w *desktopTilesWorld) {
		path := w.dockMarkdown("tile-md", "# first")
		second, _ := w.connect(w.profileID)
		outsider, _ := w.connect("")
		elsewhere := w.mustSend(outsider, map[string]any{"cmd": protocol.CmdProfileCreate, "name": "elsewhere"})
		w.mustSend(outsider, map[string]any{"cmd": protocol.CmdProfileSelect, "profile_id": elsewhere.Profile.ID})
		drainClientPayloads(t, w.client)
		drainClientPayloads(t, second)
		drainClientPayloads(t, outsider)

		w.deliver()
		for name, client := range map[string]*wsClient{"the docking client": w.client, "a second client": second} {
			got := tileContents(t, client)
			if len(got) != 1 || got[0].Content != "# first" || got[0].Path != path || got[0].DesktopID != w.desktop.ID {
				t.Fatalf("%s received %+v, want the tile's content once", name, got)
			}
		}
		if leaked := tileContents(t, outsider); len(leaked) != 0 {
			t.Fatalf("a client on another profile received %d content messages", len(leaked))
		}

		w.deliver()
		if again := tileContents(t, w.client); len(again) != 0 {
			t.Fatalf("an unchanged file was sent again: %v", contentsOf(again))
		}

		replacement := path + ".next"
		if err := os.WriteFile(replacement, []byte("# second, written elsewhere and renamed over"), 0o600); err != nil {
			t.Fatal(err)
		}
		if err := os.Rename(replacement, path); err != nil {
			t.Fatal(err)
		}
		w.deliver()
		if changed := contentsOf(tileContents(t, second)); len(changed) != 1 || changed[0] != "# second, written elsewhere and renamed over" {
			t.Fatalf("after an atomic replace the second client received %v", changed)
		}
	})
}

func TestLeavingADesktopStopsItsContentAndReturningSendsItAgain(t *testing.T) {
	tileContentWorld(t, func(t *testing.T, w *desktopTilesWorld) {
		path := w.dockMarkdown("tile-md", "# notes")
		first := w.desktop
		other := w.mustSend(w.client, map[string]any{"cmd": protocol.CmdDesktopCreate, "profile_id": w.profileID}).Desktops[0]
		w.deliver()
		drainClientPayloads(t, w.client)

		w.mustSend(w.client, map[string]any{"cmd": protocol.CmdDesktopSetCurrent, "profile_id": w.profileID, "desktop_id": other.ID})
		w.deliver()
		if err := os.WriteFile(path, []byte("# edited while away"), 0o600); err != nil {
			t.Fatal(err)
		}
		w.deliver()
		if late := tileContents(t, w.client); len(late) != 0 {
			t.Fatalf("a desktop the client left still streamed %v", contentsOf(late))
		}
		if held := w.deliveredTiles(w.client); held != 0 {
			t.Fatalf("leaving the desktop left %d delivered tiles tracked for the client", held)
		}

		w.mustSend(w.client, map[string]any{"cmd": protocol.CmdDesktopSetCurrent, "profile_id": w.profileID, "desktop_id": first.ID})
		w.deliver()
		if back := contentsOf(tileContents(t, w.client)); len(back) != 1 || back[0] != "# edited while away" {
			t.Fatalf("returning to the desktop sent %v, want the current file once", back)
		}
	})
}

func TestARescopedClientGetsTheContentOfItsNewProfileOnly(t *testing.T) {
	tileContentWorld(t, func(t *testing.T, w *desktopTilesWorld) {
		w.dockMarkdown("tile-md", "# old profile")
		w.deliver()

		doomed := w.mustSend(w.client, map[string]any{"cmd": protocol.CmdProfileCreate, "name": "doomed"})
		w.mustSend(w.client, map[string]any{"cmd": protocol.CmdProfileSelect, "profile_id": doomed.Profile.ID})
		w.profileID, w.desktop = doomed.Profile.ID, doomed.Desktops[0]
		w.dockMarkdown("tile-doomed", "# doomed profile")
		drainClientPayloads(t, w.client)
		w.deliver()
		if got := contentsOf(tileContents(t, w.client)); len(got) != 1 || got[0] != "# doomed profile" {
			t.Fatalf("after profile_select the client received %v, want only the new profile's tile", got)
		}

		refused := w.send(w.client, map[string]any{"cmd": protocol.CmdProfileDelete, "profile_id": doomed.Profile.ID, "expected_revision": doomed.Profile.Revision})
		if refused.Success {
			t.Fatal("deletion must refuse a profile with a tile")
		}
		w.apply(map[string]any{"cmd": protocol.CmdDesktopRemoveLeaf, "leaf_id": "tile-doomed"})

		current, err := w.d.store.GetProfile(doomed.Profile.ID)
		if err != nil {
			t.Fatal(err)
		}
		w.mustSend(w.client, map[string]any{
			"cmd": protocol.CmdProfileDelete, "profile_id": doomed.Profile.ID, "expected_revision": current.Revision,
		})
		drainClientPayloads(t, w.client)
		w.deliver()
		if got := contentsOf(tileContents(t, w.client)); len(got) != 1 || got[0] != "# old profile" {
			t.Fatalf("after its profile was deleted the client received %v, want the destination's tile again", got)
		}

		w.d.wsHub.remove(w.client)
		w.deliver()
		if held := w.deliveredTiles(w.client); held != 0 {
			t.Fatalf("a disconnected client still has %d delivered tiles tracked", held)
		}
	})
}

func TestTileContentAlwaysFollowsTheArrangementItBelongsTo(t *testing.T) {
	tileContentWorld(t, func(t *testing.T, w *desktopTilesWorld) {
		first := w.desktop
		firstPath := w.dockMarkdown("tile-first", "# first desktop")
		second := w.mustSend(w.client, map[string]any{"cmd": protocol.CmdDesktopCreate, "profile_id": w.profileID}).Desktops[0]
		w.desktop = second
		w.mustSend(w.client, map[string]any{"cmd": protocol.CmdDesktopSetCurrent, "profile_id": w.profileID, "desktop_id": second.ID})
		secondPath := w.dockMarkdown("tile-second", "# second desktop")

		var stream [][]byte
		record := func() { stream = append(stream, drainClientPayloads(t, w.client)...) }
		for round, target := range []string{first.ID, second.ID, first.ID, second.ID} {
			w.deliver()
			record()
			for _, path := range []string{firstPath, secondPath} {
				if err := os.WriteFile(path, []byte(fmt.Sprintf("# edit %d", round)), 0o600); err != nil {
					t.Fatal(err)
				}
			}
			w.mustSend(w.client, map[string]any{"cmd": protocol.CmdDesktopSetCurrent, "profile_id": w.profileID, "desktop_id": target})
			w.deliver()
			record()
		}

		current, contents := "", 0
		for _, payload := range stream {
			switch eventName(t, payload) {
			case protocol.EventProfileArrangementChanged:
				var arrangement protocol.ProfileArrangementChangedMessage
				decodeInto(t, payload, &arrangement)
				current = arrangement.Profile.CurrentDesktopID
			case protocol.EventDesktopTileContent:
				var content protocol.DesktopTileContentMessage
				decodeInto(t, payload, &content)
				contents++
				if content.DesktopID != current {
					t.Fatalf("content for desktop %s arrived while the client's arrangement had %s current", content.DesktopID, current)
				}
			}
		}
		if contents == 0 {
			t.Fatal("no tile content was sent at all")
		}
	})
}

func TestAnEmptyNotebookParamClearsItsRootWhileAMissingOneIsRefused(t *testing.T) {
	w := newDesktopTilesWorld(t)
	w.agent("agent-a", w.profileID)
	w.apply(map[string]any{"cmd": protocol.CmdDesktopDockTile, "tile_id": "tile-nb", "tile_kind": "notebook", "tile_params": `{"root":"/elsewhere"}`, "edge": "right"})

	w.apply(map[string]any{"cmd": protocol.CmdDesktopUpdateTile, "tile_id": "tile-nb", "tile_params": ""})
	if got := w.tile("tile-nb").TileParams; got != "" {
		t.Fatalf("notebook tile params are %q after clearing its root", got)
	}

	nothing := w.send(w.client, map[string]any{
		"cmd": protocol.CmdDesktopUpdateTile, "desktop_id": w.desktop.ID,
		"tile_id": "tile-nb",
	})
	wantErrorCode(t, nothing, protocol.ProfileErrorCodeInvalid)
}
