package daemon_test

import (
	"encoding/json"
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestOpeningANotebookNoteDefaultsToReadModeHonorsModeFlagAndKeepsUserMode(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	writer := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	other := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	agent := func(session string) agentToolsCaller {
		return agentToolsCaller{w: w, bearer: terminalCredential(t, w, app.Terminal(session))}
	}
	root := fsNotebookRoot(t, w)
	note := filepath.Join(root, "writing-inbox", "launch-post.md")
	review := filepath.Join(root, "writing-inbox", "review.md")
	fsWriteFile(t, note, []byte("# A title\n\nBody line.\n"))
	fsWriteFile(t, review, []byte("---\nattn: review\n---\n# A change\n"))

	open := func(session, path, mode string) {
		t.Helper()
		args := map[string]any{"path": path}
		if mode != "" {
			args["mode"] = mode
		}
		opened := narrowed[protocol.OpenResult](t, agent(session).mustCall(t, "open", args).StructuredContent)
		if opened.Opened != path {
			t.Fatalf("open of %s (%q) from %s = %+v", path, mode, session, opened)
		}
	}
	markdownTiles := func() []layoutNode {
		var found []layoutNode
		for _, tile := range desktopTree(t, currentDesktop(t, w)).tiles() {
			if tile.TileKind == "markdown" {
				found = append(found, tile)
			}
		}
		return found
	}
	notebookTiles := func() []layoutNode {
		var found []layoutNode
		for _, tile := range desktopTree(t, currentDesktop(t, w)).tiles() {
			if tile.TileKind == "notebook" {
				found = append(found, tile)
			}
		}
		return found
	}
	assertEditParams := func(raw, wantPath string) {
		t.Helper()
		var parsed struct {
			Path string `json:"path"`
			Mode string `json:"mode"`
		}
		if err := json.Unmarshal([]byte(raw), &parsed); err != nil || parsed.Path != wantPath || parsed.Mode != "edit" {
			t.Fatalf("tile_params = %q, want JSON path=%q mode=\"edit\" (err=%v)", raw, wantPath, err)
		}
	}

	open(writer, note, "")
	if got := notebookTiles(); len(got) != 0 {
		t.Fatalf("default open hijacked into notebook tiles: %+v", got)
	}
	got := markdownTiles()
	if len(got) != 1 || got[0].TileParams != note || got[0].TileSessionID != writer {
		t.Fatalf("after default open, markdown tiles = %+v, want read-mode %s bound to %s", got, note, writer)
	}

	open(writer, note, "edit")
	got = markdownTiles()
	if len(got) != 1 || got[0].TileSessionID != writer {
		t.Fatalf("after mode=edit, markdown tiles = %+v, want bound to %s", got, writer)
	}
	assertEditParams(got[0].TileParams, note)

	open(other, note, "")
	got = markdownTiles()
	if len(got) != 1 || got[0].TileSessionID != other {
		t.Fatalf("re-open without mode should keep edit mode and rebind to %s, got %+v", other, got)
	}
	assertEditParams(got[0].TileParams, note)

	open(other, note, "read")
	got = markdownTiles()
	if len(got) != 1 || got[0].TileParams != note {
		t.Fatalf("after mode=read, markdown tiles = %+v, want read-mode %s", got, note)
	}

	open(writer, review, "edit")
	var reviewTiles []layoutNode
	for _, tile := range markdownTiles() {
		if tile.TileParams == review {
			reviewTiles = append(reviewTiles, tile)
		}
	}
	if len(reviewTiles) != 1 {
		t.Fatalf("review document opened with mode=edit should stay in read mode, got %+v", markdownTiles())
	}

	reviewEditParams, _ := json.Marshal(map[string]string{"path": review, "mode": "edit"})
	reviewUpdate := testworld.Request(app, protocol.DesktopUpdateTileMessage{
		Cmd:        protocol.CmdDesktopUpdateTile,
		RequestID:  "upd-review-edit",
		DesktopID:  currentDesktop(t, w).ID,
		TileID:     reviewTiles[0].TileID,
		TileParams: protocol.Ptr(string(reviewEditParams)),
	}, protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool {
		return r.RequestID == "upd-review-edit"
	})
	if reviewUpdate.Success {
		t.Fatalf("desktop_update_tile allowed mode=edit on a review document: %+v", reviewUpdate)
	}

	invalidMode := testworld.Request(app, protocol.OpenMarkdownMessage{
		Cmd:       protocol.CmdOpenMarkdown,
		RequestID: protocol.Ptr("open-bad-mode"),
		Path:      note,
		Mode:      protocol.Ptr(protocol.MarkdownTileMode("bogus")),
	}, protocol.EventOpenMarkdownResult, func(r protocol.OpenMarkdownResultMessage) bool {
		return protocol.Deref(r.RequestID) == "open-bad-mode"
	})
	if invalidMode.Success {
		t.Fatalf("open_markdown accepted invalid mode: %+v", invalidMode)
	}

	edited := filepath.Join(root, "knowledge", "areas", "recents.md")
	fsWriteFile(t, edited, []byte("old words\n"))
	agent(writer).mustCall(t, "notebook_edit", map[string]any{"path": edited, "old": "old", "new": "new"})
	agent(writer).mustCall(t, "journal_append", map[string]any{"text": "Logged entry.", "date": "2026-12-07"})
	journal := filepath.Join(root, "journal", "2026-12-07.md")
	recents := testworld.Request(app, protocol.RecentFilesMessage{Cmd: protocol.CmdRecentFiles, RequestID: protocol.Ptr("rf-nb")}, protocol.EventRecentFilesResult, func(r protocol.RecentFilesResultMessage) bool {
		return r.RequestID == "rf-nb"
	})
	byPath := map[string]protocol.FileActivity{}
	for _, f := range recents.Files {
		byPath[f.Path] = f
	}
	for _, want := range []string{edited, journal} {
		gotFile, ok := byPath[want]
		if !ok {
			t.Fatalf("recent_files missing %s: %+v", want, recents.Files)
		}
		if gotFile.Source != "edited" || string(protocol.Deref(gotFile.SessionID)) != writer {
			t.Fatalf("recent_files[%s] = %+v, want source=edited session=%s", want, gotFile, writer)
		}
	}
}
