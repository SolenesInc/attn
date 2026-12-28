package daemon_test

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"image"
	"image/png"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/machinevitals"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func dockTile(t *testing.T, app *testworld.Peer, desktop protocol.Desktop, id, kind, params string) {
	t.Helper()
	if docked := dockOnDesktop(app, desktop, protocol.DesktopDockTileMessage{
		Edge: protocol.LayoutDockEdgeRight, TileID: id, TileKind: kind, TileParams: protocol.Ptr(params),
	}); !docked.Success {
		t.Fatalf("docking %s: %s", id, protocol.Deref(docked.Error))
	}
}

func listedTiles(t *testing.T, cli *client.Client) map[string]protocol.TileListing {
	t.Helper()
	tiles := map[string]protocol.TileListing{}
	for _, tile := range runModule[protocol.TileListResult](t, cli, "tile ls", command.TileLsArgs{}).Tiles {
		tiles[tile.Tile] = tile
	}
	return tiles
}

func newTilesWorld(t *testing.T) (*mailWorld, protocol.Desktop) {
	t.Helper()
	m := newMailWorld(t, mailManifest)
	setSetting(t, m.app, "tile_calls_enabled", "true")
	desktop, _ := placedPane(t, m.world, "s1")
	return m, desktop
}

func TestAnAgentReadsAndCallsATileByWhatItShows(t *testing.T) {
	m, desktop := newTilesWorld(t)
	endEachWindow(m.world, machinevitals.WindowTimer)
	seed := plantForTools(t, m.world)
	doc := filepath.Join(t.TempDir(), "plan.md")
	writeMarkdownFile(t, doc)
	bot := newBotOn(t, m.app, m.cli, fakeagent.Claude)
	for id, tile := range map[string][2]string{
		"tile-seed":     {"seed", seed},
		"tile-bot":      {"module", fmt.Sprintf(`{"module":"bots","screen":"page","subject":{"bot":%q}}`, bot.ID)},
		"tile-bot-gone": {"module", `{"module":"bots","screen":"page","subject":{"bot":"bot-gone"}}`},
		"tile-doc":      {"markdown", doc},
		"tile-machines": {"machines", ""},
		"tile-mail":     {"module", `{"module":"mail","screen":"inbox"}`},
		"tile-video":    {"video", "/recordings/demo.mp4"},
	} {
		dockTile(t, m.app, desktop, id, tile[0], tile[1])
	}
	listed := listedTiles(t, m.cli)
	for id, want := range map[string][2]string{
		"tile-seed": {"seed", "Fix the flaky checkout test"}, "tile-doc": {"markdown", "plan.md"}, "tile-video": {"video", "demo.mp4"},
		"tile-machines": {"machines", "Machines"}, "tile-mail": {"module", "mail/inbox"},
		"tile-bot": {"module", "bots/page Ledger"}, "tile-bot-gone": {"module", "bots/page"},
	} {
		if got := listed[id]; got.Kind != want[0] || got.Title != want[1] || got.DesktopID != desktop.ID {
			t.Errorf("tile ls gives %s as %+v, want a %s titled %q on %s", id, got, want[0], want[1], desktop.ID)
		}
	}

	for _, tc := range []struct{ name, tool, script, want string }{
		{"a module's methods", "attn_record", `return tile_show({tile: "tile-mail"}).methods.map(m => m.name + ":" + m.effect).sort().join()`, "note:record,send:act,unread:read"},
		{"one module method", "attn_record", `return tile_show({tile: "tile-mail", method: "send"}).methods`, `[{"args":{"text":"string","to?":["string"]},"effect":"act","name":"send","result":{"count":"integer","id":"string"}}]`},
		{"one built-in method", "attn_record", `const [m] = tile_show({tile: "tile-doc", method: "read"}).methods; return [m.command, "path" in m.args, m.args["section?"], m.result.content]`, `["doc read",false,"string","string"]`},
		{"a seed's method", "attn_record", `return tile_call({tile: "tile-seed", method: "show"}).seed.title`, "Fix the flaky checkout test"},
		{"a method by its command's words", "attn_record", `return tile_call({tile: "tile-seed", method: "check add", args: {statement: "It retries."}}).error`, "acts"},
		{"a document's method", "attn_record", `return tile_call({tile: "tile-doc", method: "read"}).content.trim()`, "# plan.md"},
		{"a machine's method", "attn_record", `return tile_call({tile: "tile-machines", method: "ls"}).machines.length`, "1"},
		{"a module's read", "attn_record", `return tile_call({tile: "tile-mail", method: "unread"})`, `{"id":"call-1","count":1}`},
		{"a module's act through attn_record", "attn_record", `tile_call({tile: "tile-mail", method: "send", args: {text: "hi"}})`, "acts"},
		{"a module's act", "attn_do", `return tile_call({tile: "tile-mail", method: "send", args: {text: "hi"}, run: "r-1"}).count`, "2"},
		{"the same run again", "attn_do", `return tile_call({tile: "tile-mail", method: "send", args: {text: "hi"}, run: "r-1"}).count`, "2"},
		{"a seed's act through attn_record", "attn_record", `tile_call({tile: "tile-seed", method: "harvest", args: {reason: "Done"}})`, "acts"},
		{"the argument the tile fills", "attn_do", `tile_call({tile: "tile-seed", method: "show", args: {seed: "s-zzzzzz"}})`, "leave it out"},
		{"a run id for a built-in method", "attn_do", `tile_call({tile: "tile-seed", method: "show", run: "r-2"})`, "attn's own command"},
		{"an argument the method does not take", "attn_do", `tile_call({tile: "tile-seed", method: "show", args: {colour: "red"}})`, "bad_value"},
		{"a method the tile lacks", "attn_do", `tile_call({tile: "tile-mail", method: "burn"})`, "no_method"},
		{"a method only a person may run", "attn_do", `tile_call({tile: "tile-mail", method: "archive"})`, "not_allowed"},
	} {
		if text, _ := m.agent.script(t, tc.tool, tc.script); !strings.Contains(text, tc.want) {
			t.Errorf("%s: %s of %s answered %s, want %s", tc.name, tc.tool, tc.script, text, tc.want)
		}
	}
	heard := m.heard(t)
	if len(heard) != 2 {
		t.Fatalf("the program heard %v, want the read and one send", heard)
	}
	for _, call := range heard {
		if tile := jsonOf(t, call["tile"]); !strings.Contains(tile, "tile-mail") {
			t.Errorf("the program heard %v, want the tile it was called from", call)
		}
	}
}

func TestAnAgentGetsAModulesAnswerInTheJSONThatItsProgramWrote(t *testing.T) {
	m := newMailWorld(t, mailManifest+`
[command.quote]
effect  = "read"
allow   = ["agent"]
program = "adapter"
result  = "string"
`)
	setSetting(t, m.app, "tile_calls_enabled", "true")
	desktop, _ := placedPane(t, m.world, "s1")
	dockTile(t, m.app, desktop, "tile-mail", "module", `{"module":"mail","screen":"inbox"}`)
	for _, script := range []string{`tile_call({tile: "tile-mail", method: "quote"})`, `module_run({module: "mail", command: "quote"})`} {
		if text, _ := m.agent.script(t, "attn_record", script); !strings.Contains(text, `"<b>Rain & wind</b>"`) {
			t.Errorf("%s answered %s, want the program's string in its quotes", script, text)
		}
	}
}

func TestEveryTileCommandReadsATileOfAnotherProfileAsNotFound(t *testing.T) {
	m, _ := newTilesWorld(t)
	other := createProfile(m.app, "Other")
	theirs := m.AppOn(other.ID)
	dockTile(t, theirs, theirs.Initial.Desktops[0], "tile-theirs", "machines", "")
	for name, args := range map[string]any{
		"tile show":        command.TileShowArgs{Tile: "tile-theirs"},
		"tile call":        command.TileCallArgs{Tile: "tile-theirs", Method: "ls"},
		"tile shot":        command.TileShotArgs{Tile: "tile-theirs"},
		"tile press":       command.TilePressArgs{Tile: "tile-theirs", Keys: []string{"Down"}},
		"tile close":       command.TileCloseArgs{Tile: "tile-theirs"},
		"browser snapshot": command.BrowserSnapshotArgs{Tile: "tile-theirs"},
		"browser open":     command.BrowserOpenArgs{URL: "http://localhost:3000", Tile: "tile-theirs"},
	} {
		if code, message := refusedModule(t, m.cli, name, args); code != command.CodeNotFound {
			t.Errorf("%s of another profile's tile: %s %q, want not_found", name, code, message)
		}
	}
	if _, listed := listedTiles(t, m.cli)["tile-theirs"]; listed {
		t.Error("tile ls lists a tile of another profile")
	}
	kept := m.AppOn(other.ID).Initial.Desktops[0]
	if len(desktopTree(t, kept).tiles()) != 1 {
		t.Errorf("the other profile's desktop holds %v, want its tile still there", desktopTree(t, kept).tiles())
	}
}

func TestABrowserCommandActsOnTheTileItNamesAndOnTheSessionsOwnWithoutOne(t *testing.T) {
	t.Setenv("ATTN_BROWSER_HOST_TOKEN", browserHostToken)
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "tile_calls_enabled", "true")
	here, _ := placedPane(t, w, "s1")
	elsewhere := createDesktop(app, app.SelectedProfile())
	dockTile(t, app, here, browserTile, "browser", "https://example.com/first")
	dockTile(t, app, here, "tile-second", "browser", "https://example.com/second")
	dockTile(t, app, elsewhere, browserTile, "browser", "https://example.com/third")

	host := browserHostPeer(w, "", browserHostToken)
	for _, tc := range []struct{ named, desktop, tile string }{
		{"", here.ID, browserTile},
		{"tile-second", here.ID, "tile-second"},
		{here.ID + "/" + browserTile, here.ID, browserTile},
		{elsewhere.ID + "/" + browserTile, elsewhere.ID, browserTile},
	} {
		clicked := make(chan error, 1)
		mark := len(host.Log())
		go func() {
			clicked <- w.Client().RunCommand("browser click", "s1", command.BrowserClickArgs{Selector: "#buy", Tile: tc.named}, &protocol.BrowserResult{})
		}()
		asked := testworld.AwaitSince(host, mark, protocol.EventBrowserControlRequest, func(protocol.BrowserControlRequestMessage) bool { return true })
		host.Send(protocol.BrowserControlResultMessage{Cmd: protocol.CmdBrowserControlResult, RequestID: asked.RequestID, Success: true, Data: protocol.Ptr("clicked")})
		if err := <-clicked; err != nil {
			t.Fatalf("browser click in %q: %v", tc.named, err)
		}
		if asked.DesktopID != tc.desktop || asked.TileID != tc.tile {
			t.Errorf("a click in %q reached %s on %s, want %s on %s", tc.named, asked.TileID, asked.DesktopID, tc.tile, tc.desktop)
		}
	}

	code, message := refusedModule(t, cli, "tile show", command.TileShowArgs{Tile: browserTile})
	if code != "ambiguous_tile" || !strings.Contains(message, here.ID+"/"+browserTile) || !strings.Contains(message, elsewhere.ID+"/"+browserTile) {
		t.Errorf("an id two desktops hold: %s %q, want ambiguous_tile with both names", code, message)
	}
	dockTile(t, app, here, "tile-machines", "machines", "")
	if code, _ := refusedModule(t, cli, "browser click", command.BrowserClickArgs{Selector: "#buy", Tile: "tile-machines"}); code != "not_a_browser" {
		t.Errorf("a click in a machines tile: %s, want not_a_browser", code)
	}
}

func TestATileIsPicturedPressedAndClosedByItsName(t *testing.T) {
	m, desktop := newTilesWorld(t)
	_, pane := placedPane(t, m.world, "s1")
	doc := filepath.Join(t.TempDir(), "plan.md")
	writeMarkdownFile(t, doc)
	for id, tile := range map[string][2]string{
		"tile-machines": {"machines", ""},
		"tile-seed":     {"seed", plantForTools(t, m.world)},
		"tile-doc":      {"markdown", doc},
		"tile-notes":    {"notebook", ""},
		"tile-mail":     {"module", `{"module":"mail","screen":"inbox"}`},
	} {
		dockTile(t, m.app, desktop, id, tile[0], tile[1])
	}
	var encoded bytes.Buffer
	if err := png.Encode(&encoded, image.NewRGBA(image.Rect(0, 0, 3, 2))); err != nil {
		t.Fatal(err)
	}
	drawer := m.TrustedApp()
	windows := appShowingTile(drawer, base64.StdEncoding.EncodeToString(encoded.Bytes()), map[string]protocol.TileRefusal{pane: protocol.TileRefusalTerminal})
	out := m.Path("docs", "tile.png")
	done := make(chan error, 1)
	for _, tile := range []string{pane, "tile-machines"} {
		var taken protocol.TileShotResult
		go func() {
			done <- m.Client().RunCommand("tile shot", "s1", command.TileShotArgs{Tile: tile, To: out}, &taken)
		}()
		windows(tile, 1)
		if err := <-done; err != nil {
			t.Fatalf("tile shot %s: %v", tile, err)
		}
		if written, err := os.ReadFile(out); err != nil || !bytes.Equal(written, encoded.Bytes()) || taken.Width != 3 || taken.Height != 2 {
			t.Fatalf("tile shot %s saved %+v, %v, want the app's 3x2 picture", tile, taken, err)
		}
	}
	go func() {
		done <- m.Client().RunCommand("tile shot", "s1", command.TileShotArgs{Tile: pane, To: out}, &protocol.TileShotResult{})
	}()
	windows("", 1)
	if code, message := docRefusal(<-done); code != command.CodeNotShown || !strings.Contains(message, "terminal read") {
		t.Errorf("a shot of a terminal out of view: %s %q, want not_shown naming terminal read", code, message)
	}
	go func() {
		done <- m.Client().RunCommand("tile press", "s1", command.TilePressArgs{Tile: "tile-mail", At: "1,1"}, &protocol.TilePressResult{})
	}()
	windows("tile-mail", 1)
	if err := <-done; err != nil {
		t.Fatalf("tile press: %v", err)
	}
	for tile, instead := range map[string]string{
		pane: "terminal send", "tile-machines": "tile call", "tile-seed": "tile call", "tile-doc": "tile call", "tile-notes": "tile call",
	} {
		if code, message := refusedModule(t, m.cli, "tile press", command.TilePressArgs{Tile: tile, At: "1,1"}); code != command.CodeRefused || !strings.Contains(message, instead) {
			t.Errorf("a press in %s: %s %q, want it refused naming %s", tile, code, message, instead)
		}
	}

	if closed := runModule[protocol.TileCloseResult](t, m.cli, "tile close", command.TileCloseArgs{Tile: "tile-machines"}); !closed.Closed || closed.Tile != "tile-machines" {
		t.Errorf("tile close answered %+v", closed)
	}
	awaitDesktop(m.app, desktop.ID, func(d protocol.Desktop) bool { return len(desktopTree(t, d).tiles()) == 4 })
	if code, _ := refusedModule(t, m.cli, "tile close", command.TileCloseArgs{Tile: "tile-machines"}); code != command.CodeNotFound {
		t.Errorf("closing a closed tile: %s, want not_found", code)
	}
}

func TestWithTileCallsOffNoAgentHearsOfTilesAndBrowserCommandsKeepTheirText(t *testing.T) {
	s := newSessionTools(t)
	probe := `return JSON.stringify({
		functions: ["tile_ls", "tile_show", "tile_call", "tile_shot", "tile_press", "tile_close"].filter(name => name in globalThis),
		found: search({query: "tile call methods", limit: 20}).items.map(item => item.name).filter(name => name.startsWith("tile_")),
	})`
	type offered struct{ Functions, Found []string }
	hears := func() (offered, string) {
		t.Helper()
		text, failed := s.agent.script(t, "attn_record", probe)
		said, _ := scriptAnswer(t, text)
		var got offered
		if err := json.Unmarshal([]byte(said), &got); failed || err != nil {
			t.Fatalf("the probe answered %s (%v)", text, err)
		}
		rules, err := s.agent.tool(t, "skill", map[string]any{"command": "browser_click"}, nil)
		if err != nil {
			t.Fatal(err)
		}
		session, err := s.agent.connect(t)
		if err != nil {
			t.Fatal(err)
		}
		return got, session.InitializeResult().Instructions + resultText(rules)
	}

	off, text := hears()
	if len(off.Functions) != 0 || len(off.Found) != 0 || strings.Contains(text, "tile_") || strings.Contains(text, "tile?") {
		t.Errorf("with the setting off an agent is offered %+v and reads:\n%s", off, text)
	}
	for _, name := range []string{"tile_ls", "browser_click"} {
		if text, failed := s.agent.script(t, "attn_do", fmt.Sprintf("%s({selector: '#a', tile: 'tile-browser'})", name)); !failed {
			t.Errorf("with the setting off %s with a tile answered %s, want it refused", name, text)
		}
	}
	for name, args := range map[string]any{"tile ls": command.TileLsArgs{}, "browser snapshot": command.BrowserSnapshotArgs{Tile: "tile-browser"}} {
		err := s.w.Client().RunCommand(name, protocol.SessionID(s.session), args, &map[string]any{})
		if _, message := docRefusal(err); !strings.Contains(message, "tile_calls_enabled") {
			t.Errorf("%s with the setting off: %v, want it to name the setting", name, err)
		}
	}

	setSetting(t, s.app, "tile_calls_enabled", "true")
	on, text := hears()
	if len(on.Functions) != 6 || !slices.Contains(on.Found, "tile_call") || !strings.Contains(text, "tile_ls") || !strings.Contains(text, "tile?") {
		t.Errorf("with the setting on an agent is offered %+v and reads:\n%s", on, text)
	}
}

func TestATerminalTileRunsTerminalMethodsAndEndsItsShellWhenClosed(t *testing.T) {
	s := newSessionTools(t, "tile_calls_enabled")
	_, desktop, pane := s.w.RequestSpawn(s.app, shellHarness, s.w.Path("shop"))
	for _, script := range []string{
		fmt.Sprintf("return 'read ' + typeof tile_call({tile: %q, method: 'read'}).text", pane),
		fmt.Sprintf("return 'closed ' + tile_close({tile: %q}).closed", pane),
	} {
		if text, failed := s.agent.script(t, "attn_do", script); failed || !(strings.Contains(text, "read string") || strings.Contains(text, "closed true")) {
			t.Fatalf("%s answered %s", script, text)
		}
	}
	awaitDesktop(s.app, desktop, func(d protocol.Desktop) bool {
		return !slices.ContainsFunc(d.Panes, func(p protocol.DesktopPane) bool { return p.PaneID == pane })
	})
}
