package daemon_test

import (
	"context"
	"encoding/json"
	"fmt"
	"maps"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/fsdoc"
	"github.com/victorarias/attn/internal/notebook"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

type countedOutpostCalls struct {
	mu      sync.Mutex
	calls   map[string]int
	watched chan []string
}

func (c *countedOutpostCalls) answer(_ *bridge.Conn, incoming bridge.NewChannel) {
	bridge.Answer(incoming, func(_ context.Context, raw []byte) (any, error) {
		var call struct {
			Cmd       string   `json:"cmd"`
			Documents []string `json:"documents"`
		}
		if err := json.Unmarshal(raw, &call); err != nil {
			return nil, err
		}
		c.mu.Lock()
		c.calls[call.Cmd]++
		c.mu.Unlock()
		switch call.Cmd {
		case protocol.CmdTileDocumentsWatch:
			if c.watched != nil {
				c.watched <- call.Documents
			}
			versions := protocol.TileDocumentVersions{Documents: []protocol.TileDocumentVersion{}}
			for _, path := range call.Documents {
				versions.Documents = append(versions.Documents, protocol.TileDocumentVersion{Path: path, Version: 1})
			}
			return versions, nil
		case protocol.CmdTileDocumentRead:
			return protocol.TileDocument{Content: "# far notes\n", Version: 1}, nil
		}
		return struct{}{}, nil
	})
}

func (c *countedOutpostCalls) snapshot() map[string]int {
	c.mu.Lock()
	defer c.mu.Unlock()
	return maps.Clone(c.calls)
}

func TestAnUnchangedOutpostTileCostsTheHomeNoBridgeCallsAndTheOutpostStopsWatchingWhenTheLastAppLeaves(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		counted := &countedOutpostCalls{calls: map[string]int{}, watched: make(chan []string, 16)}
		startFarOutpostWith(t, w, nil, bridge.Handlers{daemon.BridgeCall: counted.answer})
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: farDestination})
		host := testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
			return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
		}).Outposts[0].ID

		requestID := uuid.NewString()
		opened := testworld.Request(app, protocol.OpenMarkdownMessage{
			Cmd: protocol.CmdOpenMarkdown, Host: protocol.Ptr(host), Path: "/far/notes.md", SessionID: protocol.Ptr(protocol.SessionID("s1")), RequestID: protocol.Ptr(requestID),
		}, protocol.EventOpenMarkdownResult, func(r protocol.OpenMarkdownResultMessage) bool { return protocol.Deref(r.RequestID) == requestID })
		if !opened.Success {
			t.Fatalf("opening the outpost's file failed: %s", protocol.Deref(opened.Error))
		}
		testworld.Await(app, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return protocol.Deref(m.Host) == host && m.Content == "# far notes\n"
		})
		w.advance(time.Second)

		before := counted.snapshot()
		w.advance(60 * time.Second)
		after := counted.snapshot()
		for _, cmd := range []string{protocol.CmdTileDocumentsWatch, protocol.CmdTileDocumentRead} {
			if sent := after[cmd] - before[cmd]; sent != 0 {
				t.Errorf("with the tile shown and its file unchanged for 60s the home sent %d %s calls, want none", sent, cmd)
			}
		}
		t.Logf("bridge calls the home sent the outpost: %v while opening and showing the tile, %v after 60s more", before, after)

		app.Close()
		w.advance(time.Minute)
		guard := time.NewTimer(fakeagent.HangGuard)
		defer guard.Stop()
		for last := []string{"/far/notes.md"}; len(last) != 0; {
			select {
			case last = <-counted.watched:
			case <-guard.C:
				t.Fatalf("a minute after the last app left, the outpost still watches %v", last)
			}
		}
	})
}

type editableOutpostFile struct {
	mu      sync.Mutex
	content string
	version int
	reading func(path string)
}

func (f *editableOutpostFile) edit(content string) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.content, f.version = content, f.version+1
}

func (f *editableOutpostFile) answer(_ *bridge.Conn, incoming bridge.NewChannel) {
	go bridge.Answer(incoming, func(_ context.Context, raw []byte) (any, error) {
		var call struct {
			Cmd       string   `json:"cmd"`
			Path      string   `json:"path"`
			Documents []string `json:"documents"`
		}
		if err := json.Unmarshal(raw, &call); err != nil {
			return nil, err
		}
		if f.reading != nil && call.Cmd == protocol.CmdTileDocumentRead {
			f.reading(call.Path)
		}
		f.mu.Lock()
		defer f.mu.Unlock()
		switch call.Cmd {
		case protocol.CmdTileDocumentsWatch:
			versions := protocol.TileDocumentVersions{Documents: []protocol.TileDocumentVersion{}}
			for _, path := range call.Documents {
				versions.Documents = append(versions.Documents, protocol.TileDocumentVersion{Path: path, Version: f.version})
			}
			return versions, nil
		case protocol.CmdTileDocumentRead:
			return protocol.TileDocument{Content: f.content, Version: f.version}, nil
		}
		return struct{}{}, nil
	})
}

func TestAnOutpostTileSaysWhenItsOutpostIsUnreachableAndRecoversWithTheCurrentFile(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		file := &editableOutpostFile{content: "# before\n", version: 1}
		far := startFarOutpostWith(t, w, nil, bridge.Handlers{daemon.BridgeCall: file.answer})
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: farDestination})
		host := testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
			return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
		}).Outposts[0].ID
		app.Send(protocol.OpenMarkdownMessage{Cmd: protocol.CmdOpenMarkdown, Host: protocol.Ptr(host), Path: "/far/notes.md", SessionID: protocol.Ptr(protocol.SessionID("s1"))})
		testworld.Await(app, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return protocol.Deref(m.Host) == host && m.Content == "# before\n" && m.Error == nil
		})

		mark := app.EventCount()
		far.refuse()
		far.silence()
		w.advance(bridge.LostAfter)
		lost := testworld.AwaitSince(app, mark, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return protocol.Deref(m.Host) == host && m.Error != nil
		})
		if !strings.Contains(*lost.Error, "far") || !strings.Contains(*lost.Error, "unreachable") {
			t.Fatalf("the tile's error is %q, want it to name the outpost and say it is unreachable", *lost.Error)
		}

		file.edit("# after the outage\n")
		mark = app.EventCount()
		far.accept()
		far.mend()
		w.advance(2 * time.Second)
		back := testworld.AwaitSince(app, mark, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return protocol.Deref(m.Host) == host && m.Error == nil
		})
		if back.Content != "# after the outage\n" {
			t.Fatalf("after the outpost came back the tile shows %q, want the file's current content", back.Content)
		}
	})
}

func TestAnEditorTileBackOnAnOutpostsFileBeforeAnotherLoadedShowsTheFileAsItIsNow(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		slowAsked, slowAnswers := make(chan struct{}), make(chan struct{})
		file := &editableOutpostFile{content: "# before\n", version: 1, reading: func(path string) {
			if path == "/far/slow.md" {
				close(slowAsked)
				<-slowAnswers
			}
		}}
		startFarOutpostWith(t, w, nil, bridge.Handlers{daemon.BridgeCall: file.answer})
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: farDestination})
		host := testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
			return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
		}).Outposts[0].ID
		showing := func(name string) string {
			return fmt.Sprintf(`{"host":%q,"root":"/far","path":%q}`, host, name)
		}
		dockTile(t, app, currentDesktop(t, w), "tile-editor", "notebook", showing("notes.md"))
		awaitTileContent(app, "tile-editor", "/far/notes.md")

		show := func(name string) {
			t.Helper()
			if shown := desktopAction(app, protocol.DesktopUpdateTileMessage{
				Cmd: protocol.CmdDesktopUpdateTile, DesktopID: currentDesktop(t, w).ID, TileID: "tile-editor", TileParams: protocol.Ptr(showing(name)),
			}); !shown.Success {
				t.Fatalf("showing %s in the editor: %s", name, protocol.Deref(shown.Error))
			}
		}
		show("slow.md")
		<-slowAsked
		file.edit("# after\n")
		mark := app.EventCount()
		show("notes.md")
		back := testworld.AwaitSince(app, mark, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return m.TileID == "tile-editor"
		})
		if back.Path != "/far/notes.md" || back.Content != "# after\n" {
			t.Errorf("back on notes.md the editor got %s with %q, want the file as it is now", back.Path, back.Content)
		}
		close(slowAnswers)
	})
}

func TestTheAppReadsAMarkdownFileFromTheMachineThatHoldsItWithoutATile(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		counted := &countedOutpostCalls{calls: map[string]int{}}
		startFarOutpostWith(t, w, nil, bridge.Handlers{daemon.BridgeCall: counted.answer})
		app := w.TrustedApp()
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: farDestination})
		host := testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
			return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
		}).Outposts[0].ID
		here := filepath.Join(t.TempDir(), "plan.md")
		if err := os.WriteFile(here, []byte("# home plan\n"), 0o600); err != nil {
			t.Fatal(err)
		}

		read := func(host *string, path string) protocol.TileDocumentReadResultMessage {
			requestID := uuid.NewString()
			return testworld.Request(app, protocol.TileDocumentReadMessage{
				Cmd: protocol.CmdTileDocumentRead, ProfileID: protocol.ProfileID(app.SelectedProfile()), Host: host, Path: path, RequestID: protocol.Ptr(requestID),
			}, protocol.EventTileDocumentReadResult, func(r protocol.TileDocumentReadResultMessage) bool {
				return protocol.Deref(r.RequestID) == requestID
			})
		}
		for _, c := range []struct {
			name string
			host *string
			path string
			want string
		}{
			{"the outpost's file", protocol.Ptr(host), "/far/notes.md", "# far notes\n"},
			{"the home's file", nil, here, "# home plan\n"},
		} {
			got := read(c.host, c.path)
			if !got.Success || protocol.Deref(got.Content) != c.want {
				t.Errorf("%s read %q (success %v, error %q), want %q", c.name, protocol.Deref(got.Content), got.Success, protocol.Deref(got.Error), c.want)
			}
		}
		if missing := read(nil, filepath.Join(filepath.Dir(here), "gone.md")); missing.Success || !strings.Contains(protocol.Deref(missing.Error), "file not found") {
			t.Errorf("a missing file answered success %v, error %q; want its error", missing.Success, protocol.Deref(missing.Error))
		}
		if sent := counted.snapshot()[protocol.CmdTileDocumentRead]; sent != 1 {
			t.Errorf("the home asked the outpost %d times, want once, for the outpost's file alone", sent)
		}
	})
}

func TestTheAppWritesTileDocumentsOnHomeAndOutpostWithHashCAS(t *testing.T) {
	t.Setenv("ATTN_BROWSER_HOST_TOKEN", "fs-browser-host-token")
	inWorld(t, func(t *testing.T, w *world) {
		farDir := t.TempDir()
		farPath := filepath.Join(farDir, "notes.md")
		if err := os.WriteFile(farPath, []byte("# far v1\n"), 0o600); err != nil {
			t.Fatal(err)
		}
		var farMu sync.Mutex
		farVersion := 1
		far := startFarOutpostWith(t, w, nil, bridge.Handlers{daemon.BridgeCall: func(_ *bridge.Conn, incoming bridge.NewChannel) {
			bridge.Answer(incoming, func(_ context.Context, raw []byte) (any, error) {
				var head struct {
					Cmd string `json:"cmd"`
				}
				if err := json.Unmarshal(raw, &head); err != nil {
					return nil, err
				}
				farMu.Lock()
				defer farMu.Unlock()
				switch head.Cmd {
				case protocol.CmdTileDocumentsWatch:
					var req protocol.TileDocumentsWatchMessage
					if err := json.Unmarshal(raw, &req); err != nil {
						return nil, err
					}
					docs := make([]protocol.TileDocumentVersion, 0, len(req.Documents))
					for _, p := range req.Documents {
						docs = append(docs, protocol.TileDocumentVersion{Path: p, Version: farVersion})
					}
					return protocol.TileDocumentVersions{Documents: docs}, nil
				case protocol.CmdTileDocumentRead:
					body, err := os.ReadFile(farPath)
					if err != nil {
						return nil, err
					}
					return protocol.TileDocument{
						Content: string(body),
						Hash:    protocol.Ptr(notebook.Hash(body)),
						Version: farVersion,
					}, nil
				case protocol.CmdTileDocumentWrite:
					var req protocol.TileDocumentWriteMessage
					if err := json.Unmarshal(raw, &req); err != nil {
						return nil, err
					}
					store := fsdoc.NewStore(filepath.Dir(req.Path)).WithDotPaths()
					hash, conflict, err := store.Write(filepath.Base(req.Path), []byte(req.Content), protocol.Deref(req.BaseHash))
					if err != nil {
						return nil, err
					}
					res := protocol.TileDocumentWriteResultMessage{Event: protocol.EventTileDocumentWriteResult, Success: true}
					if conflict != nil {
						res.Conflict = protocol.Ptr(true)
						if conflict.CurrentHash != "" {
							res.CurrentHash = protocol.Ptr(conflict.CurrentHash)
						}
						return res, nil
					}
					farVersion++
					res.Hash = protocol.Ptr(hash)
					res.Version = protocol.Ptr(farVersion)
					return res, nil
				}
				return struct{}{}, nil
			})
		}})

		app, cli := pickerApp(w), w.Client()
		placeSessions(t, w, app, cli, "s1")
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: farDestination})
		host := testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
			return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
		}).Outposts[0].ID

		opened := testworld.Request(app, protocol.OpenMarkdownMessage{
			Cmd:       protocol.CmdOpenMarkdown,
			Host:      protocol.Ptr(host),
			Path:      farPath,
			SessionID: protocol.Ptr(protocol.SessionID("s1")),
			RequestID: protocol.Ptr("open-far-edit"),
		}, protocol.EventOpenMarkdownResult, func(r protocol.OpenMarkdownResultMessage) bool {
			return protocol.Deref(r.RequestID) == "open-far-edit"
		})
		if !opened.Success {
			t.Fatalf("opening outpost file failed: %s", protocol.Deref(opened.Error))
		}
		var sawFar bool
		for _, tile := range desktopTree(t, currentDesktop(t, w)).tiles() {
			if tile.TileKind != "markdown" {
				continue
			}
			var parsed struct {
				Host string `json:"host"`
				Path string `json:"path"`
				Mode string `json:"mode"`
			}
			if json.Unmarshal([]byte(tile.TileParams), &parsed) == nil && parsed.Path == farPath {
				if parsed.Host != host || parsed.Mode != "" {
					t.Fatalf("opened outpost tile_params = %q, want host=%q with no mode", tile.TileParams, host)
				}
				sawFar = true
			}
		}
		if !sawFar {
			t.Fatalf("opened outpost markdown tile for %s missing from desktop", farPath)
		}
		pushed := testworld.Await(app, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return protocol.Deref(m.Host) == host && m.Path == farPath && m.Content == "# far v1\n"
		})
		if protocol.Deref(pushed.Hash) != notebook.Hash([]byte("# far v1\n")) {
			t.Fatalf("desktop_tile_content hash = %q, want sha256 of # far v1", protocol.Deref(pushed.Hash))
		}

		hereDir := t.TempDir()
		herePath := filepath.Join(hereDir, "local.md")
		if err := os.WriteFile(herePath, []byte("# local v1\n"), 0o600); err != nil {
			t.Fatal(err)
		}
		openHere := testworld.Request(app, protocol.OpenMarkdownMessage{
			Cmd: protocol.CmdOpenMarkdown, Path: herePath, SessionID: protocol.Ptr(protocol.SessionID("s1")), RequestID: protocol.Ptr("open-here"),
		}, protocol.EventOpenMarkdownResult, func(r protocol.OpenMarkdownResultMessage) bool {
			return protocol.Deref(r.RequestID) == "open-here"
		})
		if !openHere.Success {
			t.Fatalf("opening local tile failed: %s", protocol.Deref(openHere.Error))
		}
		testworld.Await(app, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return protocol.Deref(m.Host) == "" && m.Path == herePath && m.Content == "# local v1\n"
		})
		readHere := testworld.Request(app, protocol.TileDocumentReadMessage{
			Cmd: protocol.CmdTileDocumentRead, ProfileID: protocol.ProfileID(app.SelectedProfile()), Path: herePath, RequestID: protocol.Ptr("r-here"),
		}, protocol.EventTileDocumentReadResult, func(r protocol.TileDocumentReadResultMessage) bool {
			return protocol.Deref(r.RequestID) == "r-here"
		})
		if !readHere.Success || protocol.Deref(readHere.Hash) != notebook.Hash([]byte("# local v1\n")) {
			t.Fatalf("local tile_document_read = %+v, want success with hash", readHere)
		}
		writeHere := testworld.Request(app, protocol.TileDocumentWriteMessage{
			Cmd: protocol.CmdTileDocumentWrite, ProfileID: protocol.ProfileID(app.SelectedProfile()), Path: herePath, Content: "# local v2\n", BaseHash: readHere.Hash, RequestID: protocol.Ptr("w-here"),
		}, protocol.EventTileDocumentWriteResult, func(r protocol.TileDocumentWriteResultMessage) bool {
			return protocol.Deref(r.RequestID) == "w-here"
		})
		if !writeHere.Success || protocol.Deref(writeHere.Conflict) || protocol.Deref(writeHere.Hash) != notebook.Hash([]byte("# local v2\n")) {
			t.Fatalf("local tile_document_write failed (error=%q): %+v", protocol.Deref(writeHere.Error), writeHere)
		}
		testworld.Await(app, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return protocol.Deref(m.Host) == "" && m.Path == herePath && m.Content == "# local v2\n" && protocol.Deref(m.Hash) == protocol.Deref(writeHere.Hash)
		})
		fsWriteHere := testworld.Request(app, protocol.FsWriteMessage{
			Cmd: protocol.CmdFsWrite, Root: protocol.Ptr(hereDir), Path: "local.md", Content: "# local v3\n", BaseHash: writeHere.Hash, RequestID: protocol.Ptr("fs-w-here"),
		}, protocol.EventFsWriteResult, func(r protocol.FsWriteResultMessage) bool {
			return r.RequestID == "fs-w-here"
		})
		fsHash := ""
		if fsWriteHere.Result != nil {
			fsHash = protocol.Deref(fsWriteHere.Result.Hash)
		}
		if !fsWriteHere.Success || fsWriteHere.Result == nil || fsWriteHere.Result.Conflict || fsHash != notebook.Hash([]byte("# local v3\n")) {
			t.Fatalf("local fs_write failed: %+v", fsWriteHere)
		}
		testworld.Await(app, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return protocol.Deref(m.Host) == "" && m.Path == herePath && m.Content == "# local v3\n" && protocol.Deref(m.Hash) == fsHash
		})
		staleHere := testworld.Request(app, protocol.TileDocumentWriteMessage{
			Cmd: protocol.CmdTileDocumentWrite, ProfileID: protocol.ProfileID(app.SelectedProfile()), Path: herePath, Content: "# stale\n", BaseHash: readHere.Hash, RequestID: protocol.Ptr("w-stale"),
		}, protocol.EventTileDocumentWriteResult, func(r protocol.TileDocumentWriteResultMessage) bool {
			return protocol.Deref(r.RequestID) == "w-stale"
		})
		if !staleHere.Success || !protocol.Deref(staleHere.Conflict) || protocol.Deref(staleHere.CurrentHash) != fsHash {
			t.Fatalf("stale tile_document_write = %+v, want conflict with current_hash %q", staleHere, fsHash)
		}
		relErr := testworld.Request(app, protocol.TileDocumentWriteMessage{
			Cmd: protocol.CmdTileDocumentWrite, ProfileID: protocol.ProfileID(app.SelectedProfile()), Path: "relative.md", Content: "x", RequestID: protocol.Ptr("w-rel"),
		}, protocol.EventTileDocumentWriteResult, func(r protocol.TileDocumentWriteResultMessage) bool {
			return protocol.Deref(r.RequestID) == "w-rel"
		})
		if relErr.Success || !strings.Contains(protocol.Deref(relErr.Error), "absolute") {
			t.Fatalf("relative path write = %+v, want absolute-path error", relErr)
		}
		dataDirErr := testworld.Request(app, protocol.TileDocumentWriteMessage{
			Cmd: protocol.CmdTileDocumentWrite, ProfileID: protocol.ProfileID(app.SelectedProfile()), Path: filepath.Join(config.DataDir(), "evil.md"), Content: "x", RequestID: protocol.Ptr("w-datadir"),
		}, protocol.EventTileDocumentWriteResult, func(r protocol.TileDocumentWriteResultMessage) bool {
			return protocol.Deref(r.RequestID) == "w-datadir"
		})
		if dataDirErr.Success || !strings.Contains(protocol.Deref(dataDirErr.Error), "attn data dir") {
			t.Fatalf("data dir write = %+v, want attn data dir refusal", dataDirErr)
		}
		symPath := filepath.Join(hereDir, "link.md")
		if err := os.Symlink(herePath, symPath); err != nil {
			t.Fatal(err)
		}
		symErr := testworld.Request(app, protocol.TileDocumentWriteMessage{
			Cmd: protocol.CmdTileDocumentWrite, ProfileID: protocol.ProfileID(app.SelectedProfile()), Path: symPath, Content: "# replaced\n", BaseHash: writeHere.Hash, RequestID: protocol.Ptr("w-sym"),
		}, protocol.EventTileDocumentWriteResult, func(r protocol.TileDocumentWriteResultMessage) bool {
			return protocol.Deref(r.RequestID) == "w-sym"
		})
		if symErr.Success || !strings.Contains(protocol.Deref(symErr.Error), "not a regular file") {
			t.Fatalf("symlink write = %+v, want not-a-regular-file refusal", symErr)
		}
		if info, err := os.Lstat(symPath); err != nil || info.Mode()&os.ModeSymlink == 0 {
			t.Fatalf("symlink was altered: mode=%v err=%v", info, err)
		}
		browser := fsRemotePeer(w)
		untrusted := testworld.Request(browser, protocol.TileDocumentWriteMessage{
			Cmd: protocol.CmdTileDocumentWrite, ProfileID: protocol.ProfileID(browser.SelectedProfile()), Path: herePath, Content: "x", BaseHash: writeHere.Hash, RequestID: protocol.Ptr("w-cli"),
		}, protocol.EventTileDocumentWriteResult, func(r protocol.TileDocumentWriteResultMessage) bool {
			return protocol.Deref(r.RequestID) == "w-cli"
		})
		if untrusted.Success || !strings.Contains(protocol.Deref(untrusted.Error), "authenticated attn app client") {
			t.Fatalf("untrusted client write = %+v, want refusal", untrusted)
		}
		if got, err := os.ReadFile(herePath); err != nil || string(got) != "# local v3\n" {
			t.Fatalf("local disk after stale/symlink/untrusted writes = %q (%v), want # local v3\\n", string(got), err)
		}

		writeFar := testworld.Request(app, protocol.TileDocumentWriteMessage{
			Cmd: protocol.CmdTileDocumentWrite, ProfileID: protocol.ProfileID(app.SelectedProfile()), Host: protocol.Ptr(host), Path: farPath, Content: "# far v2\n", BaseHash: pushed.Hash, RequestID: protocol.Ptr("w-far"),
		}, protocol.EventTileDocumentWriteResult, func(r protocol.TileDocumentWriteResultMessage) bool {
			return protocol.Deref(r.RequestID) == "w-far"
		})
		if !writeFar.Success || protocol.Deref(writeFar.Conflict) || protocol.Deref(writeFar.Hash) == "" {
			t.Fatalf("outpost tile_document_write failed (error=%q): %+v", protocol.Deref(writeFar.Error), writeFar)
		}
		if got, err := os.ReadFile(farPath); err != nil || string(got) != "# far v2\n" {
			t.Fatalf("outpost disk = %q (%v), want # far v2\\n", string(got), err)
		}
		conflictFar := testworld.Request(app, protocol.TileDocumentWriteMessage{
			Cmd: protocol.CmdTileDocumentWrite, ProfileID: protocol.ProfileID(app.SelectedProfile()), Host: protocol.Ptr(host), Path: farPath, Content: "# far stale\n", BaseHash: pushed.Hash, RequestID: protocol.Ptr("w-far-stale"),
		}, protocol.EventTileDocumentWriteResult, func(r protocol.TileDocumentWriteResultMessage) bool {
			return protocol.Deref(r.RequestID) == "w-far-stale"
		})
		if !conflictFar.Success || !protocol.Deref(conflictFar.Conflict) || protocol.Deref(conflictFar.CurrentHash) != protocol.Deref(writeFar.Hash) {
			t.Fatalf("stale outpost write = %+v, want conflict with %q", conflictFar, protocol.Deref(writeFar.Hash))
		}

		lostMark := app.EventCount()
		far.refuse()
		far.silence()
		w.advance(bridge.LostAfter)
		testworld.AwaitSince(app, lostMark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
			return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateLost
		})
		downFar := testworld.Request(app, protocol.TileDocumentWriteMessage{
			Cmd: protocol.CmdTileDocumentWrite, ProfileID: protocol.ProfileID(app.SelectedProfile()), Host: protocol.Ptr(host), Path: farPath, Content: "# while down\n", BaseHash: writeFar.Hash, RequestID: protocol.Ptr("w-far-down"),
		}, protocol.EventTileDocumentWriteResult, func(r protocol.TileDocumentWriteResultMessage) bool {
			return protocol.Deref(r.RequestID) == "w-far-down"
		})
		if downFar.Success || !strings.Contains(protocol.Deref(downFar.Error), "far") {
			t.Fatalf("write to unreachable outpost = %+v, want error naming outpost", downFar)
		}
	})
}
