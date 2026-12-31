package daemon_test

import (
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const (
	otherProfileName     = "Zephyr"
	otherProfilesRefusal = "is in another profile's Notebook"
)

type twoNotebooks struct {
	w                *world
	owner, browsing  *testworld.Peer
	beside, notebook string
}

func newTwoNotebooks(t *testing.T) twoNotebooks {
	t.Helper()
	w, beside := newFsWorldWithAFolderBesideIt(t)
	setup := w.App()
	owner, browsing := createProfile(setup, otherProfileName), createProfile(setup, "Browsing")
	at := twoNotebooks{w: w, owner: pickerAppOn(w, string(owner.ID)), browsing: pickerAppOn(w, string(browsing.ID)), beside: beside, notebook: filepath.Join(beside, "kept")}
	fsWriteFile(t, filepath.Join(at.notebook, "secret.md"), []byte("theirs"))
	fsWriteFile(t, filepath.Join(at.notebook, "deep", "secret.md"), []byte("theirs"))
	at.ownerTakes(t, at.notebook)
	return at
}

func (at twoNotebooks) ownerTakes(t *testing.T, folder string) {
	t.Helper()
	if saved := notebookSetting(at.owner, "notebook.root", folder); !protocol.Deref(saved.Success) {
		t.Fatalf("setting the other profile's Notebook folder: %s", protocol.Deref(saved.Error))
	}
	notebookEffectiveRoot(at.owner, folder)
}

func (at twoNotebooks) heardSince(mark int) []string {
	fsAskList(at.browsing, "", "")
	var heard []string
	for _, raw := range at.browsing.Log()[mark:] {
		var changed protocol.FsChangedMessage
		if json.Unmarshal(raw, &changed) == nil && changed.Event == protocol.EventFsChanged {
			for _, path := range changed.Paths {
				heard = append(heard, filepath.Join(changed.Root, path))
			}
		}
	}
	return heard
}

func fsLink(t *testing.T, target, link string) {
	t.Helper()
	if err := os.Symlink(target, link); err != nil {
		t.Fatal(err)
	}
}

func fsAskExistsIn(p *testworld.Peer, root, path string) protocol.FsExistsResultMessage {
	p.T.Helper()
	return fsRequest[protocol.FsExistsResultMessage](p, protocol.EventFsExistsResult, func(id *string) any {
		return protocol.FsExistsMessage{Cmd: protocol.CmdFsExists, RequestID: id, Path: path, Root: fsRoot(root)}
	})
}

func fsAskExistsMany(p *testworld.Peer, root string, paths ...string) protocol.FsExistsManyResultMessage {
	p.T.Helper()
	return fsRequest[protocol.FsExistsManyResultMessage](p, protocol.EventFsExistsManyResult, func(id *string) any {
		return protocol.FsExistsManyMessage{Cmd: protocol.CmdFsExistsMany, RequestID: id, Paths: paths, Root: fsRoot(root)}
	})
}

func fsAskWatchFile(p *testworld.Peer, root, path string) protocol.FsWatchResultMessage {
	p.T.Helper()
	return fsRequest[protocol.FsWatchResultMessage](p, protocol.EventFsWatchResult, func(id *string) any {
		return protocol.FsWatchMessage{Cmd: protocol.CmdFsWatch, RequestID: id, Root: fsRoot(root), Path: protocol.Ptr(path)}
	})
}

func refusedAsAnotherProfiles(t *testing.T, what string, success bool, refusal *string) {
	t.Helper()
	if said := protocol.Deref(refusal); success || !strings.Contains(said, otherProfilesRefusal) || strings.Contains(said, otherProfileName) {
		t.Errorf("%s = success %v, error %q; want a refusal that says it %s and does not name the profile", what, success, said, otherProfilesRefusal)
	}
}

func TestNoFileCommandReachesAFileInAnotherProfilesNotebook(t *testing.T) {
	at := newTwoNotebooks(t)
	links := fsDir(t, "links")
	fsLink(t, at.notebook, filepath.Join(links, "folder"))
	fsLink(t, at.notebook, filepath.Join(at.beside, "folder"))
	fsLink(t, filepath.Join(at.notebook, "secret.md"), filepath.Join(at.beside, "one.md"))

	for _, way := range []struct{ name, root, path string }{
		{"its own folder", at.notebook, "secret.md"},
		{"a folder inside it", filepath.Join(at.notebook, "deep"), "secret.md"},
		{"a parent folder", at.beside, "kept/secret.md"},
		{"a link to it as the root", filepath.Join(links, "folder"), "secret.md"},
		{"a link to it under the root", at.beside, "folder/secret.md"},
	} {
		t.Run(way.name, func(t *testing.T) {
			for _, theirs := range []string{"secret.md", "deep/secret.md"} {
				fsWriteFile(t, filepath.Join(at.notebook, theirs), []byte("theirs"))
			}
			planted := []string{filepath.Join(at.notebook, "planted.md"), filepath.Join(at.notebook, "deep", "planted.md")}
			for _, path := range planted {
				_ = os.Remove(path)
			}
			there := fsAskRead(at.owner, way.root, way.path)
			if !there.Success || there.Result.Content != "theirs" {
				t.Fatalf("the profile whose Notebook it is reads %+v (%s), want its own file", there.Result, protocol.Deref(there.Error))
			}
			read := fsAskRead(at.browsing, way.root, way.path)
			refusedAsAnotherProfiles(t, "reading", read.Success, read.Error)
			written := fsAskWrite(at.browsing, way.root, way.path, "overwritten", there.Result.Hash)
			refusedAsAnotherProfiles(t, "overwriting", written.Success, written.Error)
			created := fsAskWrite(at.browsing, way.root, filepath.Join(filepath.Dir(way.path), "planted.md"), "planted", "")
			refusedAsAnotherProfiles(t, "writing a new file", created.Success, created.Error)
			for _, path := range planted {
				if _, err := os.Stat(path); err == nil {
					t.Errorf("a refused write left %s", path)
				}
			}
			refusesToOpen(t, at.browsing, testworld.NotebookFile(way.root, way.path), otherProfilesRefusal)

			for _, path := range []string{way.path, filepath.Join(filepath.Dir(way.path), "never-written.md")} {
				if exists := fsAskExistsIn(at.browsing, way.root, path); !exists.Success || exists.Result.Exists {
					t.Errorf("fs_exists of %s = %+v (%s), want the answer for a file that does not exist", path, exists.Result, protocol.Deref(exists.Error))
				}
			}
			many := fsAskExistsMany(at.browsing, way.root, way.path, "never-written.md")
			if want := []protocol.FsExistsResult{{Path: way.path}, {Path: "never-written.md"}}; !many.Success || !slices.Equal(many.Results, want) {
				t.Errorf("fs_exists_many = %+v (%s), want %+v", many.Results, protocol.Deref(many.Error), want)
			}
		})
	}

	for name, root := range map[string]string{"its own folder": at.notebook, "a folder inside it": filepath.Join(at.notebook, "deep"), "a link to it": filepath.Join(links, "folder")} {
		listed := fsAskList(at.browsing, root, "")
		refusedAsAnotherProfiles(t, "listing "+name, listed.Success, listed.Error)
		indexed := fsAskIndex(at.browsing, root)
		refusedAsAnotherProfiles(t, "indexing "+name, indexed.Success, indexed.Error)
		watched := fsAskWatch(at.browsing, root)
		refusedAsAnotherProfiles(t, "watching "+name, watched.Success, watched.Error)
	}
	for _, folder := range []string{"kept", "kept/deep", "folder"} {
		listed := fsAskList(at.browsing, at.beside, folder)
		refusedAsAnotherProfiles(t, "listing "+folder+" under a parent folder", listed.Success, listed.Error)
	}
	watched := fsAskWatchFile(at.browsing, at.beside, "one.md")
	refusedAsAnotherProfiles(t, "watching a link to a file in it", watched.Success, watched.Error)
	if content, err := os.ReadFile(filepath.Join(at.notebook, "secret.md")); err != nil || string(content) != "theirs" {
		t.Errorf("the other profile's file now reads %q (%v)", content, err)
	}
}

func TestAParentFolderShowsNothingOfAnotherProfilesNotebook(t *testing.T) {
	at := newTwoNotebooks(t)
	fsLink(t, at.notebook, filepath.Join(at.beside, "folder"))
	fsLink(t, filepath.Join(at.notebook, "secret.md"), filepath.Join(at.beside, "one.md"))
	fsWriteFile(t, filepath.Join(at.beside, "kept-elsewhere", "open.md"), []byte("ordinary"))
	fsWriteFile(t, filepath.Join(at.beside, "open.md"), []byte("ordinary"))

	names := func(app *testworld.Peer) []string {
		var names []string
		for _, entry := range fsAskList(app, at.beside, "").Entries {
			names = append(names, entry.Name)
		}
		return names
	}
	if got, want := names(at.browsing), []string{"kept-elsewhere", "open.md"}; !slices.Equal(got, want) {
		t.Errorf("listing the parent folder = %v, want %v", got, want)
	}
	if got := names(at.owner); !slices.Contains(got, "kept") {
		t.Errorf("the profile whose Notebook it is lists %v, want its own folder among them", got)
	}
	ordinary := []string{"kept-elsewhere/open.md", "open.md"}
	if indexed := fsAskIndex(at.browsing, at.beside); !indexed.Success || !slices.Equal(indexed.Files, ordinary) {
		t.Errorf("indexing the parent folder = %v (%s), want %v", indexed.Files, protocol.Deref(indexed.Error), ordinary)
	}

	fsWriteFile(t, filepath.Join(at.beside, "moved", "secret.md"), []byte("tracked before the folder became a link"))
	runGit(t, at.beside, "init", "-b", "main")
	runGit(t, at.beside, "add", "moved")
	if err := os.RemoveAll(filepath.Join(at.beside, "moved")); err != nil {
		t.Fatal(err)
	}
	fsLink(t, at.notebook, filepath.Join(at.beside, "moved"))
	if indexed := fsAskIndex(at.browsing, at.beside); !indexed.Success || !slices.Equal(indexed.Files, ordinary) {
		t.Errorf("indexing the parent folder as a repository = %v (%s), want %v", indexed.Files, protocol.Deref(indexed.Error), ordinary)
	}
	if indexed := fsAskIndex(at.owner, at.beside); !slices.Contains(indexed.Files, "kept/deep/secret.md") {
		t.Errorf("the profile whose Notebook it is indexes %v, want its own files among them", indexed.Files)
	}
}

func TestWatchingAParentFolderReportsNothingFromAnotherProfilesNotebook(t *testing.T) {
	at := newTwoNotebooks(t)
	fsMustWatch(t, at.browsing, at.beside)
	fsMustWatch(t, at.owner, at.beside)

	mark := len(at.browsing.Log())
	fsWriteFile(t, filepath.Join(at.notebook, "secret.md"), []byte("edited outside attn"))
	fsWriteFile(t, filepath.Join(at.notebook, "new", "secret.md"), []byte("new"))
	fsAwaitChanged(at.owner, func(m protocol.FsChangedMessage) bool {
		return m.Root == at.beside && slices.Contains(m.Paths, "kept/new/secret.md")
	})
	fsWriteFile(t, filepath.Join(at.beside, "open.md"), []byte("ordinary"))
	fsAwaitChanged(at.browsing, func(m protocol.FsChangedMessage) bool {
		return m.Root == at.beside && slices.Contains(m.Paths, "open.md")
	})
	if heard := at.heardSince(mark); slices.ContainsFunc(heard, func(path string) bool { return strings.HasPrefix(path, at.notebook) }) {
		t.Errorf("a watch of the parent folder heard %v, want nothing from %s", heard, at.notebook)
	}
}

func inspectForPicker(p *testworld.Peer, path string) protocol.InspectPathResultMessage {
	p.T.Helper()
	requestID := uuid.NewString()
	return testworld.Request(p, protocol.InspectPathMessage{Cmd: protocol.CmdInspectPath, Path: path, RequestID: protocol.Ptr(requestID)},
		protocol.EventInspectPathResult, func(r protocol.InspectPathResultMessage) bool { return protocol.Deref(r.RequestID) == requestID })
}

func TestBrowsingForAFileOrAFolderShowsNothingOfAnotherProfilesNotebook(t *testing.T) {
	at := newTwoNotebooks(t)
	fsLink(t, at.notebook, filepath.Join(at.beside, "folder"))
	fsWriteFile(t, filepath.Join(at.beside, "kept-elsewhere", "open.md"), []byte("ordinary"))
	fsWriteFile(t, filepath.Join(at.beside, "open.md"), []byte("ordinary"))
	documents := []string{"md"}

	for name, folder := range map[string]string{"its own folder": at.notebook, "a folder inside it": filepath.Join(at.notebook, "deep"), "a link to it": filepath.Join(at.beside, "folder")} {
		for asked, extensions := range map[string][]string{"files": documents, "folders": nil} {
			listed := browseForPicker(at.browsing, folder+"/", extensions)
			refusedAsAnotherProfiles(t, "browsing "+name+" for "+asked, listed.Success, listed.Error)
			if len(listed.Entries) != 0 || !protocol.Deref(listed.Refused) {
				t.Errorf("browsing %s for %s lists %v, marked refused: %v", name, asked, pickerEntryNames(listed.Entries), protocol.Deref(listed.Refused))
			}
		}
		for _, path := range []string{folder, filepath.Join(folder, "secret.md")} {
			inspected := inspectForPicker(at.browsing, path)
			refusedAsAnotherProfiles(t, "inspecting "+path, inspected.Success, inspected.Error)
			if inspected.Inspection != nil || !protocol.Deref(inspected.Refused) {
				t.Errorf("inspecting %s answers %+v, marked refused: %v", path, inspected.Inspection, protocol.Deref(inspected.Refused))
			}
		}
	}

	if gone := browseForPicker(at.browsing, at.beside+"/gone/", documents); gone.Success || protocol.Deref(gone.Refused) {
		t.Errorf("browsing a missing folder = success %v, marked refused: %v; want an ordinary failure", gone.Success, protocol.Deref(gone.Refused))
	}
	if got, want := pickerEntryNames(browseForPicker(at.browsing, at.beside+"/", documents).Entries), []string{"kept-elsewhere", "open.md"}; !slices.Equal(got, want) {
		t.Errorf("browsing the parent folder = %v, want %v", got, want)
	}
	if got := pickerEntryNames(browseForPicker(at.browsing, at.beside+"/kept", nil).Entries); !slices.Equal(got, []string{"kept-elsewhere"}) {
		t.Errorf("typing the start of its name lists %v, want only the ordinary folder", got)
	}
	if got, want := pickerEntryNames(browseForPicker(at.owner, at.notebook+"/", documents).Entries), []string{"deep", "secret.md"}; !slices.Equal(got, want) {
		t.Errorf("the profile whose Notebook it is browses %v, want %v", got, want)
	}
	if inspected := inspectForPicker(at.owner, at.notebook); !inspected.Success || !inspected.Inspection.IsDirectory {
		t.Errorf("the profile whose Notebook it is inspects it as %+v (%s)", inspected.Inspection, protocol.Deref(inspected.Error))
	}
}

func TestAnotherProfilesNotebookIsRefusedInAnyLetterCaseItsDiskAccepts(t *testing.T) {
	at := newTwoNotebooks(t)
	shouted := filepath.Join(at.beside, "KEPT")
	if _, err := os.Stat(shouted); err != nil {
		t.Skip("this disk tells letter case apart")
	}
	fsWriteFile(t, filepath.Join(at.beside, "open.md"), []byte("ordinary"))

	for _, set := range []string{at.notebook, shouted} {
		at.ownerTakes(t, set)
		for _, asked := range []string{at.notebook, shouted} {
			what := asked + " while the Notebook is set as " + set
			read := fsAskRead(at.browsing, asked, "secret.md")
			refusedAsAnotherProfiles(t, "reading in "+what, read.Success, read.Error)
			created := fsAskWrite(at.browsing, asked, "planted.md", "planted", "")
			refusedAsAnotherProfiles(t, "writing in "+what, created.Success, created.Error)
			listed := browseForPicker(at.browsing, asked+"/", nil)
			refusedAsAnotherProfiles(t, "browsing "+what, listed.Success, listed.Error)
		}
		for _, list := range [][]string{fsAskIndex(at.browsing, at.beside).Files, pickerEntryNames(browseForPicker(at.browsing, at.beside+"/", []string{"md"}).Entries)} {
			if !slices.Equal(list, []string{"open.md"}) {
				t.Errorf("the parent folder shows %v while the Notebook is set as %s, want only open.md", list, set)
			}
		}
	}
}

func fsAskSaveMadeIn(p *testworld.Peer, profileID, root, path, content, over string) protocol.FsWriteResultMessage {
	p.T.Helper()
	return fsRequest[protocol.FsWriteResultMessage](p, protocol.EventFsWriteResult, func(id *string) any {
		return protocol.FsWriteMessage{Cmd: protocol.CmdFsWrite, RequestID: id, Path: path, Content: content, Root: fsRoot(root), BaseHash: protocol.Ptr(notebook.Hash([]byte(over))), ProfileID: protocol.Ptr(protocol.ProfileID(profileID))}
	})
}

func TestASaveNamedForTheProfileItWasMadeInIsWrittenWhileTheAppShowsAnother(t *testing.T) {
	at := newTwoNotebooks(t)
	madeIn, shown := at.owner.SelectedProfile(), at.browsing.SelectedProfile()
	third := filepath.Join(at.beside, "third")
	fsWriteFile(t, filepath.Join(third, "secret.md"), []byte("theirs"))
	setSetting(t, pickerAppOn(at.w, string(createProfile(at.w.App(), "Third").ID)), "notebook.root", third)
	app := at.owner
	selectProfile(app, shown)

	holds := func(folder, want string) {
		t.Helper()
		if content, err := os.ReadFile(filepath.Join(folder, "secret.md")); err != nil || string(content) != want {
			t.Errorf("%s holds %q (%v), want %q", folder, content, err, want)
		}
	}
	if saved := fsAskSaveMadeIn(app, madeIn, at.notebook, "secret.md", "edited", "theirs"); !saved.Success || saved.Result.Conflict {
		t.Errorf("a save by folder = %+v (%s), want it written", saved.Result, protocol.Deref(saved.Error))
	}
	holds(at.notebook, "edited")
	if saved := fsAskSaveMadeIn(app, madeIn, "", "secret.md", "edited again", "edited"); !saved.Success || saved.Result.Conflict {
		t.Errorf("a save that names no folder = %+v (%s), want it in the Notebook of the profile it names", saved.Result, protocol.Deref(saved.Error))
	}
	holds(at.notebook, "edited again")

	intoShown := fsAskSaveMadeIn(app, shown, at.notebook, "secret.md", "overwritten", "edited again")
	refusedAsAnotherProfiles(t, "a save named for the profile the app shows", intoShown.Success, intoShown.Error)
	intoThird := fsAskSaveMadeIn(app, madeIn, third, "secret.md", "overwritten", "theirs")
	refusedAsAnotherProfiles(t, "a save into a third profile's Notebook", intoThird.Success, intoThird.Error)
	read := fsAskRead(app, at.notebook, "secret.md")
	refusedAsAnotherProfiles(t, "a read after the switch", read.Success, read.Error)
	untrusted := fsAskSaveMadeIn(at.w.App(), madeIn, "", "secret.md", "overwritten", "edited again")
	if untrusted.Success || !strings.Contains(protocol.Deref(untrusted.Error), "authenticated attn app") {
		t.Errorf("a save by a client that is not the app = success %v, error %q, want it refused", untrusted.Success, protocol.Deref(untrusted.Error))
	}
	holds(at.notebook, "edited again")
	holds(third, "theirs")
}
