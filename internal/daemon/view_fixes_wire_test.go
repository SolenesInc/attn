package daemon_test

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
	"github.com/victorarias/attn/internal/viewlang"
)

const sharedIsolatedView = `# Shared view

:::data run="./status.sh" as="status"
:::

:::commands
poke: ./poke.sh
:::

:::controls
poke
:::

:::question-text note
Note
:::

:::question-file screenshot
Screenshot
:::
`

func TestCrossProfileViewAnswersAttachmentsAndStartedCommandsStayIsolated(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		homeApp := w.App()
		setSetting(t, homeApp, "surfaces_enabled", "true")
		homeProfile := homeApp.SelectedProfile()
		side := createProfile(homeApp, "Side")
		sideApp := w.AppOn(side.ID)

		homeDesktop := homeApp.Initial.Desktops[0]
		sideDesktop := sideApp.Initial.Desktops[0]

		folder := w.Path("shared-view")
		viewPath := filepath.Join(folder, "view.md")
		writeViewFolder(t, folder, map[string]string{"view.md": sharedIsolatedView})
		if err := os.WriteFile(filepath.Join(folder, "status.sh"), []byte("#!/bin/sh\nprintf '{\"ok\":true}'\n"), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(folder, "poke.sh"), []byte("#!/bin/sh\nprintf 'poked' > poked.txt\n"), 0o755); err != nil {
			t.Fatal(err)
		}

		dock := func(app *testworld.Peer, desktop protocol.Desktop, tileID string) {
			t.Helper()
			if res := dockOnDesktop(app, desktop, protocol.DesktopDockTileMessage{
				TileID: tileID, TileKind: "markdown", TileParams: protocol.Ptr(viewPath), Edge: protocol.LayoutDockEdgeRight,
			}); !res.Success {
				t.Fatalf("dock %s: %s", tileID, protocol.Deref(res.Error))
			}
		}
		dock(homeApp, homeDesktop, "tile-home-shared")
		dock(sideApp, sideDesktop, "tile-side-shared")

		homeTileMsg := awaitViewTile(homeApp, viewPath, func(m protocol.DesktopTileContentMessage) bool { return m.Answers != nil })
		sideTileMsg := awaitViewTile(sideApp, viewPath, func(m protocol.DesktopTileContentMessage) bool { return m.Answers != nil })
		if homeTileMsg.Answers.Owner.ID == sideTileMsg.Answers.Owner.ID {
			t.Fatalf("home and side share attachment owner %q, want distinct per-profile owners", homeTileMsg.Answers.Owner.ID)
		}
		if !strings.HasPrefix(homeTileMsg.Answers.Owner.ID, homeProfile+":") || !strings.HasPrefix(sideTileMsg.Answers.Owner.ID, side.ID+":") {
			t.Fatalf("view file owners home=%q side=%q do not prefix their profiles", homeTileMsg.Answers.Owner.ID, sideTileMsg.Answers.Owner.ID)
		}

		homeTile := viewTileOf{desktop: homeTileMsg.DesktopID, tile: homeTileMsg.TileID}
		sideTile := viewTileOf{desktop: sideTileMsg.DesktopID, tile: sideTileMsg.TileID}

		homeTrusted := w.TrustedApp(homeProfile)
		homeFileID := giveViewFile(t, homeTrusted, homeApp, homeTile, homeTileMsg.Answers.Owner, "secret.png", quickCapturePNG(t))
		answerView(t, homeApp, homeTile, protocol.ViewAnswer{Part: protocol.Ptr("note"), Text: protocol.Ptr("home secret")})
		awaitViewTile(homeApp, viewPath, func(m protocol.DesktopTileContentMessage) bool {
			return m.Answers != nil && len(m.Answers.Drafts) == 2 && len(m.Answers.Files) == 1
		})

		// Side cannot reference home's attachment and sees none of home's drafts.
		reqID := uuid.NewString()
		refused := testworld.Request(sideApp, protocol.ViewAnswerMessage{
			Cmd: protocol.CmdViewAnswer, RequestID: reqID, DesktopID: sideTile.desktop, TileID: sideTile.tile,
			Answer: protocol.ViewAnswer{Part: protocol.Ptr("screenshot"), Attachments: []string{homeFileID}},
		}, protocol.EventViewAnswerResult, func(r protocol.ViewAnswerResultMessage) bool { return r.RequestID == reqID })
		if refused.Success {
			t.Fatal("side profile accepted home profile's attachment ID")
		}

		// Side writing and clearing its own answers leaves home's drafts and uncommitted attachment intact.
		answerView(t, sideApp, sideTile, protocol.ViewAnswer{Part: protocol.Ptr("note"), Text: protocol.Ptr("side note")})
		sideAfter := awaitViewTile(sideApp, viewPath, func(m protocol.DesktopTileContentMessage) bool {
			return m.Answers != nil && len(m.Answers.Drafts) == 1 && protocol.Deref(m.Answers.Drafts[0].Text) == "side note"
		})
		if len(sideAfter.Answers.Files) != 0 {
			t.Fatalf("side profile saw home's attachment files: %+v", sideAfter.Answers.Files)
		}
		answerView(t, sideApp, sideTile, protocol.ViewAnswer{Part: protocol.Ptr("screenshot")})
		w.restart()
		homeApp = w.AppOn(homeProfile)
		sideApp = w.AppOn(side.ID)
		cli := w.Client()
		w.advance(0)
		homeRestored := awaitViewTile(homeApp, viewPath, func(m protocol.DesktopTileContentMessage) bool { return m.Answers != nil })
		if len(homeRestored.Answers.Drafts) != 2 || len(homeRestored.Answers.Files) != 1 || homeRestored.Answers.Files[0].ID != homeFileID {
			t.Fatalf("home's drafts/files were altered by side: %+v", homeRestored.Answers)
		}

		sideMark := len(homeApp.Log())
		sideApp.Send(protocol.ViewStartMessage{Cmd: protocol.CmdViewStart, DesktopID: homeTile.desktop, TileID: homeTile.tile})
		refusedStart := testworld.Await(sideApp, protocol.EventCommandError, func(e protocol.CommandErrorMessage) bool {
			return protocol.Deref(e.Cmd) == protocol.CmdViewStart
		})
		if !strings.Contains(refusedStart.Error, "belongs to profile") {
			t.Fatalf("cross-profile view_start error = %q, want profile mismatch", refusedStart.Error)
		}
		w.advance(2 * time.Second)
		if got := tileContentSentSince(homeApp, viewPath, sideMark); got != 0 {
			t.Fatalf("sideApp view_start on home's desktop triggered %d updates on home, want 0", got)
		}

		// Home starts the view's commands: home receives live run= values, while side stays waiting and cannot view_run.
		sideRestored := awaitViewTile(sideApp, viewPath, func(m protocol.DesktopTileContentMessage) bool { return m.View != nil })
		sidePreStartMark := len(sideApp.Log())
		homeMark := len(homeApp.Log())
		startView(homeApp, homeRestored)
		awaitRunTile(homeApp, viewPath, homeMark, func(v *protocol.ViewDocument) bool {
			return viewSourceStates(v)["./status.sh"] == "ok " && viewValues(v)["./status.sh"] == `{"ok":true}`
		})

		w.advance(time.Second)
		for _, raw := range sideApp.Log()[sidePreStartMark:] {
			var msg protocol.DesktopTileContentMessage
			if err := json.Unmarshal(raw, &msg); err != nil || msg.Event != protocol.EventDesktopTileContent || msg.Path != viewPath || msg.View == nil {
				continue
			}
			if _, leaked := viewValues(msg.View)["./status.sh"]; leaked {
				t.Fatalf("side received leaked run= values after home started: %v", viewValues(msg.View))
			}
		}
		sideAfterStart := w.AppOn(side.ID)
		sideLatest := awaitViewTile(sideAfterStart, viewPath, func(m protocol.DesktopTileContentMessage) bool { return m.View != nil })
		for _, c := range sideLatest.View.Commands {
			if c.State != protocol.ViewRunStateWaiting {
				t.Errorf("side saw command %q state %q after only home started it, want waiting", c.Line, c.State)
			}
		}
		if got := viewSourceStates(sideLatest.View)["./status.sh"]; got != "waiting " {
			t.Errorf("side saw run= source state %q after only home started it, want waiting", got)
		}
		if _, leaked := viewValues(sideLatest.View)["./status.sh"]; leaked {
			t.Errorf("side leaked run= values from home: %v", viewValues(sideLatest.View))
		}
		if err := w.InjectSession("s-side", "s-side", w.Path("side-work"), "claude", side.ID); err != nil {
			t.Fatalf("inject side session: %v", err)
		}
		var openedSide protocol.OpenResult
		if err := cli.RunCommand("open", "s-side", command.OpenArgs{Path: viewPath}, &openedSide); err != nil {
			t.Fatalf("open from side profile: %v", err)
		}
		for _, c := range openedSide.Commands {
			if c.State != protocol.ViewRunStateWaiting {
				t.Errorf("open from side saw command %q state %q after only home started it, want waiting", c.Line, c.State)
			}
		}
		controlsLine := partLine(t, sideRestored.View, func(p protocol.ViewPart) bool { return p.Controls != nil })
		ran := requestViewRun(sideApp, protocol.ViewRunMessage{
			DesktopID: sideTile.desktop, TileID: sideTile.tile, Command: "poke", Part: controlsLine,
		})
		if ran.Success {
			t.Fatal("side profile ran a view command that only home profile started")
		}
	})
}

const asksOnlyView = `# Asks

:::data attn="asks"
:::

:::list open
title: {subject}
:::
`

func TestAsksDataSetMatchesOnlyTheProfilesOwnCrewSession(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	homeApp, cli := w.App(), w.Client()
	setSetting(t, homeApp, "surfaces_enabled", "true")
	setSetting(t, homeApp, "asks_enabled", "true")
	side := createProfile(homeApp, "Side")
	sideApp := w.AppOn(side.ID)

	homeSeedSess := protocol.SessionID(w.Spawn(homeApp, fakeagent.Claude, w.Path("home-seed")))
	w.Launched(string(homeSeedSess))
	sideSeedSess := protocol.SessionID(w.Spawn(sideApp, fakeagent.Claude, w.Path("side-seed")))
	w.Launched(string(sideSeedSess))

	// Start chief in home profile and snooze its session.
	homeChief, err := cli.CrewStart("chief", "claude", homeSeedSess)
	if err != nil {
		t.Fatalf("start home chief: %v", err)
	}
	w.Launched(string(homeChief.SessionID))
	if err := cli.SnoozeSession("", homeChief.SessionID, time.Now().Add(time.Hour)); err != nil {
		t.Fatalf("snooze home chief: %v", err)
	}

	// Start chief in side profile (same crew member name "chief"), open an ask, then close its session (between sessions).
	sideChief, err := cli.CrewStart("chief", "claude", sideSeedSess)
	if err != nil {
		t.Fatalf("start side chief: %v", err)
	}
	w.Launched(string(sideChief.SessionID))
	sideAsk, err := cli.AskOpen(sideChief.SessionID, "", cacheAsk, "Side ask", w.Path("side-chief"))
	if err != nil {
		t.Fatalf("open side ask: %v", err)
	}
	var closeReq protocol.CrewCloseResult
	if err := cli.RunCommand("crew close", sideSeedSess, command.CrewCloseArgs{Member: "chief"}, &closeReq); err != nil {
		t.Fatalf("request close side chief: %v", err)
	}
	if _, err := cli.CrewHandoff(sideChief.SessionID, "done", false); err != nil {
		t.Fatalf("handoff close side chief: %v", err)
	}
	testworld.Await(sideApp, protocol.EventSessionUnregistered, func(m protocol.SessionUnregisteredMessage) bool {
		return m.Session.ID == sideChief.SessionID
	})

	folder := w.Path("asks-view")
	viewPath := filepath.Join(folder, "view.md")
	writeViewFolder(t, folder, map[string]string{"view.md": asksOnlyView})
	if res := dockOnDesktop(sideApp, sideApp.Initial.Desktops[0], protocol.DesktopDockTileMessage{
		TileID: "tile-side-asks", TileKind: "markdown", TileParams: protocol.Ptr(viewPath), Edge: protocol.LayoutDockEdgeRight,
	}); !res.Success {
		t.Fatalf("dock asks view: %s", protocol.Deref(res.Error))
	}

	var got struct {
		Open []struct {
			ID      string `json:"id"`
			From    string `json:"from"`
			Session string `json:"session"`
		} `json:"open"`
		Snoozed []struct {
			ID string `json:"id"`
		} `json:"snoozed"`
	}
	awaitRunTile(sideApp, viewPath, 0, func(v *protocol.ViewDocument) bool {
		raw, ok := viewValues(v)["asks"]
		if !ok {
			return false
		}
		if err := json.Unmarshal([]byte(raw), &got); err != nil {
			return false
		}
		return len(got.Open)+len(got.Snoozed) == 1
	})

	if len(got.Snoozed) != 0 {
		t.Fatalf("side ask was placed under snoozed using home profile's trellis session: %+v", got)
	}
	if len(got.Open) != 1 || got.Open[0].ID != sideAsk.ID {
		t.Fatalf("side asks open = %+v, want [%s]", got.Open, sideAsk.ID)
	}
	if got.Open[0].Session != "" {
		t.Errorf("side ask leaked session ID %q from home profile's chief, want empty", got.Open[0].Session)
	}
	if !strings.HasSuffix(got.Open[0].From, "(between sessions)") {
		t.Errorf("side ask from = %q, want suffix %q", got.Open[0].From, "(between sessions)")
	}
}

const mirrorTodoView = `# Mirror

:::data store="todo/items"
:::

:::list items
title: {text}
:::
`

func TestViewReadPopulatesLiveSourcesSharedStoreDefaultsAsAndRestoreOriginalCleansOverride(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "surfaces_enabled", "true")
	run := func(name string, args, out any) error {
		t.Helper()
		if out == nil {
			out = &json.RawMessage{}
		}
		return cli.RunCommand(name, "s1", args, out)
	}
	must := func(name string, args, out any) {
		t.Helper()
		if err := run(name, args, out); err != nil {
			t.Fatalf("%s: %v", name, err)
		}
	}

	// 1. view read on built-in sessions returns live attn= source state=ok and values.
	var readSessions protocol.ViewReadResult
	must("view read", command.ViewReadArgs{View: "sessions"}, &readSessions)
	if !slices.ContainsFunc(readSessions.Sources, func(s protocol.ViewSource) bool {
		return s.Kind == protocol.ViewSourceKindAttn && s.ID == "sessions" && s.State == protocol.ViewSourceStateOk
	}) {
		t.Fatalf("view read sessions sources = %+v, want attn=sessions state=ok", readSessions.Sources)
	}
	if !slices.ContainsFunc(readSessions.Values, func(v protocol.ViewValues) bool { return v.Source == "sessions" }) {
		t.Fatalf("view read sessions values = %+v, want sessions values", readSessions.Values)
	}

	// 2. Keep todo + add item + view read returns live store= values; shared store="todo/items" defaults as="items".
	todoDir := w.Path("todo-src")
	writeViewFolder(t, todoDir, map[string]string{"view.md": todoView})
	must("view keep", command.ViewKeepArgs{Path: todoDir, Name: "todo"}, nil)
	must("view data add", command.ViewDataAddArgs{View: "todo", Set: "items", Item: json.RawMessage(`{"text": "buy bread"}`)}, nil)

	var readTodo protocol.ViewReadResult
	must("view read", command.ViewReadArgs{View: "todo"}, &readTodo)
	if !slices.ContainsFunc(readTodo.Sources, func(s protocol.ViewSource) bool {
		return s.Kind == protocol.ViewSourceKindStore && s.ID == "items" && s.State == protocol.ViewSourceStateOk && protocol.Deref(s.As) == "items"
	}) {
		t.Fatalf("view read todo sources = %+v, want store=items state=ok as=items", readTodo.Sources)
	}
	if len(readTodo.Values) == 0 || !strings.Contains(string(mustJSON(t, readTodo.Values)), "buy bread") {
		t.Fatalf("view read todo values = %+v, want buy bread", readTodo.Values)
	}

	mirrorDir := w.Path("mirror-src")
	writeViewFolder(t, mirrorDir, map[string]string{"view.md": mirrorTodoView})
	must("view keep", command.ViewKeepArgs{Path: mirrorDir, Name: "mirror"}, nil)
	var readMirror protocol.ViewReadResult
	must("view read", command.ViewReadArgs{View: "mirror"}, &readMirror)
	if !slices.ContainsFunc(readMirror.Sources, func(s protocol.ViewSource) bool {
		return s.Kind == protocol.ViewSourceKindStore && s.ID == "todo/items" && s.State == protocol.ViewSourceStateOk && protocol.Deref(s.As) == "items"
	}) {
		t.Fatalf("view read mirror sources = %+v, want store=todo/items state=ok as=items", readMirror.Sources)
	}
	var shownMirror protocol.ViewShowResult
	must("view show", command.ViewShowArgs{View: "mirror", Desktop: currentDesktop(t, w).ID}, &shownMirror)
	mirrorTile := testworld.Await(app, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
		return m.TileID == shownMirror.TileID && m.View != nil && slices.ContainsFunc(m.View.Values, func(v protocol.ViewValues) bool { return v.Source == "todo/items" })
	})
	if !slices.ContainsFunc(mirrorTile.View.Sources, func(s protocol.ViewSource) bool {
		return s.ID == "todo/items" && protocol.Deref(s.As) == "items"
	}) {
		t.Fatalf("mirror tile sources = %+v, want todo/items with default as=items", mirrorTile.View.Sources)
	}

	// 3. Built-in override refuses own store=, and restore --original removes leftover files + clears answers + updates open tile.
	var exported protocol.ViewExportResult
	must("view export", command.ViewExportArgs{View: "sessions"}, &exported)
	exportedView, _ := exported.Files["view.md"].(string)
	stampLine := strings.SplitN(exportedView, "\n", 2)[0] + "\n"

	badOverrideDir := w.Path("sessions-bad-store")
	writeViewFolder(t, badOverrideDir, map[string]string{
		"view.md": stampLine + "# Sessions\n\n:::data store=\"items\"\ntext: text\n:::\n",
	})
	if err := run("view edit", command.ViewEditArgs{View: "sessions", From: badOverrideDir, Note: "add store"}, nil); err == nil || !strings.Contains(err.Error(), "cannot keep a store") {
		t.Fatalf("editing built-in sessions with own store returned %v, want refusal", err)
	}

	var shownSessions protocol.ViewShowResult
	must("view show", command.ViewShowArgs{View: "sessions", Desktop: currentDesktop(t, w).ID}, &shownSessions)
	testworld.Await(app, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
		return m.TileID == shownSessions.TileID && m.View != nil
	})

	overrideDir := w.Path("sessions-override")
	overrideText := stampLine + "# Custom sessions\n\n:::data file=\"extra.json\" as=\"extra\"\n:::\n\n:::data store=\"todo/items\"\n:::\n\n:::question-text note\nNote\n:::\n"
	writeViewFolder(t, overrideDir, map[string]string{
		"view.md":    overrideText,
		"extra.json": `{"hello":"world"}`,
	})
	must("view edit", command.ViewEditArgs{View: "sessions", From: overrideDir, Note: "custom"}, nil)
	customTile := testworld.Await(app, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
		return m.TileID == shownSessions.TileID && strings.Contains(m.Content, "# Custom sessions") && m.Answers != nil
	})
	extraFileOnDisk := filepath.Join(filepath.Dir(customTile.Path), "extra.json")
	if _, err := os.Stat(extraFileOnDisk); err != nil {
		t.Fatalf("expected override extra.json at %s: %v", extraFileOnDisk, err)
	}
	answerView(t, app, viewTileOf{desktop: customTile.DesktopID, tile: customTile.TileID}, protocol.ViewAnswer{Part: protocol.Ptr("note"), Text: protocol.Ptr("override draft")})
	testworld.Await(app, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
		return m.TileID == shownSessions.TileID && m.Answers != nil && len(m.Answers.Drafts) == 1
	})

	mark := len(app.Log())
	must("view restore", command.ViewRestoreArgs{View: "sessions", Original: true}, nil)
	if _, err := os.Stat(extraFileOnDisk); !os.IsNotExist(err) {
		t.Fatalf("leftover override file %s still exists after restore --original (err=%v)", extraFileOnDisk, err)
	}
	restoredTile := testworld.AwaitSince(app, mark, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
		return m.TileID == shownSessions.TileID && !strings.Contains(m.Content, "# Custom sessions") && m.Answers != nil && len(m.Answers.Drafts) == 0
	})
	if restoredTile.View == nil {
		t.Fatalf("restored built-in tile has nil view: %+v", restoredTile)
	}

	// 4. Another profile calling view read --path on home's kept view file must not read home's SQLite store.
	other := createProfile(app, "Other")
	if err := w.InjectSession("s-other", "s-other", w.Path("other-work"), "claude", other.ID); err != nil {
		t.Fatalf("inject other session: %v", err)
	}
	var readCross protocol.ViewReadResult
	if err := cli.RunCommand("view read", "s-other", command.ViewReadArgs{Path: readTodo.Path}, &readCross); err != nil {
		t.Fatalf("cross-profile view read --path: %v", err)
	}
	if strings.Contains(string(mustJSON(t, readCross.Values)), "buy bread") {
		t.Fatalf("cross-profile view read --path leaked home's store items: %+v", readCross.Values)
	}
	if !slices.ContainsFunc(readCross.Problems, func(p protocol.ViewProblem) bool { return strings.Contains(p.Text, "only a kept view has a store") }) {
		t.Fatalf("cross-profile view read --path problems = %+v, want unkept store problem", readCross.Problems)
	}

	// 5. Deleting todo updates mirror's open shared-store tile from ok to failed.
	deleteMark := len(app.Log())
	must("view delete", command.ViewDeleteArgs{View: "todo"}, nil)
	testworld.AwaitSince(app, deleteMark, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
		return m.TileID == shownMirror.TileID && m.View != nil && slices.ContainsFunc(m.View.Sources, func(s protocol.ViewSource) bool {
			return s.ID == "todo/items" && s.State == protocol.ViewSourceStateFailed
		})
	})
}

func mustJSON(t *testing.T, v any) []byte {
	t.Helper()
	b, err := json.Marshal(v)
	if err != nil {
		t.Fatal(err)
	}
	return b
}

func TestKeptViewUnplacedTileResolvesAfterOutpostPlacementAndSerializesReads(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		const farViewText = "# Far view\n\n:::data run=\"./status.sh\" as=\"s\"\n:::\n"
		const placedFolder = "/far/views/far-view"
		const placedPath = placedFolder + "/view.md"

		var mu sync.Mutex
		writes := 0
		writeStarted := make(chan struct{}, 1)
		releaseWrite := make(chan struct{})
		farConnCh := make(chan *bridge.Conn, 1)

		startFarOutpostWith(t, w, func(c *bridge.Conn) {
			select {
			case farConnCh <- c:
			default:
			}
		}, bridge.Handlers{daemon.BridgeCall: func(_ *bridge.Conn, incoming bridge.NewChannel) {
			bridge.Answer(incoming, func(_ context.Context, raw []byte) (any, error) {
				var call struct {
					Cmd       string   `json:"cmd"`
					Documents []string `json:"documents"`
					Path      string   `json:"path"`
				}
				if err := json.Unmarshal(raw, &call); err != nil {
					return nil, err
				}
				switch call.Cmd {
				case protocol.CmdViewFolderRead:
					return protocol.ViewFolder{
						Files: protocol.RecordString{
							"view.md":   base64.StdEncoding.EncodeToString([]byte(farViewText)),
							"status.sh": base64.StdEncoding.EncodeToString([]byte("#!/bin/sh\necho '{}'\n")),
						},
						Missing: []string{},
						Bytes:   len(farViewText),
					}, nil
				case protocol.CmdViewFolderWrite:
					mu.Lock()
					writes++
					attempt := writes
					mu.Unlock()
					if attempt == 1 {
						return nil, errors.New("outpost busy")
					}
					select {
					case writeStarted <- struct{}{}:
					default:
					}
					<-releaseWrite
					return protocol.ViewFolderWritten{Folder: placedFolder}, nil
				case protocol.CmdTileDocumentsWatch:
					versions := protocol.TileDocumentVersions{Documents: []protocol.TileDocumentVersion{}}
					for _, p := range call.Documents {
						versions.Documents = append(versions.Documents, protocol.TileDocumentVersion{Path: p, Version: 1})
					}
					return versions, nil
				case protocol.CmdTileDocumentRead:
					checked := viewlang.Check(farViewText, viewlang.Folder{})
					return protocol.TileDocument{
						Content: farViewText,
						Version: 1,
						View: &protocol.ViewDocument{
							Language: checked.Language,
							Parts:    checked.Parts,
							Problems: checked.Problems,
							Sources:  []protocol.ViewSource{{ID: "./status.sh", Kind: protocol.ViewSourceKindRun, Data: true, As: protocol.Ptr("s"), State: protocol.ViewSourceStateWaiting}},
							Values:   []protocol.ViewValues{},
							Commands: []protocol.ViewRunCommand{},
						},
					}, nil
				}
				return struct{}{}, nil
			})
		}})

		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "surfaces_enabled", "true")
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: farDestination})
		host := testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
			return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
		}).Outposts[0].ID
		farConn := <-farConnCh

		// Keep view from the outpost over the bridge forward channel while CmdViewFolderWrite #1 fails, leaving views.folder == "".
		keepArgs := mustJSON(t, command.ViewKeepArgs{Path: "/far/src/view.md", Name: "far-view"})
		frame := mustJSON(t, protocol.RunCommandMessage{
			Cmd: protocol.CmdRunCommand, Command: "view keep", SessionID: protocol.Ptr(protocol.SessionID("s1")), Args: json.RawMessage(keepArgs),
		})
		ch, reqs, err := farConn.Open(context.Background(), "forward", []byte(`{"caller":"s1"}`))
		if err != nil {
			t.Fatalf("open forward channel: %v", err)
		}
		go bridge.DiscardRequests(reqs)
		if _, err := ch.Write(append(frame, '\n')); err != nil {
			t.Fatalf("write forward frame: %v", err)
		}
		var keepReply protocol.Response
		if err := json.NewDecoder(ch).Decode(&keepReply); err != nil || !keepReply.Ok {
			t.Fatalf("outpost view keep: ok=%v error=%q refusal=%+v err=%v", keepReply.Ok, protocol.Deref(keepReply.Error), keepReply.Refusal, err)
		}
		_ = ch.Close()

		// Show the unplaced kept view on the current desktop: tile must emit waiting/error state rather than staying blank.
		var shown protocol.ViewShowResult
		if err := cli.RunCommand("view show", "s1", command.ViewShowArgs{View: "far-view", Desktop: currentDesktop(t, w).ID}, &shown); err != nil {
			t.Fatalf("view show: %v", err)
		}
		waiting := testworld.Await(app, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return m.TileID == shown.TileID && m.Error != nil
		})
		if !strings.Contains(*waiting.Error, "not been given it yet") {
			t.Fatalf("unplaced tile error = %q, want waiting message", *waiting.Error)
		}
		// Placement #2 is now in flight on the outpost; start a concurrent view read and verify it waits for placement.
		<-writeStarted
		type readOutcome struct {
			res protocol.ViewReadResult
			err error
		}
		readDone := make(chan readOutcome, 1)
		go func() {
			var res protocol.ViewReadResult
			err := cli.RunCommand("view read", "s1", command.ViewReadArgs{View: "far-view"}, &res)
			readDone <- readOutcome{res: res, err: err}
		}()

		w.advance(time.Second)
		select {
		case early := <-readDone:
			t.Fatalf("view read returned before in-flight placement finished: res=%+v err=%v", early.res, early.err)
		default:
		}

		mark := len(app.Log())
		close(releaseWrite)
		out := <-readDone
		if out.err != nil {
			t.Fatalf("view read after serialized placement failed: %v", out.err)
		}
		if out.res.Path != placedPath || out.res.Text != farViewText {
			t.Fatalf("view read returned path=%q text=%q, want %q", out.res.Path, out.res.Text, placedPath)
		}

		// Without any arrangement change, the tile must re-resolve to placedPath and deliver the view cleanly.
		resolved := testworld.AwaitSince(app, mark, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return m.TileID == shown.TileID && m.Error == nil && m.Path == placedPath && m.Content == farViewText
		})
		if protocol.Deref(resolved.Host) != host {
			t.Errorf("resolved tile host = %q, want %q", protocol.Deref(resolved.Host), host)
		}
	})
}
