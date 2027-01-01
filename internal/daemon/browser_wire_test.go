package daemon_test

import (
	"net/http"
	"reflect"
	"slices"
	"strings"
	"testing"

	"nhooyr.io/websocket"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const (
	browserHostToken = "browser-host-secret"
	browserTile      = "tile-browser"
)

func TestBrowserCommandsRefuseWhatTheHostCannotRun(t *testing.T) {
	w := newWorld(t)
	cli := w.Client()

	for _, url := range []string{"", "file:///tmp/index.html", "javascript:alert(1)", "https://"} {
		if err := cli.OpenBrowser(url, ""); err == nil {
			t.Errorf("attn browser open %q succeeded, want it refused", url)
		}
	}
	for _, tc := range []struct {
		name, action, params, want string
	}{
		{"an unknown action", "submit", "", "unsupported action"},
		{"a timeout above the maximum", "snapshot", `{"timeout":120001}`, "timeout cannot exceed"},
		{"params that are not an object", "find_element", "null", "JSON object"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if _, err := cli.BrowserCommand(tc.action, tc.params, ""); err == nil || !strings.Contains(err.Error(), tc.want) {
				t.Errorf("browser %s = %v, want it refused naming %q", tc.action, err, tc.want)
			}
		})
	}
	for _, action := range []string{"snapshot", "reload", "navigate", "screenshot", "find_element", "perform_actions", "get_all_cookies", "print_page", "wait_for"} {
		if _, err := cli.BrowserCommand(action, `{"url":"https://example.com"}`, ""); err == nil || !strings.Contains(err.Error(), "no browser tile is open") {
			t.Errorf("browser %s = %v, want it accepted up to finding its browser tile", action, err)
		}
	}
}

func TestAttnBrowserOpenDocksBesideTheFocusedAgent(t *testing.T) {
	t.Setenv("ATTN_BROWSER_HOST_TOKEN", browserHostToken)
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	app.LeaveHome()
	host := browserHostPeer(w, "", browserHostToken)
	shop, shopDesktop, shopPane := w.RequestSpawn(app, shellHarness, w.Path("shop"))
	focusAgent(t, w, app, string(shop.ID))

	openBrowserOnHost(t, cli, host, "  http://localhost:3000/path  ", "")
	awaitBrowserTile(t, app, shopDesktop, "http://localhost:3000/path")

	openBrowserOnHost(t, cli, host, "http://localhost:3000/path", "")
	awaitBrowserNavigation(host, shopDesktop, "http://localhost:3000/path")
	if leaves := desktopTree(t, desktopOfDelegate(t, w, shopDesktop)).leafIDs(); len(leaves) != 2 || leaves[0] != shopPane {
		t.Errorf("after opening the same URL the desktop holds %v, want the pane and one browser tile", leaves)
	}

	closeFromApp(app, string(shop.ID))
	openBrowserOnHost(t, cli, host, "https://example.com/retargeted", "the browser tile on desktop "+shopDesktop+" is not loaded")
	awaitBrowserTile(t, app, shopDesktop, "https://example.com/retargeted")
	awaitBrowserNavigation(host, shopDesktop, "https://example.com/retargeted")
}

func TestBrowserControlIsBrokeredToTheHostThatWasAsked(t *testing.T) {
	t.Setenv("ATTN_BROWSER_HOST_TOKEN", browserHostToken)
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	shop, shopDesktop, _ := w.RequestSpawn(app, shellHarness, w.Path("shop"))
	docs, _, _ := w.RequestSpawn(app, shellHarness, w.Path("docs"))
	for _, session := range []string{string(shop.ID), string(docs.ID)} {
		if err := cli.OpenBrowser("http://localhost:3000", protocol.SessionID(session)); err != nil {
			t.Fatalf("open a browser for %s: %v", session, err)
		}
	}
	focusAgent(t, w, app, string(shop.ID))
	spoof := browserHostPeer(w, "", browserHostToken)
	host := browserHostPeer(w, "", browserHostToken)

	answered := make(chan browserControlAnswer, 1)
	go func() {
		data, err := w.Client().BrowserType("#query", "browser text", "")
		answered <- browserControlAnswer{data, err}
	}()
	request := testworld.Await(host, protocol.EventBrowserControlRequest, func(r protocol.BrowserControlRequestMessage) bool { return r.Action == "type" })
	if request.DesktopID != shopDesktop || protocol.Deref(request.Selector) != "#query" || protocol.Deref(request.Text) != "browser text" {
		t.Errorf("the host was asked %+v, want to type into #query on %s", request, shopDesktop)
	}
	spoof.Send(protocol.BrowserControlResultMessage{Cmd: protocol.CmdBrowserControlResult, RequestID: request.RequestID, Success: true, Data: protocol.Ptr("spoofed")})
	browserPeerCaughtUp(spoof)
	large := strings.Repeat("A", 2<<20)
	host.Send(protocol.BrowserControlResultMessage{Cmd: protocol.CmdBrowserControlResult, RequestID: request.RequestID, Success: true, Data: protocol.Ptr(large)})
	if got := <-answered; got.err != nil || got.data != large {
		t.Errorf("the CLI got %d bytes (%v), want the host's %d-byte result and not the spoof's", len(got.data), got.err, len(large))
	}

	ordinary := w.App()
	ordinary.Send(protocol.PtyInputMessage{Cmd: protocol.CmdPtyInput, ID: protocol.TerminalID(ordinary.Terminal(string(shop.ID))), Data: strings.Repeat("x", protocol.MaxSocketFrameBytes)})
	if status := ordinary.Closed(); status.Code != websocket.StatusMessageTooBig {
		t.Errorf("an app peer sending a message past the command-sized limit was closed with %d, want %d", status.Code, websocket.StatusMessageTooBig)
	}
	exitShells(app, string(shop.ID), string(docs.ID))
}

func TestABrowserCommandGoesToTheWindowThatShowsTheProfileOfItsCaller(t *testing.T) {
	t.Setenv("ATTN_BROWSER_HOST_TOKEN", browserHostToken)
	w := newWorld(t)
	app := w.App()
	home, side := app.SelectedProfile(), createProfile(app, "Side")
	first := browserHostPeer(w, "", browserHostToken)
	selectProfile(first, string(side.ID))
	newest := browserHostPeer(w, "", browserHostToken)
	selectProfile(newest, home)
	cli := w.Client().WithGardenProfile(string(side.ID), "")

	answer := func(window *testworld.Peer, mark int, action string) {
		t.Helper()
		asked := testworld.AwaitSince(window, mark, protocol.EventBrowserControlRequest, func(r protocol.BrowserControlRequestMessage) bool { return r.Action == action })
		if asked.DesktopID != side.CurrentDesktopID {
			t.Errorf("a command from profile Side asked to %s on desktop %s, want its own %s", action, asked.DesktopID, side.CurrentDesktopID)
		}
		window.Send(protocol.BrowserControlResultMessage{Cmd: protocol.CmdBrowserControlResult, RequestID: asked.RequestID, Success: true, Data: protocol.Ptr("done")})
	}
	run := func(command func() error, window *testworld.Peer, action string) {
		t.Helper()
		mark, ran := len(window.Log()), make(chan error, 1)
		go func() { ran <- command() }()
		answer(window, mark, action)
		if err := <-ran; err != nil {
			t.Fatalf("%s from profile Side: %v", action, err)
		}
	}
	look := func() error {
		_, err := cli.BrowserCommand("snapshot", "", "")
		return err
	}
	run(func() error { return cli.OpenBrowser("http://localhost:3000", "") }, first, "get_url")
	run(look, first, "snapshot")
	selectProfile(first, home)
	run(look, newest, "snapshot")
}

func TestOnlyTheAppWithTheHostTokenAndNoWebOriginBecomesTheBrowserHost(t *testing.T) {
	t.Setenv("ATTN_BROWSER_HOST_TOKEN", browserHostToken)
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	shop, _, _ := w.RequestSpawn(app, shellHarness, w.Path("shop"))
	if err := cli.OpenBrowser("http://localhost:3000", shop.ID); err != nil {
		t.Fatalf("open a browser: %v", err)
	}
	focusAgent(t, w, app, string(shop.ID))

	for _, tc := range []struct {
		origin, token string
		host          bool
	}{
		{"http://localhost:3000", browserHostToken, false},
		{"http://127.0.0.1:5173", browserHostToken, false},
		{"", "wrong-secret", false},
		{"", browserHostToken, true},
	} {
		t.Run(tc.origin+" "+tc.token, func(t *testing.T) {
			candidate := browserHostPeer(w, tc.origin, tc.token)
			defer candidate.Close()
			answered := make(chan browserControlAnswer, 1)
			go func() {
				data, err := cli.BrowserCommand("snapshot", "", "")
				answered <- browserControlAnswer{data, err}
			}()
			if !tc.host {
				if got := <-answered; got.err == nil || !strings.Contains(got.err.Error(), "no in-app browser host is connected") {
					t.Errorf("with only this peer connected browser control = %q, %v; want no browser host", got.data, got.err)
				}
				return
			}
			request := testworld.Await(candidate, protocol.EventBrowserControlRequest, func(r protocol.BrowserControlRequestMessage) bool { return r.Action == "snapshot" })
			candidate.Send(protocol.BrowserControlResultMessage{Cmd: protocol.CmdBrowserControlResult, RequestID: request.RequestID, Success: true, Data: protocol.Ptr("page")})
			if got := <-answered; got.err != nil || got.data != "page" {
				t.Errorf("browser control = %q, %v; want the host's answer", got.data, got.err)
			}
		})
	}
	exitShells(app, string(shop.ID))
}

type browserControlAnswer struct {
	data string
	err  error
}

func browserHostPeer(w *world, origin, token string) *testworld.Peer {
	w.T.Helper()
	header := http.Header{}
	if origin != "" {
		header.Set("Origin", origin)
	}
	p := w.Connect(protocol.ClientHelloMessage{
		Cmd:              protocol.CmdClientHello,
		ClientKind:       protocol.ClientKindNativeApp,
		Version:          "protocol-" + protocol.ProtocolVersion,
		Capabilities:     []string{protocol.CapabilityBrowserHost},
		ClientToken:      protocol.Ptr(config.ClientToken()),
		BrowserHostToken: protocol.Ptr(token),
	}, header)
	testworld.Await[protocol.InitialStateMessage](p, protocol.EventInitialState, nil)
	return p
}

func openBrowserOnHost(t *testing.T, cli *client.Client, host *testworld.Peer, url, pageError string) {
	t.Helper()
	opened := make(chan error, 1)
	go func() { opened <- cli.OpenBrowser(url, "") }()
	asked := testworld.Await(host, protocol.EventBrowserControlRequest, func(r protocol.BrowserControlRequestMessage) bool { return r.Action == "get_url" })
	select {
	case err := <-opened:
		t.Fatalf("attn browser open %q answered %v before its page answered", url, err)
	default:
	}
	answer := protocol.BrowserControlResultMessage{Cmd: protocol.CmdBrowserControlResult, RequestID: asked.RequestID, Success: true, Data: protocol.Ptr(strings.TrimSpace(url))}
	if pageError != "" {
		answer = protocol.BrowserControlResultMessage{Cmd: protocol.CmdBrowserControlResult, RequestID: asked.RequestID, Error: protocol.Ptr(pageError)}
	}
	host.Send(answer)
	if err := <-opened; err != nil {
		t.Fatalf("attn browser open %q: %v", url, err)
	}
}

func browserPeerCaughtUp(p *testworld.Peer) {
	p.T.Helper()
	homeSettings(p)
}

func awaitBrowserTile(t *testing.T, app *testworld.Peer, desktopID, url string) map[string]layoutNode {
	t.Helper()
	desktop := awaitDesktop(app, desktopID, func(d protocol.Desktop) bool {
		for _, tile := range desktopTree(t, d).tiles() {
			if tile.TileKind == "browser" && tile.TileParams == url {
				return true
			}
		}
		return false
	})
	return desktopTree(t, desktop).tiles()
}

func awaitBrowserNavigation(host *testworld.Peer, desktopID, url string) {
	host.T.Helper()
	testworld.Await(host, protocol.EventBrowserControlRequest, func(r protocol.BrowserControlRequestMessage) bool {
		return r.Action == "navigate" && r.DesktopID == desktopID && protocol.Deref(r.Text) == url
	})
}

func TestAnOpenLeavesAPinnedTabAndReusesTheOneTabItOpensBesideIt(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	shop, desktopID, _ := w.RequestSpawn(app, shellHarness, w.Path("shop"))
	focusAgent(t, w, app, string(shop.ID))
	open := func(url string) {
		t.Helper()
		if err := cli.OpenBrowser(url, ""); err != nil {
			t.Fatalf("attn browser open %s: %v", url, err)
		}
	}
	stored := func() layoutNode {
		t.Helper()
		return desktopTree(t, desktopOfDelegate(t, w, desktopID)).tiles()[browserTile]
	}
	open("https://mail.example/")
	pinned := protocol.BrowserTab{ID: "tab-mail", URL: "https://mail.example/", Pinned: protocol.Ptr(true)}
	if updated := updateBrowserTabs(app, desktopID, []protocol.BrowserTab{pinned}, nil); !updated.Success {
		t.Fatalf("storing one pinned tab: %s", protocol.Deref(updated.Error))
	}

	w.restart()
	app, cli = w.App(), w.Client()
	if got := stored(); !reflect.DeepEqual(got.Tabs, []protocol.BrowserTab{pinned}) || got.TileParams != pinned.URL {
		t.Fatalf("after a restart the tile holds tabs %+v at %q, want its one pinned tab", got.Tabs, got.TileParams)
	}
	if docked := dockOnDesktop(app, desktopOfDelegate(t, w, desktopID), protocol.DesktopDockTileMessage{TileID: browserTile, TileKind: "browser", Edge: protocol.LayoutDockEdgeLeft}); !docked.Success {
		t.Fatalf("docking the browser tile again: %s", protocol.Deref(docked.Error))
	}
	if got := stored(); !reflect.DeepEqual(got.Tabs, []protocol.BrowserTab{pinned}) {
		t.Errorf("docking the tile again left tabs %+v, want its one pinned tab", got.Tabs)
	}

	open("https://one.example/")
	first := stored()
	if len(first.Tabs) != 2 || !reflect.DeepEqual(first.Tabs[0], pinned) || first.Tabs[1].URL != "https://one.example/" || first.Tabs[1].Pinned != nil || first.TabShown != 1 {
		t.Fatalf("opening a page over a pinned tab left tabs %+v showing %d, want the page shown in a second tab", first.Tabs, first.TabShown)
	}
	if updated := updateBrowserTabs(app, desktopID, first.Tabs, protocol.Ptr(0)); !updated.Success {
		t.Fatalf("showing the pinned tab again: %s", protocol.Deref(updated.Error))
	}
	open("https://two.example/")
	second := stored()
	if len(second.Tabs) != 2 || !reflect.DeepEqual(second.Tabs[0], pinned) || second.Tabs[1].ID != first.Tabs[1].ID || second.Tabs[1].URL != "https://two.example/" || second.TabShown != 1 {
		t.Errorf("the next page left tabs %+v showing %d, want it shown in the same second tab", second.Tabs, second.TabShown)
	}
}

func TestABrowserTilesTabsSurviveARestartAndItsAddressIsTheShownTabs(t *testing.T) {
	t.Setenv("ATTN_BROWSER_HOST_TOKEN", browserHostToken)
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	shop, desktopID, _ := w.RequestSpawn(app, shellHarness, w.Path("shop"))
	focusAgent(t, w, app, string(shop.ID))
	if err := cli.OpenBrowser("https://one.example/", ""); err != nil {
		t.Fatalf("attn browser open: %v", err)
	}
	awaitBrowserTile(t, app, desktopID, "https://one.example/")

	tabs := []protocol.BrowserTab{
		{ID: "tab-1", URL: "https://one.example/", Title: protocol.Ptr("One")},
		{ID: "tab-2", URL: "https://two.example/docs?page=2", Title: protocol.Ptr("Two")},
		{ID: "tab-3", URL: "http://localhost:3000/"},
	}
	if updated := updateBrowserTabs(app, desktopID, tabs, protocol.Ptr(1)); !updated.Success {
		t.Fatalf("storing three tabs: %s", protocol.Deref(updated.Error))
	}

	w.restart()
	app = w.App()
	host := browserHostPeer(w, "", browserHostToken)
	browser := desktopTree(t, desktopOfDelegate(t, w, desktopID)).tiles()[browserTile]
	if !reflect.DeepEqual(browser.Tabs, tabs) || browser.TabShown != 1 || browser.TileParams != "https://two.example/docs?page=2" {
		t.Fatalf("after a restart the browser tile holds tabs %+v showing %d at %q, want the three tabs showing the second at its address", browser.Tabs, browser.TabShown, browser.TileParams)
	}

	if docked := dockOnDesktop(app, desktopOfDelegate(t, w, desktopID), protocol.DesktopDockTileMessage{TileID: browserTile, TileKind: "browser", Edge: protocol.LayoutDockEdgeLeft}); !docked.Success {
		t.Fatalf("docking the browser tile again: %s", protocol.Deref(docked.Error))
	}
	if after := desktopTree(t, desktopOfDelegate(t, w, desktopID)).tiles()[browserTile]; !reflect.DeepEqual(after.Tabs, tabs) || after.TabShown != 1 {
		t.Errorf("docking the tile again left tabs %+v showing %d, want them kept", after.Tabs, after.TabShown)
	}

	if machines := dockOnDesktop(app, desktopOfDelegate(t, w, desktopID), protocol.DesktopDockTileMessage{TileID: "tile-machines", TileKind: "machines", Edge: protocol.LayoutDockEdgeRight}); !machines.Success {
		t.Fatalf("docking a machines tile: %s", protocol.Deref(machines.Error))
	}
	tooManyTabs := make([]protocol.BrowserTab, 257)
	for i := range tooManyTabs {
		tooManyTabs[i] = protocol.BrowserTab{ID: "tab-" + strings.Repeat("0", 3) + string(rune('a'+i%26)) + string(rune('a'+(i/26)%26)), URL: "https://one.example/"}
	}
	for _, tc := range []struct {
		name   string
		update protocol.DesktopUpdateTileMessage
		want   string
	}{
		{"a tab that is not a web page", protocol.DesktopUpdateTileMessage{TileID: browserTile, TileTabs: []protocol.BrowserTab{tabs[0], {ID: "tab-file", URL: "file:///etc/hosts"}}}, "only http and https"},
		{"a shown index past the tabs", protocol.DesktopUpdateTileMessage{TileID: browserTile, TileTabs: tabs, TileTabShown: protocol.Ptr(3)}, "not one of the 3 tabs"},
		{"a negative shown index", protocol.DesktopUpdateTileMessage{TileID: browserTile, TileTabs: tabs, TileTabShown: protocol.Ptr(-1)}, "not one of the 3 tabs"},
		{"two tabs with one id", protocol.DesktopUpdateTileMessage{TileID: browserTile, TileTabs: []protocol.BrowserTab{tabs[0], {ID: "tab-1", URL: "https://two.example/"}}}, "used by two tabs"},
		{"a tab without an id", protocol.DesktopUpdateTileMessage{TileID: browserTile, TileTabs: []protocol.BrowserTab{tabs[0], {URL: "https://two.example/"}}}, "has no id"},
		{"a tab id past the length bound", protocol.DesktopUpdateTileMessage{TileID: browserTile, TileTabs: []protocol.BrowserTab{tabs[0], {ID: strings.Repeat("x", 129), URL: "https://two.example/"}}}, "id is too long"},
		{"more tabs than the bound", protocol.DesktopUpdateTileMessage{TileID: browserTile, TileTabs: tooManyTabs}, "at most 256"},
		{"tabs with an address", protocol.DesktopUpdateTileMessage{TileID: browserTile, TileTabs: tabs, TileParams: protocol.Ptr("https://one.example/")}, "send one of them"},
		{"a shown index without tabs", protocol.DesktopUpdateTileMessage{TileID: browserTile, TileTabShown: protocol.Ptr(0)}, "needs tile_tabs"},
		{"tabs on a tile that is not a browser", protocol.DesktopUpdateTileMessage{TileID: "tile-machines", TileTabs: tabs}, "only a browser tile has tabs"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			update := tc.update
			update.Cmd, update.DesktopID = protocol.CmdDesktopUpdateTile, desktopID
			refused := desktopAction(app, update)
			if refused.Success || !strings.Contains(protocol.Deref(refused.Error), tc.want) {
				t.Fatalf("update = %+v, want it refused naming %q", refused, tc.want)
			}
			tiles := desktopTree(t, desktopOfDelegate(t, w, desktopID)).tiles()
			if got := tiles[browserTile]; !reflect.DeepEqual(got.Tabs, tabs) || got.TabShown != 1 {
				t.Errorf("a refused update left tabs %+v showing %d, want them as stored", got.Tabs, got.TabShown)
			}
			if got := tiles["tile-machines"]; got.Tabs != nil {
				t.Errorf("the machines tile holds tabs %+v", got.Tabs)
			}
		})
	}
	t.Run("explicit empty tile_tabs", func(t *testing.T) {
		requestID := "empty-tabs"
		refused := testworld.Request(app, map[string]any{
			"cmd":        protocol.CmdDesktopUpdateTile,
			"request_id": requestID,
			"desktop_id": desktopID,
			"tile_id":    browserTile,
			"tile_tabs":  []any{},
		}, protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool { return r.RequestID == requestID })
		if refused.Success || !strings.Contains(protocol.Deref(refused.Error), "tile_tabs must not be empty") {
			t.Fatalf("empty tile_tabs update = %+v, want refusal naming tile_tabs must not be empty", refused)
		}
		if got := desktopTree(t, desktopOfDelegate(t, w, desktopID)).tiles()[browserTile]; !reflect.DeepEqual(got.Tabs, tabs) || got.TabShown != 1 {
			t.Errorf("an empty tile_tabs refusal left tabs %+v showing %d, want them as stored", got.Tabs, got.TabShown)
		}
	})

	openBrowserOnHost(t, cli, host, "https://agent.example/", "")
	awaitBrowserNavigation(host, desktopID, "https://agent.example/")
	browser = awaitBrowserTile(t, app, desktopID, "https://agent.example/")[browserTile]
	followed := slices.Clone(tabs)
	followed[1].URL = "https://agent.example/"
	if !reflect.DeepEqual(browser.Tabs, followed) {
		t.Errorf("after an agent opened a page the tabs are %+v, want the shown tab there and the others where they were", browser.Tabs)
	}

	if updated := desktopAction(app, protocol.DesktopUpdateTileMessage{Cmd: protocol.CmdDesktopUpdateTile, DesktopID: desktopID, TileID: browserTile, TileParams: protocol.Ptr("https://three.example/")}); !updated.Success {
		t.Fatalf("storing the shown tab's address: %s", protocol.Deref(updated.Error))
	}
	if got := desktopTree(t, desktopOfDelegate(t, w, desktopID)).tiles()[browserTile]; got.Tabs[1].URL != "https://three.example/" {
		t.Errorf("after the tile's address changed the shown tab is at %q, want https://three.example/", got.Tabs[1].URL)
	}

	if updated := updateBrowserTabs(app, desktopID, tabs[2:], nil); !updated.Success {
		t.Fatalf("storing one tab: %s", protocol.Deref(updated.Error))
	}
	if got := desktopTree(t, desktopOfDelegate(t, w, desktopID)).tiles()[browserTile]; got.Tabs != nil || got.TabShown != 0 || got.TileParams != "http://localhost:3000/" {
		t.Errorf("a tile closed down to one tab holds tabs %+v showing %d at %q, want no list at the one tab's address", got.Tabs, got.TabShown, got.TileParams)
	}

	if updated := updateBrowserTabs(app, desktopID, tabs, nil); !updated.Success {
		t.Fatalf("storing three tabs again: %s", protocol.Deref(updated.Error))
	}
	if updated := desktopAction(app, protocol.DesktopUpdateTileMessage{Cmd: protocol.CmdDesktopUpdateTile, DesktopID: desktopID, TileID: browserTile, TileParams: protocol.Ptr("")}); !updated.Success {
		t.Fatalf("dropping the tile's address: %s", protocol.Deref(updated.Error))
	}
	if got := desktopTree(t, desktopOfDelegate(t, w, desktopID)).tiles()[browserTile]; got.Tabs != nil || got.TabShown != 0 || got.TileParams != "" {
		t.Errorf("a tile left with an empty tab holds tabs %+v showing %d at %q, want no list and no address", got.Tabs, got.TabShown, got.TileParams)
	}
}

func updateBrowserTabs(app *testworld.Peer, desktopID string, tabs []protocol.BrowserTab, shown *int) protocol.ProfileActionResultMessage {
	app.T.Helper()
	return desktopAction(app, protocol.DesktopUpdateTileMessage{Cmd: protocol.CmdDesktopUpdateTile, DesktopID: desktopID, TileID: browserTile, TileTabs: tabs, TileTabShown: shown})
}
