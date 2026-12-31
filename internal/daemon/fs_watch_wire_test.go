package daemon_test

import (
	"context"
	"encoding/json"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"nhooyr.io/websocket"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const fsWatchedRootsCap = 16

func fsAskWatch(p *testworld.Peer, root string) protocol.FsWatchResultMessage {
	p.T.Helper()
	return fsRequest[protocol.FsWatchResultMessage](p, protocol.EventFsWatchResult, func(id *string) any {
		return protocol.FsWatchMessage{Cmd: protocol.CmdFsWatch, RequestID: id, Root: fsRoot(root)}
	})
}

func fsAskUnwatch(p *testworld.Peer, root string) protocol.FsUnwatchResultMessage {
	p.T.Helper()
	return fsRequest[protocol.FsUnwatchResultMessage](p, protocol.EventFsUnwatchResult, func(id *string) any {
		return protocol.FsUnwatchMessage{Cmd: protocol.CmdFsUnwatch, RequestID: id, Root: fsRoot(root)}
	})
}

func fsMustWatch(t *testing.T, p *testworld.Peer, root string) {
	t.Helper()
	if watched := fsAskWatch(p, root); !watched.Success || protocol.Deref(watched.Root) != root {
		t.Fatalf("watching %s = %+v (%s)", root, watched, protocol.Deref(watched.Error))
	}
}

func fsAwaitLaterChange(t *testing.T, subscriber *testworld.Peer, root string) {
	t.Helper()
	fsWriteFile(t, filepath.Join(root, "later.txt"), []byte("later"))
	fsAwaitChanged(subscriber, func(m protocol.FsChangedMessage) bool {
		return m.Root == root && slices.Contains(m.Paths, "later.txt")
	})
}

func fsChangesHeardByNow(p *testworld.Peer, root string) int {
	p.T.Helper()
	fsAskList(p, "", "")
	heard := 0
	for _, raw := range p.Log() {
		var changed protocol.FsChangedMessage
		if json.Unmarshal(raw, &changed) == nil && changed.Event == protocol.EventFsChanged && changed.Root == root {
			heard++
		}
	}
	return heard
}

func TestFsWatchReportsExternalEditsOnlyToItsSubscribers(t *testing.T) {
	w := newFsWorld(t)
	watching, other := pickerApp(w), pickerApp(w)
	watched := fsDir(t, "watched")
	fsMustWatch(t, watching, watched)
	fsMustWatch(t, other, fsDir(t, "quiet"))

	fsWriteFile(t, filepath.Join(watched, "note.txt"), []byte("hello"))
	if edit := fsAwaitChanged(watching, func(m protocol.FsChangedMessage) bool { return m.Root == watched }); edit.Origin != "external" || !slices.Contains(edit.Paths, "note.txt") {
		t.Fatalf("the subscriber heard %+v, want note.txt as an external edit", edit)
	}

	fsAwaitLaterChange(t, watching, watched)
	if heard := fsChangesHeardByNow(other, watched); heard != 0 {
		t.Fatalf("a client that never watched %s heard %d changes", watched, heard)
	}
}

func TestFsWatchReportsNewAndMovedTreesWithoutHiddenDirectories(t *testing.T) {
	w := newFsWorld(t)
	app := pickerApp(w)
	root := fsDir(t, "watched")
	fsMustWatch(t, app, root)

	fsWriteFile(t, filepath.Join(root, ".hidden", "inside.txt"), []byte("hidden"))
	fsWriteFile(t, filepath.Join(root, "new", ".nested", "inside.txt"), []byte("hidden"))
	fsWriteFile(t, filepath.Join(root, "new", "deep", "created.txt"), []byte("created"))
	outside := fsDir(t, "outside")
	fsWriteFile(t, filepath.Join(outside, "tree", "deep", "moved.txt"), []byte("moved"))
	if err := os.Rename(filepath.Join(outside, "tree"), filepath.Join(root, "moved")); err != nil {
		t.Fatal(err)
	}
	heard := map[string]bool{}
	for !heard["new/deep/created.txt"] || !heard["moved/deep/moved.txt"] {
		changed := fsAwaitChanged(app, func(m protocol.FsChangedMessage) bool { return m.Root == root && m.Origin == "external" })
		for _, path := range changed.Paths {
			if strings.Contains(path, ".hidden/") || strings.Contains(path, ".nested/") {
				t.Fatalf("hidden directory reported: %v", changed.Paths)
			}
			heard[path] = true
		}
	}

	fsWriteFile(t, filepath.Join(root, "moved", "deep", "moved.txt"), []byte("edited after moving"))
	fsAwaitChanged(app, func(m protocol.FsChangedMessage) bool {
		return m.Root == root && m.Origin == "external" && slices.Contains(m.Paths, "moved/deep/moved.txt")
	})

	movingOut := len(app.Log())
	if err := os.Rename(filepath.Join(root, "moved"), filepath.Join(outside, "moved-out")); err != nil {
		t.Fatal(err)
	}
	testworld.AwaitSince(app, movingOut, protocol.EventFsChanged, func(m protocol.FsChangedMessage) bool {
		if m.Root != root || m.Origin != "external" {
			return false
		}
		return slices.ContainsFunc(m.Paths, func(path string) bool {
			return path == "moved" || strings.HasPrefix(path, "moved/")
		})
	})
}

func TestAWatchedRootStaysWatchedUntilItsLastClientUnwatches(t *testing.T) {
	w := newFsWorld(t)
	leaving, staying := pickerApp(w), pickerApp(w)
	shared := fsDir(t, "shared")
	fsMustWatch(t, leaving, shared)
	fsMustWatch(t, staying, shared)

	if unwatched := fsAskUnwatch(leaving, shared); !unwatched.Success || protocol.Deref(unwatched.Root) != shared {
		t.Fatalf("the first client unwatching %s = %+v", shared, unwatched)
	}
	fsWriteFile(t, filepath.Join(shared, "still-watched.txt"), []byte("x"))
	fsAwaitChanged(staying, func(m protocol.FsChangedMessage) bool {
		return m.Root == shared && m.Origin == "external" && slices.Contains(m.Paths, "still-watched.txt")
	})

	if unwatched := fsAskUnwatch(staying, shared); !unwatched.Success || protocol.Deref(unwatched.Root) != shared {
		t.Fatalf("unwatching %s = %+v", shared, unwatched)
	}
	fsWriteFile(t, filepath.Join(shared, "no-longer-watched.txt"), []byte("x"))
	fsMustWatch(t, staying, shared)
	fsWriteFile(t, filepath.Join(shared, "watched-again.txt"), []byte("x"))
	fsAwaitChanged(staying, func(m protocol.FsChangedMessage) bool {
		return m.Root == shared && slices.Contains(m.Paths, "watched-again.txt")
	})
}

func TestAWatchedRootOutlivesAClientThatVanishesWithoutUnwatching(t *testing.T) {
	w := newFsWorld(t)
	vanishing, vanish := peerThatCanVanish(w, func() *testworld.Peer { return pickerApp(w) })
	staying := pickerApp(w)
	shared := fsDir(t, "shared")
	fsMustWatch(t, vanishing, shared)
	fsMustWatch(t, staying, shared)

	for range 50 {
		vanishing.Send(protocol.FsListMessage{Cmd: protocol.CmdFsList, Path: protocol.Ptr(""), Root: protocol.Ptr(shared)})
	}
	vanish()
	fsWriteFile(t, filepath.Join(shared, "still-watched.txt"), []byte("x"))
	fsAwaitChanged(staying, func(m protocol.FsChangedMessage) bool {
		return m.Root == shared && m.Origin == "external" && slices.Contains(m.Paths, "still-watched.txt")
	})
}

func peerThatCanVanish(w *world, connect func() *testworld.Peer) (*testworld.Peer, func()) {
	w.T.Helper()
	dial := w.Dial
	var conn net.Conn
	w.Dial = func(ctx context.Context) (net.Conn, error) {
		dialed, err := dial(ctx)
		conn = dialed
		return dialed, err
	}
	p := connect()
	w.Dial = dial
	return p, func() {
		w.T.Helper()
		if err := conn.(*net.TCPConn).CloseWrite(); err != nil {
			w.T.Fatal(err)
		}
		if goodbye := p.Closed(); goodbye.Code != websocket.StatusNormalClosure {
			w.T.Fatalf("the daemon closed the vanished client with %v", goodbye)
		}
	}
}

func TestOwnWritesAndNotebookNotesSurfaceWithTheRightOrigin(t *testing.T) {
	w := newFsWorld(t)
	app := pickerApp(w)
	watched := fsDir(t, "watched")
	fsMustWatch(t, app, watched)

	fsAskWrite(app, watched, "own.txt", "attn wrote this", "")
	fsAwaitChanged(app, func(m protocol.FsChangedMessage) bool {
		return m.Root == watched && m.Origin == "ui" && slices.Contains(m.Paths, "own.txt")
	})
	fsWriteFile(t, filepath.Join(watched, "sentinel.txt"), []byte("edited outside"))
	if external := fsAwaitChanged(app, func(m protocol.FsChangedMessage) bool {
		return m.Root == watched && m.Origin == "external" && (slices.Contains(m.Paths, "own.txt") || slices.Contains(m.Paths, "sentinel.txt"))
	}); slices.Contains(external.Paths, "own.txt") || !slices.Contains(external.Paths, "sentinel.txt") {
		t.Fatalf("the first external change was %v, want the outside edit without attn's own write", external.Paths)
	}

	root := fsNotebookRoot(t, w)
	fsAskList(app, "", "")
	fsWriteFile(t, filepath.Join(root, "plain.txt"), []byte("hi"))
	fsAwaitChanged(app, func(m protocol.FsChangedMessage) bool {
		return m.Root == root && m.Origin == "external" && slices.Contains(m.Paths, "plain.txt")
	})
	fsWriteFile(t, filepath.Join(root, "note.md"), []byte("---\ntype: note\n---\nhi\n"))
	fsAwaitChanged(app, func(m protocol.FsChangedMessage) bool {
		return m.Root == root && m.Origin == "external" && slices.Contains(m.Paths, "note.md")
	})
}

func TestFsWatchRefusesPastItsCapAndGuardsExplicitRoots(t *testing.T) {
	w := newFsWorld(t)
	app := pickerApp(w)
	notebookRoot := fsNotebookRoot(t, w)
	watched := make([]string, fsWatchedRootsCap)
	for i := range watched {
		watched[i] = fsDir(t, fmt.Sprintf("watched-%d", i))
		fsMustWatch(t, app, watched[i])
	}
	oneTooMany := fsDir(t, "one-too-many")
	if overflow := fsAskWatch(app, oneTooMany); overflow.Success || protocol.Deref(overflow.Error) != "too many watched roots" {
		t.Fatalf("watching one root past the cap = %+v (%s)", overflow, protocol.Deref(overflow.Error))
	}
	if unwatched := fsAskUnwatch(app, watched[0]); !unwatched.Success {
		t.Fatalf("unwatching %s = %+v", watched[0], unwatched)
	}
	fsMustWatch(t, app, oneTooMany)
	fsAskUnwatch(app, oneTooMany)

	remote := fsRemotePeer(w)
	refusedRoot := fsDir(t, "refused")
	if refused := fsAskWatch(remote, refusedRoot); refused.Success || !strings.Contains(protocol.Deref(refused.Error), "authenticated") {
		t.Fatalf("an unauthenticated client watched an explicit root: %+v (%s)", refused, protocol.Deref(refused.Error))
	}
	if omitted := fsAskWatch(remote, ""); !omitted.Success || protocol.Deref(omitted.Root) != notebookRoot {
		t.Fatalf("an unauthenticated client could not watch the notebook root: %+v (%s)", omitted, protocol.Deref(omitted.Error))
	}

	fsWriteFile(t, filepath.Join(refusedRoot, "unwatched.txt"), []byte("x"))
	fsMustWatch(t, app, refusedRoot)
	fsAwaitLaterChange(t, app, refusedRoot)
	if heard := fsChangesHeardByNow(remote, refusedRoot); heard != 0 {
		t.Fatalf("the refused root was watched after all: the unauthenticated client heard %d changes", heard)
	}
}

func newFsWorldWithAFolderBesideIt(t *testing.T) (*world, string) {
	t.Helper()
	t.Setenv("ATTN_BROWSER_HOST_TOKEN", "fs-browser-host-token")
	w := &world{World: setWorldEnv(t, testworld.PrepareInDataDirNamed(t, "data", ""))}
	beside := filepath.Dir(w.Dir)
	t.Setenv("ATTN_HARNESS_DATA_DIR", beside)
	folder, err := os.MkdirTemp(beside, filepath.Base(w.Dir)+"-folder-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(folder) })
	w.start()
	w.closeWatchWindows()
	return w, folder
}

func TestAFolderAnEditorWatchesGoesQuietWhileItIsAnotherProfilesNotebook(t *testing.T) {
	w, folder := newFsWorldWithAFolderBesideIt(t)
	setup := w.App()
	owner, browsing := createProfile(setup, "Owner"), createProfile(setup, "Browsing")
	ownerApp, browsingApp := w.AppOn(string(owner.ID)), pickerAppOn(w, string(browsing.ID))
	fsMustWatch(t, browsingApp, folder)
	for _, name := range []string{"one.txt", "let-go.txt"} {
		if watched := fsAskWatchFile(browsingApp, folder, name); !watched.Success {
			t.Fatalf("watching %s: %s", name, protocol.Deref(watched.Error))
		}
	}
	fsWriteFile(t, filepath.Join(folder, "before.txt"), []byte("x"))
	fsAwaitChanged(browsingApp, func(m protocol.FsChangedMessage) bool {
		return m.Root == folder && m.Origin == "external" && slices.Contains(m.Paths, "before.txt")
	})

	if saved := notebookSetting(ownerApp, "notebook.root", folder); !protocol.Deref(saved.Success) {
		t.Fatalf("setting Owner's Notebook folder: %s", protocol.Deref(saved.Error))
	}
	notebookEffectiveRoot(ownerApp, folder)
	taken := len(browsingApp.Log())
	if saved := fsAskWrite(ownerApp, "", "saved.txt", "saved in attn", ""); !saved.Success {
		t.Fatalf("Owner saving in its Notebook: %s", protocol.Deref(saved.Error))
	}
	fsWriteFile(t, filepath.Join(folder, "one.txt"), []byte("x"))
	fsAwaitChanged(ownerApp, func(m protocol.FsChangedMessage) bool {
		return m.Root == folder && m.Origin == "external" && slices.Contains(m.Paths, "one.txt")
	})
	fsWriteFile(t, filepath.Join(folder, "two.txt"), []byte("x"))
	fsAwaitChanged(ownerApp, func(m protocol.FsChangedMessage) bool {
		return m.Root == folder && m.Origin == "external" && slices.Contains(m.Paths, "two.txt")
	})
	letGo := fsRequest[protocol.FsUnwatchResultMessage](browsingApp, protocol.EventFsUnwatchResult, func(id *string) any {
		return protocol.FsUnwatchMessage{Cmd: protocol.CmdFsUnwatch, RequestID: id, Root: fsRoot(folder), Path: protocol.Ptr("let-go.txt")}
	})
	if !letGo.Success {
		t.Errorf("letting go of a file watched before the folder became a Notebook: %s", protocol.Deref(letGo.Error))
	}
	for _, raw := range browsingApp.Log()[taken:] {
		var changed protocol.FsChangedMessage
		if json.Unmarshal(raw, &changed) == nil && changed.Event == protocol.EventFsChanged && changed.Root == folder {
			t.Errorf("while the folder was Owner's Notebook the other profile's watch heard %v, want nothing", changed.Paths)
		}
	}

	if _, err := w.Client().SetSetting(client.SettingsCaller{Profile: string(owner.ID)}, "notebook.root", ""); err != nil {
		t.Fatalf("clearing Owner's Notebook folder from outside attn: %v", err)
	}
	notebookEffectiveRoot(ownerApp, fsNotebookRoot(t, w))
	fsWriteFile(t, filepath.Join(folder, "after-owner-left.txt"), []byte("x"))
	testworld.AwaitSince(browsingApp, taken, protocol.EventFsChanged, func(m protocol.FsChangedMessage) bool {
		return m.Root == folder && m.Origin == "external" && slices.Contains(m.Paths, "after-owner-left.txt")
	})
}

func TestAFolderAnEditorWatchesStillTellsItsOwnSavesApartWhenItBecomesItsProfilesNotebook(t *testing.T) {
	w, folder := newFsWorldWithAFolderBesideIt(t)
	app := pickerAppOn(w, string(createProfile(w.App(), "Owner").ID))
	fsMustWatch(t, app, folder)

	if saved := notebookSetting(app, "notebook.root", folder); !protocol.Deref(saved.Success) {
		t.Fatalf("setting the Notebook folder: %s", protocol.Deref(saved.Error))
	}
	notebookEffectiveRoot(app, folder)
	fsAskWrite(app, folder, "own.txt", "attn wrote this", "")
	fsAwaitChanged(app, func(m protocol.FsChangedMessage) bool {
		return m.Root == folder && m.Origin == "ui" && slices.Contains(m.Paths, "own.txt")
	})
	fsWriteFile(t, filepath.Join(folder, "sentinel.txt"), []byte("edited outside"))
	if external := fsAwaitChanged(app, func(m protocol.FsChangedMessage) bool {
		return m.Root == folder && m.Origin == "external" && (slices.Contains(m.Paths, "own.txt") || slices.Contains(m.Paths, "sentinel.txt"))
	}); slices.Contains(external.Paths, "own.txt") || !slices.Contains(external.Paths, "sentinel.txt") {
		t.Fatalf("the first external change was %v, want the outside edit without attn's own write", external.Paths)
	}
}

func TestANotebookViewHearsItsProfilesNewFolderAndNotTheOldOne(t *testing.T) {
	w, folder := newFsWorldWithAFolderBesideIt(t)
	app := w.App()
	previous := fsNotebookRoot(t, w)
	fsAskList(app, "", "")
	if saved := notebookSetting(app, "notebook.root", folder); !protocol.Deref(saved.Success) {
		t.Fatalf("repointing the Notebook folder: %s", protocol.Deref(saved.Error))
	}
	notebookEffectiveRoot(app, folder)
	if listed := fsAskList(app, "", ""); len(listed.Entries) != 0 {
		t.Fatalf("after repointing to an empty folder the Notebook lists %v", fsEntryPaths(listed.Entries))
	}

	fsWriteFile(t, filepath.Join(previous, "old.md"), []byte("# old\n"))
	fsWriteFile(t, filepath.Join(folder, "new.md"), []byte("# new\n"))
	fsAwaitChanged(app, func(m protocol.FsChangedMessage) bool {
		return m.Root == folder && m.Origin == "external" && slices.Contains(m.Paths, "new.md")
	})
	for _, event := range app.Log() {
		var changed protocol.FsChangedMessage
		if json.Unmarshal(event, &changed) == nil && changed.Event == protocol.EventFsChanged && slices.Contains(changed.Paths, "old.md") {
			t.Fatalf("an edit in the folder the profile left was still reported: %+v", changed)
		}
	}
}

func TestFsWatchSingleFileReportsOnlyNamedFileRejectsNestedAndAvoidsDuplicates(t *testing.T) {
	w := newFsWorld(t)
	fileOnly, both := pickerApp(w), pickerApp(w)
	root := fsDir(t, "single-file")
	fsWriteFile(t, filepath.Join(root, "target.md"), []byte("initial\n"))
	fsWriteFile(t, filepath.Join(root, "sibling.md"), []byte("sibling\n"))
	fsWriteFile(t, filepath.Join(root, "nested", "deep.md"), []byte("deep\n"))

	nested := fsRequest[protocol.FsWatchResultMessage](fileOnly, protocol.EventFsWatchResult, func(id *string) any {
		return protocol.FsWatchMessage{Cmd: protocol.CmdFsWatch, RequestID: id, Root: fsRoot(root), Path: protocol.Ptr("nested/deep.md")}
	})
	if nested.Success {
		t.Fatalf("expected nested fs_watch path to be rejected, got %+v", nested)
	}

	watchFile := func(p *testworld.Peer, file string) {
		t.Helper()
		res := fsRequest[protocol.FsWatchResultMessage](p, protocol.EventFsWatchResult, func(id *string) any {
			return protocol.FsWatchMessage{Cmd: protocol.CmdFsWatch, RequestID: id, Root: fsRoot(root), Path: protocol.Ptr(file)}
		})
		if !res.Success || protocol.Deref(res.Root) != root {
			t.Fatalf("watching %s/%s = %+v", root, file, res)
		}
	}
	unwatchFile := func(p *testworld.Peer, file string) {
		t.Helper()
		res := fsRequest[protocol.FsUnwatchResultMessage](p, protocol.EventFsUnwatchResult, func(id *string) any {
			return protocol.FsUnwatchMessage{Cmd: protocol.CmdFsUnwatch, RequestID: id, Root: fsRoot(root), Path: protocol.Ptr(file)}
		})
		if !res.Success {
			t.Fatalf("unwatching %s/%s = %+v", root, file, res)
		}
	}

	watchFile(fileOnly, "target.md")
	fsMustWatch(t, both, root)
	watchFile(both, "target.md")
	fsAwaitLaterChange(t, both, root)
	sentToAllMark := len(both.Log())
	fsWriteFile(t, filepath.Join(root, "latest.txt"), []byte("latest"))
	testworld.AwaitSince(both, sentToAllMark, protocol.EventFsChanged, func(m protocol.FsChangedMessage) bool {
		return m.Root == root && slices.Contains(m.Paths, "latest.txt")
	})

	staging := fsDir(t, "staging")
	atomicReplace := func(name, body string) {
		t.Helper()
		tmp := filepath.Join(staging, name)
		fsWriteFile(t, tmp, []byte(body))
		if err := os.Rename(tmp, filepath.Join(root, name)); err != nil {
			t.Fatal(err)
		}
	}

	initialRead := fsAskRead(fileOnly, root, "target.md")
	if !initialRead.Success || initialRead.Result == nil {
		t.Fatalf("reading target.md = %+v", initialRead)
	}
	writeMark := len(fileOnly.Log())
	writeRes := fsAskWrite(fileOnly, root, "target.md", "ui save\n", initialRead.Result.Hash)
	if !writeRes.Success || writeRes.Result == nil || writeRes.Result.Conflict {
		t.Fatalf("writing target.md = %+v", writeRes)
	}
	testworld.AwaitSince(fileOnly, writeMark, protocol.EventFsChanged, func(m protocol.FsChangedMessage) bool {
		return m.Root == root && m.Origin == "ui" && slices.Equal(m.Paths, []string{"target.md"})
	})

	editMark := len(both.Log())
	fsWriteFile(t, filepath.Join(root, "sibling.md"), []byte("sibling edited\n"))
	fsWriteFile(t, filepath.Join(root, "nested", "deep.md"), []byte("deep edited\n"))
	testworld.AwaitSince(both, editMark, protocol.EventFsChanged, func(m protocol.FsChangedMessage) bool {
		return m.Root == root && m.Origin == "external" && slices.Contains(m.Paths, "sibling.md")
	})

	for _, raw := range fileOnly.Log()[writeMark:] {
		var changed protocol.FsChangedMessage
		if json.Unmarshal(raw, &changed) == nil && changed.Event == protocol.EventFsChanged && changed.Root == root && changed.Origin == "external" && slices.Contains(changed.Paths, "target.md") {
			t.Fatalf("UI write echoed as external change: %+v", changed)
		}
	}

	mark := len(fileOnly.Log())
	bothMark := len(both.Log())
	atomicReplace("target.md", "external target\n")
	ext := testworld.AwaitSince(fileOnly, mark, protocol.EventFsChanged, func(m protocol.FsChangedMessage) bool {
		return m.Root == root && m.Origin == "external"
	})
	if !slices.Equal(ext.Paths, []string{"target.md"}) {
		t.Fatalf("single-file watcher heard %v, want only [target.md]", ext.Paths)
	}
	for _, raw := range fileOnly.Log() {
		var changed protocol.FsChangedMessage
		if json.Unmarshal(raw, &changed) == nil && changed.Event == protocol.EventFsChanged && changed.Root == root {
			if slices.Contains(changed.Paths, "sibling.md") || slices.Contains(changed.Paths, "nested/deep.md") {
				t.Fatalf("single-file watcher unexpectedly heard unrelated file: %+v", changed)
			}
		}
	}

	atomicReplace("sentinel.md", "flush\n")
	testworld.AwaitSince(both, bothMark, protocol.EventFsChanged, func(m protocol.FsChangedMessage) bool {
		return m.Root == root && m.Origin == "external" && slices.Contains(m.Paths, "sentinel.md")
	})
	dupCount := 0
	for _, raw := range both.Log()[bothMark:] {
		var changed protocol.FsChangedMessage
		if json.Unmarshal(raw, &changed) == nil && changed.Event == protocol.EventFsChanged && changed.Root == root && changed.Origin == "external" && slices.Contains(changed.Paths, "target.md") {
			dupCount++
		}
	}
	if dupCount != 1 {
		t.Fatalf("client holding both root and file watches heard target.md %d times, want 1", dupCount)
	}

	if unwatched := fsAskUnwatch(both, root); !unwatched.Success {
		t.Fatalf("unwatching recursive root %s = %+v", root, unwatched)
	}
	downgradeMark := len(fileOnly.Log())
	atomicReplace("target.md", "after root unwatch\n")
	testworld.AwaitSince(fileOnly, downgradeMark, protocol.EventFsChanged, func(m protocol.FsChangedMessage) bool {
		return m.Root == root && m.Origin == "external" && slices.Equal(m.Paths, []string{"target.md"})
	})

	unwatchFile(fileOnly, "target.md")
	afterUnwatch := len(fileOnly.Log())
	bothAfterUnwatch := len(both.Log())
	atomicReplace("target.md", "after unwatch\n")
	testworld.AwaitSince(both, bothAfterUnwatch, protocol.EventFsChanged, func(m protocol.FsChangedMessage) bool {
		return m.Root == root && m.Origin == "external" && slices.Equal(m.Paths, []string{"target.md"})
	})
	fsAskList(fileOnly, "", "")
	for _, raw := range fileOnly.Log()[afterUnwatch:] {
		var changed protocol.FsChangedMessage
		if json.Unmarshal(raw, &changed) == nil && changed.Event == protocol.EventFsChanged && changed.Root == root {
			t.Fatalf("unwatched client still heard %+v", changed)
		}
	}
	unwatchFile(both, "target.md")
}

func TestFsUnwatchDropsRefAfterFolderBecomesClientsNotebookRoot(t *testing.T) {
	w, folder := newFsWorldWithAFolderBesideIt(t)
	app := pickerApp(w)
	fsWriteFile(t, filepath.Join(folder, "note.md"), []byte("v1\n"))
	watched := fsRequest[protocol.FsWatchResultMessage](app, protocol.EventFsWatchResult, func(id *string) any {
		return protocol.FsWatchMessage{Cmd: protocol.CmdFsWatch, RequestID: id, Root: fsRoot(folder), Path: protocol.Ptr("note.md")}
	})
	if !watched.Success {
		t.Fatalf("watching %s/note.md = %+v", folder, watched)
	}
	if saved := notebookSetting(app, "notebook.root", folder); !protocol.Deref(saved.Success) {
		t.Fatalf("setting notebook.root: %s", protocol.Deref(saved.Error))
	}
	notebookEffectiveRoot(app, folder)
	unwatched := fsRequest[protocol.FsUnwatchResultMessage](app, protocol.EventFsUnwatchResult, func(id *string) any {
		return protocol.FsUnwatchMessage{Cmd: protocol.CmdFsUnwatch, RequestID: id, Root: fsRoot(folder), Path: protocol.Ptr("note.md")}
	})
	if !unwatched.Success {
		t.Fatalf("unwatching %s/note.md = %+v", folder, unwatched)
	}
	if saved := notebookSetting(app, "notebook.root", ""); !protocol.Deref(saved.Success) {
		t.Fatalf("clearing notebook.root: %s", protocol.Deref(saved.Error))
	}
	defaultRoot := fsNotebookRoot(t, w)
	notebookEffectiveRoot(app, defaultRoot)
	fsAskList(app, "", "")
	mark := len(app.Log())
	fsWriteFile(t, filepath.Join(folder, "note.md"), []byte("v2\n"))
	fsWriteFile(t, filepath.Join(defaultRoot, "sentinel.md"), []byte("s\n"))
	testworld.AwaitSince(app, mark, protocol.EventFsChanged, func(m protocol.FsChangedMessage) bool {
		return m.Root == defaultRoot && slices.Contains(m.Paths, "sentinel.md")
	})
	for _, raw := range app.Log()[mark:] {
		var changed protocol.FsChangedMessage
		if json.Unmarshal(raw, &changed) == nil && changed.Event == protocol.EventFsChanged && changed.Root == folder {
			t.Fatalf("leaked fs_watch still delivered %+v after unwatch and notebook.root change", changed)
		}
	}
}
