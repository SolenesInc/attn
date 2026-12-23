package main_test

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// editorFile is a text file on an outpost, as an editor tile of the app reads and saves it.
type editorFile struct {
	app        *testworld.Peer
	host, path string
}

func (f editorFile) read() protocol.TileDocumentReadResultMessage {
	id := uuid.NewString()
	return testworld.Request(f.app, protocol.TileDocumentReadMessage{
		Cmd: protocol.CmdTileDocumentRead, RequestID: &id, Host: &f.host, Path: f.path, ProfileID: f.app.Initial.SelectedProfileID,
	}, protocol.EventTileDocumentReadResult, func(r protocol.TileDocumentReadResultMessage) bool { return protocol.Deref(r.RequestID) == id })
}

func (f editorFile) save(content, over string) protocol.TileDocumentWriteResultMessage {
	id := uuid.NewString()
	return testworld.Request(f.app, protocol.TileDocumentWriteMessage{
		Cmd: protocol.CmdTileDocumentWrite, RequestID: &id, Host: &f.host, Path: f.path, ProfileID: f.app.Initial.SelectedProfileID,
		Content: content, BaseHash: protocol.Ptr(notebook.Hash([]byte(over))),
	}, protocol.EventTileDocumentWriteResult, func(r protocol.TileDocumentWriteResultMessage) bool {
		return protocol.Deref(r.RequestID) == id
	})
}

func requireContent(t *testing.T, path, want string) {
	t.Helper()
	if got, err := os.ReadFile(path); err != nil || string(got) != want {
		t.Fatalf("%s holds %.80q (%v), want %.80q", path, got, err, want)
	}
}

func TestAnEditorTileSavesOnTheFilesOwnMachineAndNeverOverAChangeItDidNotSee(t *testing.T) {
	t.Parallel()
	pair := preparedPair(t)
	pair.Start()
	app, shop := pair.Home.TrustedApp(), t.TempDir()
	box := editorFile{app, pair.Host, filepath.Join(shop, "box.go")}
	writeAskFile(t, box.path, "package box\n")
	request := uuid.NewString()
	docked := testworld.Request(app, protocol.DesktopDockTileMessage{
		Cmd: protocol.CmdDesktopDockTile, RequestID: request, DesktopID: app.Initial.Profiles[0].CurrentDesktopID, Edge: protocol.LayoutDockEdgeRight,
		TileID: "tile-box", TileKind: "notebook", TileParams: protocol.Ptr(`{"host":"` + pair.Host + `","root":"` + shop + `","path":"box.go"}`),
	}, protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool { return r.RequestID == request })
	if !docked.Success {
		t.Fatalf("docking the editor tile: %s", protocol.Deref(docked.Error))
	}
	awaitShown := func(content string) {
		t.Helper()
		shown := awaitOutpostTileContent(app, pair.Host, content)
		if shown.TileKind != "notebook" || shown.TileID != "tile-box" || shown.Path != box.path || protocol.Deref(shown.Hash) != notebook.Hash([]byte(content)) {
			t.Fatalf("the tile was told of %+v, want %s in the editor tile", shown, box.path)
		}
	}
	awaitShown("package box\n")

	if saved := box.save("package box // mine\n", "package box\n"); !saved.Success || protocol.Deref(saved.Conflict) {
		t.Fatalf("saving answered %+v (%s)", saved, protocol.Deref(saved.Error))
	}
	requireContent(t, box.path, "package box // mine\n")
	awaitShown("package box // mine\n")

	writeAskFile(t, box.path, "package box // the agent's\n")
	stale := box.save("package box // mine again\n", "package box // mine\n")
	if !protocol.Deref(stale.Conflict) || protocol.Deref(stale.CurrentHash) != notebook.Hash([]byte("package box // the agent's\n")) {
		t.Errorf("saving over the agent's change answered %+v, want a conflict with the agent's file", stale)
	}
	requireContent(t, box.path, "package box // the agent's\n")
	pair.Outpost.FirePending(daemon.TileDocumentPollTimer)
	awaitShown("package box // the agent's\n")
}

func TestAnEditorTileTakesALargeSourceAndRefusesWhatASaveWouldDamage(t *testing.T) {
	t.Parallel()
	pair := preparedPair(t)
	pair.Start()
	app, shop := pair.Home.TrustedApp(), t.TempDir()
	const limit = 2 << 20
	for name, file := range map[string]struct {
		content string
		text    bool
		refused string
	}{
		"largest.go": {strings.Repeat("<", limit), true, ""},
		"larger.go":  {strings.Repeat("a", limit+1), true, "too large"},
		"latin1.go":  {strings.Repeat("a", 64<<10) + "caf\xe9", true, "not UTF-8"},
		"binary.go":  {"\x7fELF\x00", false, ""},
		"cut.go":     {strings.Repeat("a", 8<<10-1) + "é", true, ""},
	} {
		at := editorFile{app, pair.Host, filepath.Join(shop, name)}
		writeAskFile(t, at.path, file.content)
		if opened := testworld.OpenFile(app, testworld.PathOn(pair.Host, at.path)); !opened.Success || opened.File.Text != file.text {
			t.Errorf("%s opened as %+v (%s), want text=%v", name, opened.File, protocol.Deref(opened.Error), file.text)
		}
		if !file.text {
			continue
		}
		read := at.read()
		if file.refused != "" {
			if read.Success || !strings.Contains(protocol.Deref(read.Error), file.refused) {
				t.Errorf("%s read with success=%v %q, want it refused as %s", name, read.Success, protocol.Deref(read.Error), file.refused)
			}
			continue
		}
		if !read.Success || protocol.Deref(read.Content) != file.content {
			t.Errorf("%s read %d bytes (%s), want its %d", name, len(protocol.Deref(read.Content)), protocol.Deref(read.Error), len(file.content))
		}
		changed := ">" + file.content[1:]
		if saved := at.save(changed, file.content); !saved.Success || protocol.Deref(saved.Conflict) {
			t.Errorf("saving %s: %s", name, protocol.Deref(saved.Error))
		}
		requireContent(t, at.path, changed)
	}
	grown := editorFile{app, pair.Host, filepath.Join(shop, "grown.go")}
	writeAskFile(t, grown.path, "package grown\n")
	if saved := grown.save(strings.Repeat("a", limit+1), "package grown\n"); saved.Success || !strings.Contains(protocol.Deref(saved.Error), "too large") {
		t.Errorf("saving more than an editor tile reads answered success=%v %q, want it refused", saved.Success, protocol.Deref(saved.Error))
	}
	requireContent(t, grown.path, "package grown\n")
}

func TestAnEditorTileNeitherReadsNorWritesAttnsOwnFilesOrAnotherProfilesNotebook(t *testing.T) {
	t.Parallel()
	pair := preparedPair(t)
	pair.Outpost.Start()
	pair.Home.Start()
	created := testworld.Request(pair.Home.App(), protocol.ProfileCreateMessage{Cmd: protocol.CmdProfileCreate, RequestID: "side", Name: "Side"}, protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool { return r.RequestID == "side" })
	if !created.Success {
		t.Fatalf("create Side: %+v", created)
	}
	requireStdout(t, pair.Home.Attn("settings", "set", "notebook.root", filepath.Join(pair.Home.Dir, "side-notebook"), "--profile", "Side"))
	pair.Connect()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	apps := map[string]*testworld.Peer{"Default": pair.Home.TrustedApp(), "Side": pair.Home.TrustedApp(created.Profile.ID)}

	kept := filepath.Join(pair.Outpost.Dir, "kept.go")
	leads := filepath.Join(t.TempDir(), "leads.go")
	brought := broughtTo(t, apps["Default"], testworld.PathOn("", writtenGo(t, "sent.go")), &pair.Host)
	if err := os.Symlink(kept, leads); err != nil {
		t.Fatal(err)
	}
	writeAskFile(t, kept, "package kept\n")
	refuse := func(asking, path, holds string, reads bool, why string) {
		t.Helper()
		at := editorFile{apps[asking], pair.Host, path}
		if read := at.read(); read.Success != reads || !reads && !strings.Contains(protocol.Deref(read.Error), why) {
			t.Errorf("%s reading %s answered success=%v %q, want %v %q", asking, path, read.Success, protocol.Deref(read.Error), reads, why)
		}
		if saved := at.save("package changed\n", holds); saved.Success || !strings.Contains(protocol.Deref(saved.Error), why) {
			t.Errorf("%s saving %s answered success=%v %q, want it refused: %q", asking, path, saved.Success, protocol.Deref(saved.Error), why)
		}
		requireContent(t, path, holds)
	}
	refuse("Default", kept, "package kept\n", false, "")
	refuse("Default", leads, "package kept\n", false, "")
	refuse("Default", brought, "package sent\n", true, "")
	for _, owner := range []string{"Default", "Side"} {
		seed := plant(t, pair.Home, owner+" script", "--profile", owner)
		copied := filepath.Join(reportedCopy(t, pair.Outpost, seed.ID, "--profile", owner), "script.go")
		writeFileAt(t, copied, "package "+owner+"\n")
		for asking, app := range apps {
			if asking != owner {
				refuse(asking, copied, "package "+owner+"\n", false, "another profile's Notebook")
				through := filepath.Join(t.TempDir(), "script.go")
				if err := os.Symlink(copied, through); err != nil {
					t.Fatal(err)
				}
				refuse(asking, through, "package "+owner+"\n", false, "another profile's Notebook")
				continue
			}
			if read := (editorFile{app, pair.Host, copied}).read(); !read.Success {
				t.Errorf("%s reading its own Notebook's copy: %s", owner, protocol.Deref(read.Error))
			}
		}
	}

	id := uuid.NewString()
	asOther := testworld.Request(apps["Default"], protocol.TileDocumentReadMessage{Cmd: protocol.CmdTileDocumentRead, RequestID: &id, Host: &pair.Host, Path: kept, ProfileID: &created.Profile.ID},
		protocol.EventTileDocumentReadResult, func(r protocol.TileDocumentReadResultMessage) bool { return protocol.Deref(r.RequestID) == id })
	if asOther.Success || !strings.Contains(protocol.Deref(asOther.Error), "another profile") {
		t.Errorf("reading as a profile the app does not show answered success=%v %q, want it refused", asOther.Success, protocol.Deref(asOther.Error))
	}
}

func writtenGo(t *testing.T, name string) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), name)
	writeAskFile(t, path, "package sent\n")
	return path
}
