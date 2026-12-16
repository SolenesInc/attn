package daemon_test

import (
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const followedView = "<!-- attn-view 1 messages@37 -->\n# %s\n\n:::data file=\"rows.json\" as=\"rows\"\n:::\n\n:::list rows\ntitle: {name}\n:::\n"

func followedViewText(heading string) string {
	return strings.Replace(followedView, "%s", heading, 1)
}

func TestTwoProfilesFollowingOneFolderBothShowEachGoodEditAndKeepTheLastGoodVersionOfABrokenOne(t *testing.T) {
	w := newFsWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "views_enabled", "true")
	bliss := createProfile(app, "Bliss")
	blissApp := w.AppOn(bliss.ID)
	if err := w.InjectSession("s2", "s2", w.Path("docs"), "claude", bliss.ID); err != nil {
		t.Fatal(err)
	}
	folder := w.Path("lookout")
	writeViewFolder(t, folder, map[string]string{"view.md": followedViewText("Glance"), "rows.json": `[{"name": "first"}]`})

	must := func(session protocol.SessionID, name string, args, out any) {
		t.Helper()
		if out == nil {
			out = &json.RawMessage{}
		}
		if err := cli.RunCommand(name, session, args, out); err != nil {
			t.Fatalf("%s from %s: %v", name, session, err)
		}
	}

	must("s1", "view keep", command.ViewKeepArgs{Path: folder, Name: "lookout", Follow: true}, nil)
	var shownHome protocol.ViewShowResult
	must("s1", "view show", command.ViewShowArgs{View: "lookout", Desktop: shownDesktop(t, app)}, &shownHome)

	must("s2", "view keep", command.ViewKeepArgs{Path: writeCopy(t, w, "messages-copy"), Name: "messages"}, nil)
	var shownBliss protocol.ViewShowResult
	must("s2", "view show", command.ViewShowArgs{View: "messages", Desktop: shownDesktop(t, blissApp)}, &shownBliss)
	var renamed protocol.ViewRenameResult
	must("s2", "view rename", command.ViewRenameArgs{View: "messages", Name: "lookout"}, &renamed)
	var followed protocol.ViewFollowResult
	must("s2", "view follow", command.ViewFollowArgs{View: "lookout", Path: folder}, &followed)
	if protocol.Deref(followed.Follows) != folder || followed.Version != 2 {
		t.Fatalf("following the folder answered %+v, want it to follow %s at version 2", followed, folder)
	}
	var listed protocol.ViewListResult
	must("s2", "view list", command.ViewListArgs{View: "lookout"}, &listed)
	if len(listed.Views) != 1 || len(listed.Views[0].Shown) != 1 || listed.Views[0].Shown[0].TileID != shownBliss.TileID {
		t.Fatalf("after the rename Bliss lists %+v, want lookout on tile %s where messages was", listed.Views, shownBliss.TileID)
	}

	showing := func(peer *testworld.Peer, tile, heading string) protocol.DesktopTileContentMessage {
		t.Helper()
		return testworld.Await(peer, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return m.TileID == tile && strings.Contains(m.Content, "# "+heading+"\n")
		})
	}
	showing(app, shownHome.TileID, "Glance")
	showing(blissApp, shownBliss.TileID, "Glance")

	writeViewFolder(t, folder, map[string]string{"view.md": followedViewText("Lookout")})
	showing(app, shownHome.TileID, "Lookout")
	showing(blissApp, shownBliss.TileID, "Lookout")

	writeViewFolder(t, folder, map[string]string{"view.md": followedViewText("Broken") + "\n:::list nowhere\ntitle: {name}\n:::\n"})
	for _, peer := range []struct {
		app  *testworld.Peer
		tile string
	}{{app, shownHome.TileID}, {blissApp, shownBliss.TileID}} {
		refused := testworld.Await(peer.app, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return m.TileID == peer.tile && m.View != nil && slices.ContainsFunc(m.View.Problems, func(p protocol.ViewProblem) bool {
				return strings.Contains(p.Text, "last good version")
			})
		})
		if !strings.Contains(refused.Content, "# Lookout\n") {
			t.Fatalf("a refused edit shows %q, want the last good version", refused.Content)
		}
	}
	var reloaded protocol.ViewReloadResult
	if err := cli.RunCommand("view reload", "s1", command.ViewReloadArgs{View: "lookout"}, &reloaded); err == nil || !strings.Contains(err.Error(), "nowhere") {
		t.Fatalf("reloading a broken folder answered %+v, %v; want a refusal naming the problem", reloaded, err)
	}

	writeViewFolder(t, folder, map[string]string{"view.md": followedViewText("Fixed")})
	fixed := showing(app, shownHome.TileID, "Fixed")
	if slices.ContainsFunc(fixed.View.Problems, func(p protocol.ViewProblem) bool { return strings.Contains(p.Text, "last good version") }) {
		t.Fatalf("the fixed folder's tile still shows the notice: %+v", fixed.View.Problems)
	}
	must("s1", "view reload", command.ViewReloadArgs{View: "lookout"}, &reloaded)
	if reloaded.Saved {
		t.Fatalf("reloading an unchanged folder saved version %d", reloaded.Version)
	}

	exportAndEdit(t, w, cli)
}

func writeCopy(t *testing.T, w *world, name string) string {
	t.Helper()
	copyFolder := w.Path(name)
	writeViewFolder(t, copyFolder, map[string]string{"view.md": "# Messages\n\nThe copy each profile kept.\n"})
	return copyFolder
}

func exportAndEdit(t *testing.T, w *world, cli *client.Client) {
	t.Helper()
	var exported protocol.ViewExportResult
	if err := cli.RunCommand("view export", "s1", command.ViewExportArgs{View: "lookout"}, &exported); err != nil {
		t.Fatal(err)
	}
	edited := w.Path("lookout-export")
	text, _ := exported.Files["view.md"].(string)
	writeViewFolder(t, edited, map[string]string{"view.md": text, "rows.json": `[]`})
	err := cli.RunCommand("view edit", "s1", command.ViewEditArgs{View: "lookout", From: filepath.Join(edited, "view.md")}, &json.RawMessage{})
	if err == nil || !strings.Contains(err.Error(), "follows") {
		t.Fatalf("editing a followed view answered %v, want a refusal naming the folder it follows", err)
	}
	err = cli.RunCommand("view restore", "s1", command.ViewRestoreArgs{View: "lookout"}, &json.RawMessage{})
	if err == nil || !strings.Contains(err.Error(), "follows") {
		t.Fatalf("restoring a followed view answered %v, want a refusal naming the folder it follows", err)
	}
}

func shownDesktop(t *testing.T, peer *testworld.Peer) string {
	t.Helper()
	selected := protocol.Deref(peer.Initial.SelectedProfileID)
	for _, profile := range peer.Initial.Profiles {
		if profile.ID == selected {
			return profile.CurrentDesktopID
		}
	}
	t.Fatalf("the app shows no profile %q", selected)
	return ""
}

func TestAFollowedViewShowsWhatItsFolderGainedWhileTheDaemonWasDown(t *testing.T) {
	w := newFsWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "views_enabled", "true")
	folder := w.Path("lookout")
	writeViewFolder(t, folder, map[string]string{"view.md": followedViewText("Before"), "rows.json": `[{"name": "first"}]`})
	if err := cli.RunCommand("view keep", "s1", command.ViewKeepArgs{Path: folder, Name: "lookout", Follow: true}, &json.RawMessage{}); err != nil {
		t.Fatal(err)
	}
	var shown protocol.ViewShowResult
	if err := cli.RunCommand("view show", "s1", command.ViewShowArgs{View: "lookout", Desktop: shownDesktop(t, app)}, &shown); err != nil {
		t.Fatal(err)
	}

	w.stop()
	writeViewFolder(t, folder, map[string]string{"view.md": followedViewText("While away")})
	w.start()

	testworld.Await(w.App(), protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
		return m.TileID == shown.TileID && strings.Contains(m.Content, "# While away\n")
	})
}

type followedTile struct {
	t    *testing.T
	cli  *client.Client
	app  *testworld.Peer
	tile string
}

func followInATile(t *testing.T, w *world, folder string) followedTile {
	t.Helper()
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "views_enabled", "true")
	if err := cli.RunCommand("view keep", "s1", command.ViewKeepArgs{Path: folder, Name: "lookout", Follow: true}, &json.RawMessage{}); err != nil {
		t.Fatal(err)
	}
	var shown protocol.ViewShowResult
	if err := cli.RunCommand("view show", "s1", command.ViewShowArgs{View: "lookout", Desktop: shownDesktop(t, app)}, &shown); err != nil {
		t.Fatal(err)
	}
	return followedTile{t: t, cli: cli, app: app, tile: shown.TileID}
}

func (f followedTile) shows(heading string) {
	f.t.Helper()
	testworld.Await(f.app, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
		return m.TileID == f.tile && strings.Contains(m.Content, "# "+heading+"\n")
	})
}

func (f followedTile) saysItShowsTheLastGoodVersion() {
	f.t.Helper()
	testworld.Await(f.app, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
		return m.TileID == f.tile && m.View != nil && slices.ContainsFunc(m.View.Problems, func(p protocol.ViewProblem) bool {
			return strings.Contains(p.Text, "last good version")
		})
	})
}

func writeFollowed(t *testing.T, folder, heading string) {
	t.Helper()
	writeViewFolder(t, folder, map[string]string{"view.md": followedViewText(heading), "rows.json": `[{"name": "first"}]`})
}

func rename(t *testing.T, from, to string) {
	t.Helper()
	if err := os.Rename(from, to); err != nil {
		t.Fatal(err)
	}
}

func TestAFollowedViewKeepsFollowingAFolderThatIsRemovedOrSwappedForAnother(t *testing.T) {
	w := newFsWorld(t)
	folder := w.Path("repo/views/lookout")
	writeFollowed(t, folder, "One")
	tile := followInATile(t, w, folder)

	if err := os.RemoveAll(w.Path("repo/views")); err != nil {
		t.Fatal(err)
	}
	tile.saysItShowsTheLastGoodVersion()
	writeFollowed(t, folder, "Two")
	tile.shows("Two")
	writeFollowed(t, folder, "Three")
	tile.shows("Three")

	rename(t, w.Path("repo/views"), w.Path("repo/views.old"))
	writeFollowed(t, folder, "Four")
	tile.shows("Four")
	writeFollowed(t, folder, "Five")
	tile.shows("Five")
}

func TestAFollowedSymlinkShowsEditsToTheFolderItPointsAt(t *testing.T) {
	w := newFsWorld(t)
	target, next, link := w.Path("dotfiles/lookout"), w.Path("other/lookout"), w.Path("lookout")
	writeFollowed(t, target, "One")
	if err := os.Symlink(target, link); err != nil {
		t.Fatal(err)
	}
	tile := followInATile(t, w, link)

	writeFollowed(t, target, "Two")
	tile.shows("Two")

	if err := os.RemoveAll(w.Path("dotfiles")); err != nil {
		t.Fatal(err)
	}
	tile.saysItShowsTheLastGoodVersion()
	writeFollowed(t, target, "Three")
	tile.shows("Three")
	writeFollowed(t, target, "Four")
	tile.shows("Four")

	writeFollowed(t, next, "Five")
	if err := os.Symlink(next, link+".next"); err != nil {
		t.Fatal(err)
	}
	rename(t, link+".next", link)
	tile.shows("Five")
	writeFollowed(t, next, "Six")
	tile.shows("Six")
}

func TestReloadingAFollowedViewFollowsTheFolderNowAtItsPath(t *testing.T) {
	w := newFsWorld(t)
	folder := w.Path("work/views/lookout")
	writeFollowed(t, folder, "One")
	tile := followInATile(t, w, folder)

	rename(t, w.Path("work"), w.Path("work.old"))
	writeFollowed(t, folder, "Two")
	if err := tile.cli.RunCommand("view reload", "s1", command.ViewReloadArgs{View: "lookout"}, &json.RawMessage{}); err != nil {
		t.Fatal(err)
	}
	tile.shows("Two")
	writeFollowed(t, folder, "Three")
	tile.shows("Three")
}
