package daemon_test

import (
	"encoding/json"
	"net/http"
	"slices"
	"testing"

	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func awaitShellStacks(app *testworld.Peer, since int, letters map[string]string) (stacks [][]string, active string) {
	app.T.Helper()
	arranged := testworld.AwaitSince(app, since, protocol.EventProfileArrangementChanged, func(m protocol.ProfileArrangementChangedMessage) bool {
		return len(m.Desktops) == 1 && len(m.Desktops[0].Panes) == len(letters)
	})
	desktop := arranged.Desktops[0]
	panes := map[string]string{}
	for _, pane := range desktop.Panes {
		panes[pane.PaneID] = letters[string(pane.SessionID)]
	}
	tree, err := layouttree.DecodeLayout(desktop.TreeJson)
	if err != nil {
		app.T.Fatal(err)
	}
	for _, column := range layouttree.Columns(tree) {
		var stack []string
		for _, leaf := range layouttree.LeafIDs(column) {
			stack = append(stack, panes[leaf])
		}
		stacks = append(stacks, stack)
	}
	return stacks, panes[desktop.ActivePaneID]
}

func TestAShellOpensAtTheOneItWasAskedForAndGivesTheFocusBackWhenItCloses(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	first := w.Spawn(app, shellHarness, w.Path("first"))
	anchor := testworld.Await(app, protocol.EventProfileArrangementChanged, func(m protocol.ProfileArrangementChangedMessage) bool {
		return len(m.Desktops) == 1 && len(m.Desktops[0].Panes) == 1
	}).Desktops[0].Panes[0].PaneID
	at := func(direction protocol.LayoutSplitDirection) func(*protocol.SpawnSessionMessage) {
		return func(m *protocol.SpawnSessionMessage) {
			m.Placement = &protocol.SessionPlacement{AnchorPaneID: &anchor, Direction: &direction}
		}
	}
	last := w.Spawn(app, shellHarness, w.Path("last"))
	below := w.Spawn(app, shellHarness, w.Path("below"), at(protocol.LayoutSplitDirectionHorizontal))
	beside := w.Spawn(app, shellHarness, w.Path("beside"), at(protocol.LayoutSplitDirectionVertical))
	letters := map[string]string{first: "first", last: "last", below: "below", beside: "beside"}

	stacks, active := awaitShellStacks(app, 0, letters)
	if want := [][]string{{"first", "below"}, {"beside"}, {"last"}}; !slices.EqualFunc(stacks, want, slices.Equal) || active != "beside" {
		t.Fatalf("the shells stand as %v with the focus on %q, want %v with the focus on beside", stacks, active, want)
	}

	mark := len(app.Log())
	app.TypeLine(beside, "exit")
	delete(letters, beside)
	stacks, active = awaitShellStacks(app, mark, letters)
	if want := [][]string{{"first", "below"}, {"last"}}; !slices.EqualFunc(stacks, want, slices.Equal) || active != "below" {
		t.Fatalf("after the focused shell closed they stand as %v with the focus on %q, want %v with the focus on below", stacks, active, want)
	}
}

func TestAShellIsToldWhichDaemonItBelongsTo(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	shell := w.Spawn(app, shellHarness, w.Path("shop"))

	app.TypeLine(shell, "echo home=$ATTN_SESSION_HOME data=$ATTN_DATA_DIR; echo socket=$ATTN_SOCKET_PATH")

	app.AwaitScreen(shell, "home="+w.Dir+" data="+w.Dir)
	app.AwaitScreen(shell, "socket="+w.Socket)
}

func TestHealthNamesTheDaemonAndItsData(t *testing.T) {
	w := newWorld(t)
	w.App()

	response, err := http.Get("http://" + w.WSAddr + "/health")
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	var health struct {
		Status     string `json:"status"`
		DataDir    string `json:"data_dir"`
		SocketPath string `json:"socket_path"`
		Instance   string `json:"instance"`
		MachineID  string `json:"machine_id"`
		Clients    int    `json:"ws_clients"`
	}
	if err := json.NewDecoder(response.Body).Decode(&health); err != nil {
		t.Fatal(err)
	}
	if health.Status != "ok" || health.DataDir != w.Dir || health.SocketPath != w.Socket || health.Instance != "default" || health.MachineID == "" || health.Clients != 1 {
		t.Fatalf("health is %+v, want the running daemon of %s with one client", health, w.Dir)
	}
	if kind, cache := response.Header.Get("Content-Type"), response.Header.Get("Cache-Control"); kind != "application/json" || cache != "no-store, max-age=0" {
		t.Fatalf("health is served as %q with Cache-Control %q, want JSON that nobody caches", kind, cache)
	}
}
