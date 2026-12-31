package daemon_test

import (
	"encoding/json"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func readDocumentAs(app *testworld.Peer, path string) protocol.TileDocumentReadResultMessage {
	id := uuid.NewString()
	return testworld.Request(app, protocol.TileDocumentReadMessage{Cmd: protocol.CmdTileDocumentRead, ProfileID: protocol.ProfileID(app.SelectedProfile()), Path: path, RequestID: &id},
		protocol.EventTileDocumentReadResult, func(r protocol.TileDocumentReadResultMessage) bool { return protocol.Deref(r.RequestID) == id })
}

func TestADocumentOfAnAutomationsCheckoutOpensInItsProfileAloneAlsoOnceItsAgentClosed(t *testing.T) {
	r := newAutomationReviewWorld(t)
	applyAutomation(t, r.cli, automationReviewSpec("manual-review", "manual", automationReviewOverride(r.clone)))
	run, err := r.cli.AutomationRun(2, "documents", automationReviewInput(51, commitFile(t, r.clone, "README.md", "# shop\n")))
	if err != nil {
		t.Fatal(err)
	}
	session := protocol.Deref(run.SessionID)
	r.w.Launched(string(session))
	readme := filepath.Join(r.w.Dir, "automation", "worktrees", string(session), "shop", "README.md")
	app := r.w.TrustedApp()
	other := r.w.TrustedApp(string(createProfile(app, "Other").ID))
	check := func(when string) {
		t.Helper()
		if read := readDocumentAs(app, readme); !read.Success || protocol.Deref(read.Content) != "# shop\n" {
			t.Errorf("%s, the checkout's README read as %q (%s), want its text", when, protocol.Deref(read.Content), protocol.Deref(read.Error))
		}
		if read := readDocumentAs(other, readme); read.Success {
			t.Errorf("%s, another profile read the checkout's README", when)
		}
	}
	check("while its agent runs")
	if err := r.cli.Unregister(session); err != nil {
		t.Fatal(err)
	}
	check("once its agent closed")
}

func otherProfilesNotebook(t *testing.T, w *world, app *testworld.Peer) string {
	t.Helper()
	folder := w.Path("side-notebook")
	setSetting(t, w.TrustedApp(string(createProfile(app, "Other").ID)), "notebook.root", folder)
	return folder
}

func TestASavedMarkdownTileOfAFileItMayNoLongerReadSaysWhyAndCloses(t *testing.T) {
	w := newWorld(t)
	app := w.TrustedApp()
	note := filepath.Join(otherProfilesNotebook(t, w, app), "note.md")
	writeFileAt(t, note, []byte("# held\n"))
	params, err := json.Marshal(map[string]string{"path": note})
	if err != nil {
		t.Fatal(err)
	}
	desktop := app.Initial.Profiles[slices.IndexFunc(app.Initial.Profiles, func(p protocol.Profile) bool { return string(p.ID) == app.SelectedProfile() })].CurrentDesktopID
	docked := testworld.Request(app, protocol.DesktopDockTileMessage{
		Cmd: protocol.CmdDesktopDockTile, RequestID: "dock", DesktopID: desktop, Edge: protocol.LayoutDockEdgeRight,
		TileID: "tile-note", TileKind: "markdown", TileParams: protocol.Ptr(string(params)),
	}, protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool { return r.RequestID == "dock" })
	if !docked.Success {
		t.Fatalf("docking the tile: %s", protocol.Deref(docked.Error))
	}
	told := testworld.Await(app, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool { return m.TileID == "tile-note" })
	if told.Content != "" || !strings.Contains(protocol.Deref(told.Error), "another profile's Notebook") || strings.Contains(protocol.Deref(told.Error), "Other") {
		t.Errorf("the tile was told of %q %q, want why it shows nothing", told.Content, protocol.Deref(told.Error))
	}
	closed := testworld.Request(app, protocol.DesktopRemoveLeafMessage{Cmd: protocol.CmdDesktopRemoveLeaf, RequestID: "close", DesktopID: desktop, LeafID: "tile-note"},
		protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool { return r.RequestID == "close" })
	if !closed.Success {
		t.Errorf("closing the tile: %s", protocol.Deref(closed.Error))
	}
}

func TestAReviewInAnotherProfilesNotebookAnswersNothing(t *testing.T) {
	w := newWorld(t)
	app := w.TrustedApp()
	notebook := otherProfilesNotebook(t, w, app)
	document := filepath.Join(notebook, "review.md")
	writeFileAt(t, document, []byte("---\nattn: review\nrepository: "+t.TempDir()+"\n---\n# held\n"))
	const why = "another profile's Notebook"
	if got := requestReviewFile(app, document, "a.go"); got.Success || !strings.Contains(protocol.Deref(got.Error), why) {
		t.Errorf("review_file answered success=%v %q, want %q", got.Success, protocol.Deref(got.Error), why)
	}
	if got := requestReviewSearch(app, document, "a"); got.Success || !strings.Contains(protocol.Deref(got.Error), why) {
		t.Errorf("review_search answered success=%v %q, want %q", got.Success, protocol.Deref(got.Error), why)
	}
}
