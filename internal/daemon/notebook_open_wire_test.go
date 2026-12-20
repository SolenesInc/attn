package daemon_test

import (
	"context"
	"encoding/json"
	"path/filepath"
	"testing"

	"golang.org/x/crypto/ssh"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestOpeningANotebookNoteReusesUnifiedMarkdownTileAndNormalizesLegacyMode(t *testing.T) {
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

	open := func(session, path string) {
		t.Helper()
		opened := narrowed[protocol.OpenResult](t, agent(session).mustCall(t, "open", map[string]any{"path": path}).StructuredContent)
		if opened.Opened != path {
			t.Fatalf("open of %s from %s = %+v", path, session, opened)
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

	open(writer, note)
	if got := notebookTiles(); len(got) != 0 {
		t.Fatalf("open hijacked into notebook tiles: %+v", got)
	}
	got := markdownTiles()
	if len(got) != 1 || got[0].TileParams != note || got[0].TileSessionID != writer {
		t.Fatalf("after open, markdown tiles = %+v, want %s bound to %s", got, note, writer)
	}

	open(other, note)
	got = markdownTiles()
	if len(got) != 1 || got[0].TileParams != note || got[0].TileSessionID != other {
		t.Fatalf("re-open should keep canonical params and rebind to %s, got %+v", other, got)
	}

	legacyEdit, _ := json.Marshal(map[string]string{"path": note, "mode": "edit"})
	updated := testworld.Request(app, protocol.DesktopUpdateTileMessage{
		Cmd:        protocol.CmdDesktopUpdateTile,
		RequestID:  "upd-legacy-mode",
		DesktopID:  currentDesktop(t, w).ID,
		TileID:     got[0].TileID,
		TileParams: protocol.Ptr(string(legacyEdit)),
	}, protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool {
		return r.RequestID == "upd-legacy-mode"
	})
	if !updated.Success {
		t.Fatalf("legacy mode tile_params should normalize cleanly, got %+v", updated)
	}
	got = markdownTiles()
	if len(got) != 1 || got[0].TileParams != note {
		t.Fatalf("legacy mode was not stripped from wire tile_params: %+v", got)
	}

	open(writer, review)
	var reviewTiles []layoutNode
	for _, tile := range markdownTiles() {
		if tile.TileParams == review {
			reviewTiles = append(reviewTiles, tile)
		}
	}
	if len(reviewTiles) != 1 {
		t.Fatalf("review document should open as canonical markdown tile, got %+v", markdownTiles())
	}

	edited := filepath.Join(root, "knowledge", "areas", "recents.md")
	fsWriteFile(t, edited, []byte("old words\n"))
	startDocCollab(t, w.TrustedApp(), edited, "", []protocol.SessionID{protocol.SessionID(writer)}, "")
	agent(writer).mustCall(t, "doc_edit", map[string]any{"path": edited, "old": "old", "new": "new"})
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

func TestOutpostMarkdownTileNormalizesLegacyModeParams(t *testing.T) {
	inProcess(t, needsScriptedOutpost)
	inBubble(t, func(t *testing.T, w *world) {
		startFarOutpostWith(t, w, nil, bridge.Handlers{daemon.BridgeCall: func(_ *bridge.Conn, incoming ssh.NewChannel) {
			bridge.Answer(incoming, func(_ context.Context, raw []byte) (any, error) {
				var call struct {
					Cmd string `json:"cmd"`
				}
				if err := json.Unmarshal(raw, &call); err != nil {
					return nil, err
				}
				switch call.Cmd {
				case protocol.CmdTileDocumentRead:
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
		legacyRemote, _ := json.Marshal(map[string]string{
			"host": host,
			"path": "/remote/plan.md",
			"mode": "edit",
		})
		docked := testworld.Request(app, protocol.DesktopDockTileMessage{
			Cmd:        protocol.CmdDesktopDockTile,
			RequestID:  "dock-remote-legacy",
			DesktopID:  desk.ID,
			TileID:     "tile-remote",
			TileKind:   "markdown",
			TileParams: protocol.Ptr(string(legacyRemote)),
		}, protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool {
			return r.RequestID == "dock-remote-legacy"
		})
		if !docked.Success {
			t.Fatalf("docking outpost markdown tile with legacy mode failed: %+v", docked)
		}
		var found bool
		for _, tile := range desktopTree(t, currentDesktop(t, w)).tiles() {
			if tile.TileID != "tile-remote" {
				continue
			}
			var parsed struct {
				Host string `json:"host"`
				Path string `json:"path"`
				Mode string `json:"mode"`
			}
			if err := json.Unmarshal([]byte(tile.TileParams), &parsed); err != nil || parsed.Host != host || parsed.Path != "/remote/plan.md" || parsed.Mode != "" {
				t.Fatalf("wire tile_params for tile-remote = %q, want host=%q path=%q with no mode (err=%v)", tile.TileParams, host, "/remote/plan.md", err)
			}
			found = true
		}
		if !found {
			t.Fatalf("tile-remote missing from current desktop")
		}
	})
}
