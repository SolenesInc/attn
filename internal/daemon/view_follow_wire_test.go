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
	"github.com/victorarias/attn/internal/pausepoint"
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

func (f followedTile) showsRows(source, rows string) {
	f.t.Helper()
	testworld.Await(f.app, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
		return m.TileID == f.tile && m.View != nil && viewValues(m.View)[source] == rows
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

func TestDeletingAProfileStopsFollowingItsViewsAcrossRestart(t *testing.T) {
	inProcess(t, needsTrace)
	w := newFsWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "views_enabled", "true")

	homeFolder := w.Path("home-lookout")
	writeFollowed(t, homeFolder, "HomeOne")
	if err := cli.RunCommand("view keep", "s1", command.ViewKeepArgs{Path: homeFolder, Name: "sentinel", Follow: true}, &json.RawMessage{}); err != nil {
		t.Fatal(err)
	}
	var shownHome protocol.ViewShowResult
	if err := cli.RunCommand("view show", "s1", command.ViewShowArgs{View: "sentinel", Desktop: shownDesktop(t, app)}, &shownHome); err != nil {
		t.Fatal(err)
	}
	testworld.Await(app, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
		return m.TileID == shownHome.TileID && strings.Contains(m.Content, "# HomeOne\n")
	})

	side := createProfile(app, "Side")
	if err := w.InjectSession("s2", "s2", w.Path("docs"), "claude", side.ID); err != nil {
		t.Fatal(err)
	}
	sideFolder := w.Path("side-lookout")
	writeFollowed(t, sideFolder, "SideOne")
	if err := cli.RunCommand("view keep", "s2", command.ViewKeepArgs{Path: sideFolder, Name: "lookout", Follow: true}, &json.RawMessage{}); err != nil {
		t.Fatal(err)
	}

	done := w.PassesOf(pausepoint.ViewFollowReloadDone)
	writeViewFolder(t, sideFolder, map[string]string{"view.md": followedViewText("SideBroken") + "\n:::list nowhere\ntitle: {name}\n:::\n"})
	<-done

	if err := cli.Unregister("s2"); err != nil {
		t.Fatal(err)
	}
	var sideRev int
	for _, profile := range w.AppOn(side.ID).Initial.Profiles {
		if profile.ID == side.ID {
			sideRev = profile.Revision
		}
	}
	if deleted := profileRequest(app, protocol.ProfileDeleteMessage{
		Cmd: protocol.CmdProfileDelete, RequestID: "delete-side-view", ProfileID: side.ID, ExpectedRevision: sideRev,
	}, "delete-side-view"); !deleted.Success {
		t.Fatalf("deleting Side profile: %+v", deleted)
	}

	writeFollowed(t, sideFolder, "SideAfterDelete")
	writeFollowed(t, homeFolder, "HomeTwo")
	testworld.Await(app, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
		return m.TileID == shownHome.TileID && strings.Contains(m.Content, "# HomeTwo\n")
	})

	w.stop()
	for len(done) > 0 {
		<-done
	}

	writeFollowed(t, sideFolder, "SideWhileDown")
	writeFollowed(t, homeFolder, "HomeWhileDown")
	w.start()
	restartedApp := w.App()
	testworld.Await(restartedApp, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
		return m.TileID == shownHome.TileID && strings.Contains(m.Content, "# HomeWhileDown\n")
	})
	w.stop()

	reloads := 0
	for len(done) > 0 {
		<-done
		reloads++
	}
	if reloads != 1 {
		t.Fatalf("startup reloaded %d followed views after deleting Side, want 1 (only Home's sentinel)", reloads)
	}
}

func TestReloadFollowedAfterStopOrFolderSwitchDoesNotCommitStaleState(t *testing.T) {
	inProcess(t, needsTrace)
	t.Run("stop during in-flight reload commits no stale version or watcher", func(t *testing.T) {
		w := newFsWorld(t)
		folder := w.Path("lookout")
		writeFollowed(t, folder, "One")
		tile := followInATile(t, w, folder)
		tile.shows("One")

		read := w.PauseAt(pausepoint.ViewFollowRead)
		done := w.PassesOf(pausepoint.ViewFollowReloadDone)

		writeFollowed(t, folder, "StaleTwo")
		read.Await()

		if err := tile.cli.RunCommand("view follow", "s1", command.ViewFollowArgs{View: "lookout", Stop: true}, &json.RawMessage{}); err != nil {
			t.Fatal(err)
		}
		read.Release()
		<-done

		var listed protocol.ViewListResult
		if err := tile.cli.RunCommand("view list", "s1", command.ViewListArgs{View: "lookout"}, &listed); err != nil {
			t.Fatal(err)
		}
		if len(listed.Views) != 1 || protocol.Deref(listed.Views[0].Version) != 1 || protocol.Deref(listed.Views[0].Follows) != "" {
			t.Fatalf("after stop during reload, view list = %+v, want version 1 following nothing", listed.Views)
		}
	})

	t.Run("switching folders during in-flight broken reload does not stamp refusal or stale version", func(t *testing.T) {
		w := newFsWorld(t)
		folderA := w.Path("folder-a")
		folderB := w.Path("folder-b")
		writeFollowed(t, folderA, "A1")
		writeFollowed(t, folderB, "B1")
		tile := followInATile(t, w, folderA)
		tile.shows("A1")

		read := w.PauseAt(pausepoint.ViewFollowRead)
		done := w.PassesOf(pausepoint.ViewFollowReloadDone)

		writeViewFolder(t, folderA, map[string]string{"view.md": followedViewText("BrokenA") + "\n:::list nowhere\ntitle: {name}\n:::\n"})
		read.Await()

		var followed protocol.ViewFollowResult
		if err := tile.cli.RunCommand("view follow", "s1", command.ViewFollowArgs{View: "lookout", Path: folderB}, &followed); err != nil {
			t.Fatal(err)
		}
		if followed.Version != 2 || protocol.Deref(followed.Follows) != folderB {
			t.Fatalf("switching to folderB answered %+v, want version 2 following %s", followed, folderB)
		}
		<-done
		read.Release()
		<-done

		tile.shows("B1")
		fresh := w.App()
		content := testworld.Await(fresh, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return m.TileID == tile.tile && strings.Contains(m.Content, "# B1\n")
		})
		if content.View != nil && slices.ContainsFunc(content.View.Problems, func(p protocol.ViewProblem) bool {
			return strings.Contains(p.Text, "last good version")
		}) {
			t.Fatalf("stale refusal from folderA leaked onto folderB: %+v", content.View.Problems)
		}
	})

	t.Run("switching folders during in-flight valid reload does not overwrite folderB", func(t *testing.T) {
		w := newFsWorld(t)
		folderA := w.Path("folder-a")
		folderB := w.Path("folder-b")
		writeFollowed(t, folderA, "A1")
		writeFollowed(t, folderB, "B1")
		tile := followInATile(t, w, folderA)
		tile.shows("A1")

		read := w.PauseAt(pausepoint.ViewFollowRead)
		done := w.PassesOf(pausepoint.ViewFollowReloadDone)

		writeFollowed(t, folderA, "StaleA2")
		read.Await()

		if err := tile.cli.RunCommand("view follow", "s1", command.ViewFollowArgs{View: "lookout", Path: folderB}, &json.RawMessage{}); err != nil {
			t.Fatal(err)
		}
		<-done
		read.Release()
		<-done

		var listed protocol.ViewListResult
		if err := tile.cli.RunCommand("view list", "s1", command.ViewListArgs{View: "lookout"}, &listed); err != nil {
			t.Fatal(err)
		}
		if len(listed.Views) != 1 || protocol.Deref(listed.Views[0].Version) != 2 || protocol.Deref(listed.Views[0].Follows) != folderB {
			t.Fatalf("after folder switch during reload, view list = %+v, want version 2 following %s", listed.Views, folderB)
		}
	})

	t.Run("manual reload waits for in-flight watcher reload so older read cannot overwrite newer edit", func(t *testing.T) {
		w := newFsWorld(t)
		folder := w.Path("lookout")
		writeFollowed(t, folder, "One")
		tile := followInATile(t, w, folder)
		tile.shows("One")

		read := w.PauseAt(pausepoint.ViewFollowRead)
		done := w.PassesOf(pausepoint.ViewFollowReloadDone)

		writeFollowed(t, folder, "OlderA")
		read.Await()

		writeFollowed(t, folder, "NewerB")
		reloadErr := make(chan error, 1)
		var reloaded protocol.ViewReloadResult
		go func() {
			reloadErr <- tile.cli.RunCommand("view reload", "s1", command.ViewReloadArgs{View: "lookout"}, &reloaded)
		}()

		read.Release()
		<-done
		if err := <-reloadErr; err != nil {
			t.Fatalf("manual view reload failed: %v", err)
		}
		<-done

		tile.shows("NewerB")
		fresh := w.App()
		testworld.Await(fresh, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return m.TileID == tile.tile && strings.Contains(m.Content, "# NewerB\n")
		})
	})
}

func TestFollowedFilesRefusesARegularFileReplacingAFollowedFolder(t *testing.T) {
	w := newFsWorld(t)
	parent := w.Path("parent")
	folder := filepath.Join(parent, "lookout")
	writeFollowed(t, folder, "One")
	tile := followInATile(t, w, folder)
	tile.shows("One")

	if err := os.WriteFile(filepath.Join(parent, "rows.json"), []byte(`[{"name": "parent-leak"}]`), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.RemoveAll(folder); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(folder, []byte(followedViewText("SneakyFile")), 0o644); err != nil {
		t.Fatal(err)
	}

	var reloaded protocol.ViewReloadResult
	if err := tile.cli.RunCommand("view reload", "s1", command.ViewReloadArgs{View: "lookout"}, &reloaded); err == nil {
		t.Fatalf("reloading a regular file replacing a followed folder succeeded: %+v", reloaded)
	}
	tile.saysItShowsTheLastGoodVersion()

	var listed protocol.ViewListResult
	if err := tile.cli.RunCommand("view list", "s1", command.ViewListArgs{View: "lookout"}, &listed); err != nil {
		t.Fatal(err)
	}
	if len(listed.Views) != 1 || protocol.Deref(listed.Views[0].Version) != 1 {
		t.Fatalf("replacing followed folder with a file changed version: %+v", listed.Views)
	}
}

func TestRenamingAFollowedViewReturnsItsReloadedVersion(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "views_enabled", "true")

	folder := w.Path("lookout")
	writeFollowed(t, folder, "One")
	if err := cli.RunCommand("view keep", "s1", command.ViewKeepArgs{Path: folder, Name: "lookout", Follow: true}, &json.RawMessage{}); err != nil {
		t.Fatal(err)
	}
	writeFollowed(t, folder, "Two")

	var renamed protocol.ViewRenameResult
	if err := cli.RunCommand("view rename", "s1", command.ViewRenameArgs{View: "lookout", Name: "beacon"}, &renamed); err != nil {
		t.Fatal(err)
	}
	if renamed.Version != 2 {
		t.Fatalf("view rename answered version %d, want 2 after reloading followed folder", renamed.Version)
	}
}

func TestViewFollowWatchesOnlyTheFilesNamedByTheCurrentView(t *testing.T) {
	w := newFsWorld(t)
	folder := fsDir(t, "project")
	writeFollowed(t, folder, "Original")
	writeViewFolder(t, filepath.Join(folder, "build"), map[string]string{"out.txt": "old"})
	tile := followInATile(t, w, folder)
	tile.shows("Original")
	done := w.PassesOf(pausepoint.ViewFollowReloadDone)
	observer := pickerApp(w)
	fsMustWatch(t, observer, folder)
	for _, name := range []string{"README.md", "build/out.txt"} {
		fsWriteFile(t, filepath.Join(folder, name), []byte("unrelated"))
		fsAwaitChanged(observer, func(m protocol.FsChangedMessage) bool {
			return m.Root == folder && slices.Contains(m.Paths, name)
		})
	}
	select {
	case <-done:
		t.Fatal("an unrelated edit reloaded the followed view")
	default:
	}

	checkRows := func(file, name string) {
		t.Helper()
		rows := `[{"name":"` + name + `"}]`
		fsWriteFile(t, filepath.Join(folder, file), []byte(rows))
		testworld.Await(tile.app, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return m.TileID == tile.tile && m.View != nil && viewValues(m.View)[file] == rows
		})
	}
	checkRows("rows.json", "edited")
	const next = "data/out/run/next.json"
	writeViewFolder(t, folder, map[string]string{"view.md": strings.ReplaceAll(followedViewText("Nested"), "rows.json", next)})
	tile.shows("Nested")
	checkRows(next, "created")
	checkRows(next, "changed")
	rename(t, filepath.Join(folder, "data"), filepath.Join(folder, "data.old"))
	checkRows(next, "swapped")
}

func TestAFollowedViewShowsTheFileALinkedSubfolderIsRepointedTo(t *testing.T) {
	w := newFsWorld(t)
	folder := fsDir(t, "project")
	fsWriteFile(t, filepath.Join(folder, "runs/1/rows.json"), []byte(`[{"name":"first"}]`))
	fsWriteFile(t, filepath.Join(folder, "runs/2/rows.json"), []byte(`[{"name":"second"}]`))
	symlink(t, "runs/1", filepath.Join(folder, "latest"))
	writeViewFolder(t, folder, map[string]string{"view.md": strings.ReplaceAll(followedViewText("Runs"), "rows.json", "latest/rows.json")})
	tile := followInATile(t, w, folder)
	tile.showsRows("latest/rows.json", `[{"name":"first"}]`)

	symlink(t, "runs/2", filepath.Join(folder, "next"))
	rename(t, filepath.Join(folder, "next"), filepath.Join(folder, "latest"))
	tile.showsRows("latest/rows.json", `[{"name":"second"}]`)
}

func TestAFollowedViewKeepsFollowingAFileThatBecomesALink(t *testing.T) {
	w := newFsWorld(t)
	folder := fsDir(t, "project")
	writeFollowed(t, folder, "Runs")
	target := filepath.Join(folder, "runs/1/rows.json")
	fsWriteFile(t, target, []byte(`[{"name":"started"}]`))
	tile := followInATile(t, w, folder)
	tile.showsRows("rows.json", `[{"name":"first"}]`)

	symlink(t, "runs/1/rows.json", filepath.Join(folder, "next"))
	rename(t, filepath.Join(folder, "next"), filepath.Join(folder, "rows.json"))
	tile.showsRows("rows.json", `[{"name":"started"}]`)
	fsWriteFile(t, target, []byte(`[{"name":"finished"}]`))
	tile.showsRows("rows.json", `[{"name":"finished"}]`)
}

func symlink(t *testing.T, target, link string) {
	t.Helper()
	if err := os.Symlink(target, link); err != nil {
		t.Fatal(err)
	}
}
