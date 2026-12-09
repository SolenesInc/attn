package daemon_test

import (
	"context"
	"encoding/json"
	"path/filepath"
	"strings"
	"testing"

	"golang.org/x/crypto/ssh"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/daemon"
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

func TestRecentFilesIsolatesProfilesAfterSessionUnregistersAndPreservesSharedFileRows(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	setup := w.App()
	profA := createProfile(setup, "Alpha")
	profB := createProfile(setup, "Beta")
	appA := w.AppOn(profA.ID)
	appB := w.AppOn(profB.ID)

	sessionA := w.Spawn(appA, fakeagent.Claude, w.Path("shop"))
	shared := w.Path("shop", "shared.md")
	onlyA := w.Path("shop", "only-a.md")
	fsWriteFile(t, shared, []byte("# Shared\n"))
	fsWriteFile(t, onlyA, []byte("# Only A\n"))

	callerA := agentToolsCaller{w: w, bearer: terminalCredential(t, w, appA.Terminal(sessionA))}
	callerA.mustCall(t, "open", map[string]any{"path": onlyA})
	callerA.mustCall(t, "open", map[string]any{"path": shared})
	callerA.mustCall(t, "open", map[string]any{"path": shared})

	if res := closeFromApp(appA, sessionA); !res.Accepted {
		t.Fatalf("closing sessionA failed: %+v", res)
	}

	openB := testworld.Request(appB, protocol.OpenMarkdownMessage{
		Cmd:       protocol.CmdOpenMarkdown,
		RequestID: protocol.Ptr("open-b-shared"),
		Path:      shared,
	}, protocol.EventOpenMarkdownResult, func(r protocol.OpenMarkdownResultMessage) bool {
		return protocol.Deref(r.RequestID) == "open-b-shared"
	})
	if !openB.Success {
		t.Fatalf("opening shared.md in Beta failed: %+v", openB)
	}

	recentMap := func(app *testworld.Peer, reqID string) map[string]protocol.FileActivity {
		t.Helper()
		res := testworld.Request(app, protocol.RecentFilesMessage{
			Cmd:       protocol.CmdRecentFiles,
			RequestID: protocol.Ptr(reqID),
		}, protocol.EventRecentFilesResult, func(r protocol.RecentFilesResultMessage) bool {
			return r.RequestID == reqID
		})
		out := map[string]protocol.FileActivity{}
		for _, f := range res.Files {
			out[f.Path] = f
		}
		return out
	}

	recA := recentMap(appA, "rf-a")
	recB := recentMap(appB, "rf-b")
	if _, leaked := recB[onlyA]; leaked {
		t.Fatalf("Beta recent_files leaked Alpha's %s after session ended: %+v", onlyA, recB)
	}
	if recA[shared].Count != 2 {
		t.Fatalf("Alpha shared.md count = %d, want 2 (independent from Beta)", recA[shared].Count)
	}
	if recB[shared].Count != 1 {
		t.Fatalf("Beta shared.md count = %d, want 1 (independent from Alpha)", recB[shared].Count)
	}
}

func TestOutpostMarkdownTileAllowsEditModeAndRefusesReview(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		startFarOutpostWith(t, w, nil, bridge.Handlers{daemon.BridgeCall: func(_ *bridge.Conn, incoming ssh.NewChannel) {
			bridge.Answer(incoming, func(_ context.Context, raw []byte) (any, error) {
				var call struct {
					Cmd  string `json:"cmd"`
					Path string `json:"path"`
				}
				if err := json.Unmarshal(raw, &call); err != nil {
					return nil, err
				}
				switch call.Cmd {
				case protocol.CmdTileDocumentRead:
					if strings.HasSuffix(call.Path, "review.md") {
						return protocol.TileDocument{
							Content: "---\nattn: review\n---\n# Review\n",
							Version: 1,
							Review:  &protocol.ReviewBundle{},
						}, nil
					}
					return protocol.TileDocument{Content: "# Remote plan\n", Version: 1}, nil
				case protocol.CmdTileDocumentsWatch:
					return protocol.TileDocumentVersions{Documents: []protocol.TileDocumentVersion{}}, nil
				}
				return struct{}{}, nil
			})
		}})
		app := w.App()
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: outpostAddress.String()})
		host := testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
			return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
		}).Outposts[0].ID

		desk := currentDesktop(t, w)
		remoteEdit, _ := json.Marshal(map[string]string{
			"host": host,
			"path": "/remote/plan.md",
			"mode": "edit",
		})
		remoteReviewEdit, _ := json.Marshal(map[string]string{
			"host": host,
			"path": "/remote/review.md",
			"mode": "edit",
		})
		docked := testworld.Request(app, protocol.DesktopDockTileMessage{
			Cmd:        protocol.CmdDesktopDockTile,
			RequestID:  "dock-remote-edit",
			DesktopID:  desk.ID,
			TileID:     "tile-remote",
			TileKind:   "markdown",
			TileParams: protocol.Ptr(string(remoteEdit)),
		}, protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool {
			return r.RequestID == "dock-remote-edit"
		})
		if !docked.Success {
			t.Fatalf("docking plain outpost markdown tile in edit mode failed: %+v", docked)
		}
		var foundEdit bool
		for _, tile := range desktopTree(t, currentDesktop(t, w)).tiles() {
			if tile.TileID != "tile-remote" {
				continue
			}
			var parsed struct {
				Host string `json:"host"`
				Path string `json:"path"`
				Mode string `json:"mode"`
			}
			if err := json.Unmarshal([]byte(tile.TileParams), &parsed); err != nil || parsed.Host != host || parsed.Path != "/remote/plan.md" || parsed.Mode != "edit" {
				t.Fatalf("wire tile_params for tile-remote = %q, want host=%q path=%q mode=edit (err=%v)", tile.TileParams, host, "/remote/plan.md", err)
			}
			foundEdit = true
		}
		if !foundEdit {
			t.Fatalf("tile-remote missing from current desktop")
		}

		remoteReviewRead, _ := json.Marshal(map[string]string{
			"host": host,
			"path": "/remote/review.md",
		})
		dockedReview := testworld.Request(app, protocol.DesktopDockTileMessage{
			Cmd:        protocol.CmdDesktopDockTile,
			RequestID:  "dock-remote-review-read",
			DesktopID:  desk.ID,
			TileID:     "tile-remote-review",
			TileKind:   "markdown",
			TileParams: protocol.Ptr(string(remoteReviewRead)),
		}, protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool {
			return r.RequestID == "dock-remote-review-read"
		})
		if !dockedReview.Success {
			t.Fatalf("docking outpost review tile in read mode failed: %s", protocol.Deref(dockedReview.Error))
		}

		updated := testworld.Request(app, protocol.DesktopUpdateTileMessage{
			Cmd:        protocol.CmdDesktopUpdateTile,
			RequestID:  "upd-remote-review-edit",
			DesktopID:  desk.ID,
			TileID:     "tile-remote-review",
			TileParams: protocol.Ptr(string(remoteReviewEdit)),
		}, protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool {
			return r.RequestID == "upd-remote-review-edit"
		})
		if updated.Success || !strings.Contains(protocol.Deref(updated.Error), "review document or view cannot open in edit mode") {
			t.Fatalf("updating outpost review tile to edit mode (error=%q) = %+v, want refusal", protocol.Deref(updated.Error), updated)
		}
	})
}
