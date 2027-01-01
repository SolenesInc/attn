package daemon_test

import (
	"encoding/json"
	"net/http"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"
	"nhooyr.io/websocket"

	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func currentAmong(m protocol.ProfileArrangementChangedMessage) protocol.Desktop {
	for _, desktop := range m.Desktops {
		if desktop.ID == m.Profile.CurrentDesktopID {
			return desktop
		}
	}
	return protocol.Desktop{}
}

func awaitShellStacks(app *testworld.Peer, since int, letters map[string]string) (stacks [][]string, active string) {
	app.T.Helper()
	arranged := testworld.AwaitSince(app, since, protocol.EventProfileArrangementChanged, func(m protocol.ProfileArrangementChangedMessage) bool {
		return len(currentAmong(m).Panes) == len(letters)
	})
	desktop := currentAmong(arranged)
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
	app.LeaveHome()
	first := w.Spawn(app, shellHarness, w.Path("first"))
	anchor := currentAmong(testworld.Await(app, protocol.EventProfileArrangementChanged, func(m protocol.ProfileArrangementChangedMessage) bool {
		return len(currentAmong(m).Panes) == 1
	})).Panes[0].PaneID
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

func TestAShellThatCannotStartShowsWhenAndWhyAndLeavesNoTraceWhenClosed(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	id := uuid.NewString()
	app.Send(protocol.SpawnSessionMessage{
		Cmd: protocol.CmdSpawnSession, ID: protocol.SessionID(id), Agent: string(shellHarness), Cwd: w.Path("missing"),
		ProfileID: protocol.ProfileID(app.SelectedProfile()), Placement: &protocol.SessionPlacement{}, Cols: 100, Rows: 30,
	})
	if result := awaitSpawnResult(app, id); result.Success {
		t.Fatalf("spawn_result = %+v, want the missing-directory failure", result)
	}
	failed := testworld.AwaitSession(app, id, func(x protocol.Session) bool { return strings.Contains(launchShape(x.Launch), "terminal:failed(") })
	for _, step := range failed.Launch.Steps {
		if protocol.Deref(step.StartedAt) == "" || protocol.Deref(step.FinishedAt) == "" {
			t.Errorf("the failed step ran from %q to %q, want both times", protocol.Deref(step.StartedAt), protocol.Deref(step.FinishedAt))
		}
	}

	closeShell(app, id)
	if err := w.Client().RunCommand("agent list", protocol.SessionID(id), nil, nil); err == nil {
		t.Errorf("the closed shell is still in the record of sessions, want no trace of a shell that never opened")
	}
}

func closeShell(app *testworld.Peer, id string) {
	app.T.Helper()
	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(id)})
	if closed := testworld.Await(app, protocol.EventSessionCloseResult, func(r protocol.SessionCloseResultMessage) bool { return string(r.SessionID) == id }); !closed.Accepted {
		app.T.Fatalf("closing %s = %+v, want it accepted", id, closed)
	}
}

func TestOnlyAnAppThatProvesItRunsHereMaySendAMessageOverEightMegabytes(t *testing.T) {
	w := newWorld(t)
	large := map[string]string{"cmd": protocol.CmdTerminalPointerActivity, "id": uuid.NewString(), "padding": strings.Repeat("x", 9<<20)}
	trusted := w.TrustedApp()
	trusted.Send(large)
	id := uuid.NewString()
	testworld.Request(trusted, protocol.BusStatusGetMessage{Cmd: protocol.CmdBusStatusGet, RequestID: id},
		protocol.EventBusStatusResult, func(m protocol.BusStatusResultMessage) bool { return m.RequestID == id })

	app := w.App()
	app.Send(large)
	if closed := app.Closed(); closed.Code != websocket.StatusMessageTooBig {
		t.Errorf("an app without the token was closed with %v, want its large message refused", closed)
	}
}
