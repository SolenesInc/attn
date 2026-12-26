package daemon_test

import (
	"bufio"
	"context"
	"encoding/json"
	"io"
	"net"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func mustJSON(t *testing.T, v any) []byte {
	t.Helper()
	b, err := json.Marshal(v)
	if err != nil {
		t.Fatal(err)
	}
	return b
}

func runSurface[T any](t *testing.T, cli *client.Client, session protocol.SessionID, name string, args any) T {
	t.Helper()
	var out T
	if err := cli.RunCommand(name, session, args, &out); err != nil {
		t.Fatalf("%s: %v", name, err)
	}
	return out
}

func TestSessionSurfaceOpensFromFileSubmitsToInboxAndClosesWithSession(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "surfaces_enabled", "true")
	asker := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	agent := w.Launched(asker)
	app.TypeLine(asker, "open the deploy form")
	agent.Prompted()
	agent.Reply("Opening the form. <!-- attn:state=waiting_input -->")

	dir := t.TempDir()
	file := filepath.Join(dir, "deploy.surface.json")
	doc := `{
		"title": "Deploy form",
		"nodes": [
			{"id": "f", "k": "form", "p": {"submit": "Ship"}, "c": [
				{"id": "env", "k": "choice", "p": {"label": "Environment", "options": ["staging", "prod"], "recommended": "staging"}},
				{"id": "tag", "k": "field", "p": {"label": "Tag", "placeholder": "v2.0"}},
				{"id": "ok", "k": "check", "p": {"label": "Notify", "checked": true}}
			]}
		]
	}`
	if err := os.WriteFile(file, []byte(doc), 0o644); err != nil {
		t.Fatal(err)
	}

	mark := len(app.Log())
	opened := runSurface[protocol.SurfaceOpenResult](t, cli, protocol.SessionID(asker), "surface open", command.SurfaceOpenArgs{
		Path: file,
	})
	if !strings.HasPrefix(opened.Surface, "sf-") {
		t.Fatalf("opened surface id = %q, want sf-...", opened.Surface)
	}
	if opened.Address != "attn://surface/"+opened.Surface {
		t.Fatalf("address = %q, want attn://surface/%s", opened.Address, opened.Surface)
	}
	if opened.Nodes != 4 {
		t.Fatalf("nodes = %d, want 4", opened.Nodes)
	}

	testworld.AwaitSince(app, mark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
		return m.Module == "_surface" && slices.ContainsFunc(m.Changes, func(c protocol.ModuleDataChange) bool {
			return len(c.Path) >= 3 && c.Path[0] == opened.Surface && c.Path[1] == "nodes" && c.Path[2] == "f"
		})
	})

	read := runSurface[protocol.SurfaceReadResult](t, cli, protocol.SessionID(asker), "surface read", command.SurfaceReadArgs{
		Surface: opened.Surface,
	})
	for _, want := range []string{"Environment", "1. ( ) staging (recommended)", "Tag", "> v2.0", "[x] Notify", "(Ship)"} {
		if !strings.Contains(read.Plain, want) {
			t.Errorf("plain form missing %q:\n%s", want, read.Plain)
		}
	}

	reqID := "act-" + uuid.NewString()[:8]
	actionMark := len(app.Log())
	app.Send(protocol.SurfaceActionMessage{
		Cmd:       protocol.CmdSurfaceAction,
		ProfileID: app.SelectedProfile(),
		Surface:   opened.Surface,
		Action:    "submit",
		NodeID:    "f",
		RunID:     "run-1",
		RequestID: protocol.Ptr(reqID),
		Args: protocol.RecordUnknown{
			"surface": opened.Surface,
			"id":      "f",
			"values": map[string]any{
				"env": "prod",
				"tag": "v2.4.1",
				"ok":  true,
			},
		},
	})
	res := testworld.AwaitSince(app, actionMark, protocol.EventSurfaceActionResult, func(m protocol.SurfaceActionResultEvent) bool {
		return protocol.Deref(m.RequestID) == reqID
	})
	if !res.Success || res.Outcome == nil || *res.Outcome != protocol.ModuleCommandOutcomeOk {
		t.Fatalf("surface_action result = %+v, want success/ok", res)
	}

	typed := agent.Prompted()
	for _, want := range []string{"Deploy form", "prod", "v2.4.1"} {
		if !strings.Contains(typed, want) {
			t.Fatalf("expected submitted form value %q delivered to session inbox/prompt, got:\n%s", want, typed)
		}
	}

	readAfter := runSurface[protocol.SurfaceReadResult](t, cli, protocol.SessionID(asker), "surface read", command.SurfaceReadArgs{
		Surface: opened.Surface,
	})
	if len(readAfter.Answers) == 0 {
		t.Fatalf("expected surface read to include submitted answers, got %+v", readAfter)
	}

	closeMark := len(app.Log())
	if err := cli.Unregister(protocol.SessionID(asker)); err != nil {
		t.Fatalf("unregister %s: %v", asker, err)
	}
	testworld.AwaitSince(app, closeMark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
		return m.Module == "_surface" && slices.ContainsFunc(m.Changes, func(c protocol.ModuleDataChange) bool {
			return len(c.Path) == 1 && c.Path[0] == opened.Surface && c.Value == nil
		})
	})

	listed := runSurface[protocol.SurfaceListResult](t, cli, "", "surface ls", command.SurfaceLsArgs{})
	if len(listed.Surfaces) != 0 {
		t.Fatalf("expected 0 surfaces after session close, got %+v", listed.Surfaces)
	}
}

func TestSessionSurfaceStreamHelloOpsCallDoneAndClosedOnTileRemoval(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "surfaces_enabled", "true")

	conn, err := w.DialUnix()
	if err != nil {
		t.Fatalf("dial socket: %v", err)
	}
	defer conn.Close()

	start := protocol.SurfaceStreamMessage{
		Cmd:       protocol.CmdSurfaceStream,
		ProfileID: protocol.Ptr(app.SelectedProfile()),
		SessionID: protocol.Ptr(protocol.SessionID("s1")),
		Surface:   protocol.Ptr("demo"),
		Title:     protocol.Ptr("Demo stream"),
	}
	rawStart, _ := json.Marshal(start)
	if _, err := conn.Write(append(rawStart, '\n')); err != nil {
		t.Fatalf("write stream header: %v", err)
	}

	reader := bufio.NewReader(conn)
	ackLine, err := reader.ReadString('\n')
	if err != nil {
		t.Fatalf("read ack: %v", err)
	}
	var ack struct {
		OK        bool   `json:"ok"`
		Surface   string `json:"surface"`
		DesktopID string `json:"desktop_id"`
		TileID    string `json:"tile_id"`
		Error     string `json:"error"`
	}
	if err := json.Unmarshal([]byte(ackLine), &ack); err != nil || !ack.OK {
		t.Fatalf("stream ack failed: %q (%v)", ackLine, err)
	}

	if _, err := io.WriteString(conn, "{\"hello\":1}\n"); err != nil {
		t.Fatal(err)
	}
	helloLine, err := reader.ReadString('\n')
	if err != nil {
		t.Fatalf("read hello: %v", err)
	}
	for _, kind := range []string{"form", "choice", "steps", "facts", "table", "media"} {
		if !strings.Contains(helloLine, `"`+kind+`"`) {
			t.Errorf("hello reply missing kind %q: %s", kind, helloLine)
		}
	}

	mark := len(app.Log())
	if _, err := io.WriteString(conn, "{\"surface\":\"demo\",\"ops\":[[\"add\",\"btn\",null,null,{\"id\":\"btn\",\"k\":\"button\",\"p\":{\"label\":\"Ping\",\"actions\":{\"press\":\"ping\"}}}]]}\n"); err != nil {
		t.Fatal(err)
	}
	testworld.AwaitSince(app, mark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
		return m.Module == "_surface" && slices.ContainsFunc(m.Changes, func(c protocol.ModuleDataChange) bool {
			return len(c.Path) >= 3 && c.Path[0] == ack.Surface && c.Path[2] == "btn"
		})
	})

	reqID := "stream-act-1"
	actMark := len(app.Log())
	app.Send(protocol.SurfaceActionMessage{
		Cmd:       protocol.CmdSurfaceAction,
		ProfileID: app.SelectedProfile(),
		Surface:   ack.Surface,
		Action:    "ping",
		NodeID:    "btn",
		RunID:     "r-42",
		RequestID: protocol.Ptr(reqID),
	})
	callLine, err := reader.ReadString('\n')
	if err != nil {
		t.Fatalf("read call: %v", err)
	}
	if !strings.Contains(callLine, `"call":"r-42"`) || !strings.Contains(callLine, `"command":"ping"`) {
		t.Fatalf("unexpected call line: %s", callLine)
	}
	if _, err := io.WriteString(conn, "{\"done\":\"r-42\",\"outcome\":\"ok\"}\n"); err != nil {
		t.Fatal(err)
	}
	res := testworld.AwaitSince(app, actMark, protocol.EventSurfaceActionResult, func(m protocol.SurfaceActionResultEvent) bool {
		return protocol.Deref(m.RequestID) == reqID
	})
	if !res.Success || res.Outcome == nil || *res.Outcome != protocol.ModuleCommandOutcomeOk {
		t.Fatalf("stream action result = %+v, want ok", res)
	}

	app.Send(protocol.DesktopRemoveLeafMessage{
		Cmd:       protocol.CmdDesktopRemoveLeaf,
		DesktopID: ack.DesktopID,
		LeafID:    ack.TileID,
		RequestID: "rm-stream-tile-1",
	})
	closedLine, err := reader.ReadString('\n')
	if err != nil {
		t.Fatalf("read closed line: %v", err)
	}
	if strings.TrimSpace(closedLine) != `{"closed":"demo"}` {
		t.Fatalf("closed line = %q, want {\"closed\":\"demo\"}", closedLine)
	}
	if _, err := reader.ReadByte(); err != io.EOF {
		t.Fatalf("expected EOF after closed line, got %v", err)
	}
}

// submitAfterPress has the agent of session press Enter in the surface, then has the app send what the press submits. With
// no session, the person submits.
func submitAfterPress(t *testing.T, w *world, app *testworld.Peer, surface string, session protocol.SessionID, values map[string]any) protocol.SurfaceActionResultEvent {
	t.Helper()
	id := uuid.NewString()
	submitted := protocol.SurfaceActionMessage{
		Cmd: protocol.CmdSurfaceAction, ProfileID: app.SelectedProfile(), Surface: surface, Action: "submit", NodeID: "f",
		RunID: id, RequestID: &id, Args: protocol.RecordUnknown{"surface": surface, "id": "f", "values": values},
	}
	if session != "" {
		mark, done := len(app.Log()), make(chan error, 1)
		go func() {
			done <- w.Client().RunCommand("surface press", session, command.SurfacePressArgs{Surface: surface, Keys: []string{"Enter"}}, &map[string]any{})
		}()
		request := testworld.AwaitSince[protocol.TileRequestMessage](app, mark, protocol.EventTileRequest, nil)
		app.Send(protocol.TileResultMessage{Cmd: protocol.CmdTileResult, RequestID: request.RequestID, Success: true})
		if err := <-done; err != nil {
			t.Fatalf("surface press by %s: %v", session, err)
		}
		submitted.TileRequestID = &request.RequestID
	}
	return testworld.Request(app, submitted, protocol.EventSurfaceActionResult, func(e protocol.SurfaceActionResultEvent) bool {
		return protocol.Deref(e.RequestID) == id
	})
}

func TestAFormThatAnAgentSubmitsNamesTheAgentAndIsNotTheUsersAnswer(t *testing.T) {
	w := newWorld(t)
	app, cli := w.TrustedApp(), w.Client()
	placeSessions(t, w, app, cli, "s1", "s2")
	setSetting(t, app, "surfaces_enabled", "true")
	file := filepath.Join(t.TempDir(), "color.json")
	doc := `{"title": "Pick a color", "nodes": [{"id": "f", "k": "form", "p": {"submit": "Send"}, "c": [
		{"id": "ink", "k": "choice", "p": {"options": ["Teal", "Ochre"]}}]}]}`
	if err := os.WriteFile(file, []byte(doc), 0o644); err != nil {
		t.Fatal(err)
	}
	surface := runSurface[protocol.SurfaceOpenResult](t, cli, "s1", "surface open", command.SurfaceOpenArgs{Path: file}).Surface

	for _, sent := range []struct {
		by      protocol.SessionID
		ink     string
		says    string
		asUsers bool
	}{
		{"", "Ochre", "The user submitted", true},
		{"s2", "Teal", "Agent s2 submitted", false},
		{"s1", "Teal", "Agent s1 submitted", false},
	} {
		if res := submitAfterPress(t, w, app, surface, sent.by, map[string]any{"ink": sent.ink}); !res.Success || protocol.Deref(res.Outcome) != protocol.ModuleCommandOutcomeOk {
			t.Fatalf("submitting by %q = %+v, want ok", sent.by, res)
		}
		items := readInbox(t, cli, "s1", 10).Items
		if len(items) != 1 {
			t.Fatalf("submitting by %q left %d items in the inbox, want 1: %+v", sent.by, len(items), items)
		}
		want := sent.says + ` "Pick a color" (` + surface + "):\n"
		if !strings.HasPrefix(items[0].Content, want) || !strings.Contains(items[0].Content, sent.ink) {
			t.Errorf("submitting by %q reads %q, want %q and %s", sent.by, items[0].Content, want, sent.ink)
		}
		if asUsers := inbox.UsersVoice(inbox.Kind(items[0].Kind), nil); asUsers != sent.asUsers {
			t.Errorf("submitting by %q arrives as %s, in the user's voice: %t, want %t", sent.by, items[0].Kind, asUsers, sent.asUsers)
		}
		read := runSurface[protocol.SurfaceReadResult](t, cli, "s1", "surface read", command.SurfaceReadArgs{Surface: surface})
		if got := string(mustJSON(t, read.Answers)); !strings.Contains(got, "Ochre") || strings.Contains(got, "Teal") {
			t.Errorf("after submitting by %q the surface keeps the answers %s, want the user's", sent.by, got)
		}
	}
}

func TestAScriptReadsWhichAgentPressedInItsSurface(t *testing.T) {
	w := newWorld(t)
	app, cli := w.TrustedApp(), w.Client()
	placeSessions(t, w, app, cli, "s1", "s2")
	setSetting(t, app, "surfaces_enabled", "true")
	conn, err := w.DialUnix()
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	start := mustJSON(t, protocol.SurfaceStreamMessage{
		Cmd: protocol.CmdSurfaceStream, ProfileID: protocol.Ptr(app.SelectedProfile()), SessionID: protocol.Ptr(protocol.SessionID("s1")),
		Surface: protocol.Ptr("demo"), Title: protocol.Ptr("Demo"),
	})
	if _, err := conn.Write(append(start, '\n')); err != nil {
		t.Fatal(err)
	}
	lines := json.NewDecoder(conn)
	var opened struct {
		Surface string `json:"surface"`
	}
	if err := lines.Decode(&opened); err != nil || opened.Surface == "" {
		t.Fatalf("opening the stream = %+v (%v)", opened, err)
	}

	for _, by := range []struct {
		session protocol.SessionID
		agent   any
	}{{"s2", "Agent s2"}, {"", nil}} {
		done := make(chan protocol.SurfaceActionResultEvent, 1)
		go func() { done <- submitAfterPress(t, w, app, opened.Surface, by.session, map[string]any{}) }()
		var call map[string]any
		if err := lines.Decode(&call); err != nil {
			t.Fatal(err)
		}
		if call["command"] != "submit" || call["agent"] != by.agent {
			t.Errorf("the script reads %v, want submit by %v", call, by.agent)
		}
		answer := mustJSON(t, map[string]any{"done": call["call"], "outcome": "ok"})
		if _, err := conn.Write(append(answer, '\n')); err != nil {
			t.Fatal(err)
		}
		if res := <-done; !res.Success {
			t.Errorf("the press by %q = %+v, want ok", by.session, res)
		}
	}
}

func TestSessionSurfacesStayIsolatedAcrossProfilesAndRefuseWhenDisabled(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")

	file := filepath.Join(t.TempDir(), "one.json")
	if err := os.WriteFile(file, []byte(`{"nodes":[{"id":"t","k":"text","p":{"text":"hi"}}]}`), 0o644); err != nil {
		t.Fatal(err)
	}

	var dummy map[string]any
	if err := cli.RunCommand("surface open", "s1", command.SurfaceOpenArgs{Path: file}, &dummy); err == nil || !strings.Contains(err.Error(), "surfaces_enabled") {
		t.Fatalf("surface open with surfaces_enabled off: got %v, want surfaces_enabled refusal", err)
	}
	if err := cli.RunCommand("surface guide", "", command.SurfaceGuideArgs{}, &dummy); err == nil || !strings.Contains(err.Error(), "surfaces_enabled") {
		t.Fatalf("surface guide with surfaces_enabled off: got %v, want surfaces_enabled refusal", err)
	}

	setSetting(t, app, "surfaces_enabled", "true")
	mark := len(app.Log())
	opened := runSurface[protocol.SurfaceOpenResult](t, cli, "s1", "surface open", command.SurfaceOpenArgs{Path: file})

	testworld.AwaitSince(app, mark, protocol.EventProfileArrangementChanged, func(m protocol.ProfileArrangementChangedMessage) bool {
		return slices.ContainsFunc(m.Desktops, func(d protocol.Desktop) bool {
			if d.ID != opened.DesktopID {
				return false
			}
			var tree layouttree.Node
			if err := json.Unmarshal([]byte(d.TreeJson), &tree); err != nil {
				return false
			}
			return slices.ContainsFunc(layouttree.TileLeaves(tree), func(l layouttree.TileLeaf) bool {
				return l.TileID == opened.TileID && l.TileKind == string(layouttree.TileKindSurface)
			})
		})
	})

	other := createProfile(app, "other")
	otherApp := w.AppOn(other.ID)
	testworld.Await(otherApp, protocol.EventHarnessCatalog, func(protocol.HarnessCatalogMessage) bool { return true })
	otherCli := cli.WithGardenProfile(other.ID, "")
	if err := otherCli.RunCommand("surface read", "", command.SurfaceReadArgs{Surface: opened.Surface}, &dummy); err == nil {
		t.Fatalf("expected cross-profile surface read to fail")
	}
	listed := runSurface[protocol.SurfaceListResult](t, otherCli, "", "surface ls", command.SurfaceLsArgs{})
	if len(listed.Surfaces) != 0 {
		t.Fatalf("expected 0 surfaces in other profile, got %+v", listed.Surfaces)
	}
	runSurface[protocol.SurfaceOpenResult](t, cli, "s1", "surface open", command.SurfaceOpenArgs{Path: file, ID: opened.Surface})
	selectProfile(otherApp, other.ID)
	for _, ev := range otherApp.Log() {
		if strings.Contains(string(ev), opened.Surface) {
			t.Fatalf("surface %s leaked to other profile's app: %s", opened.Surface, string(ev))
		}
	}
}

func TestSurfaceStreamWithStalledReaderNeverBlocksAppTileClose(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "surfaces_enabled", "true")

	conn, err := w.DialUnix()
	if err != nil {
		t.Fatalf("dial socket: %v", err)
	}
	defer conn.Close()

	start := protocol.SurfaceStreamMessage{
		Cmd:       protocol.CmdSurfaceStream,
		ProfileID: protocol.Ptr(app.SelectedProfile()),
		SessionID: protocol.Ptr(protocol.SessionID("s1")),
		Surface:   protocol.Ptr("stalled"),
		Title:     protocol.Ptr("Stalled stream"),
	}
	rawStart, _ := json.Marshal(start)
	if _, err := conn.Write(append(rawStart, '\n')); err != nil {
		t.Fatalf("write stream header: %v", err)
	}
	reader := bufio.NewReader(conn)
	ackLine, err := reader.ReadString('\n')
	if err != nil {
		t.Fatalf("read ack: %v", err)
	}
	var ack struct {
		OK        bool   `json:"ok"`
		Surface   string `json:"surface"`
		DesktopID string `json:"desktop_id"`
		TileID    string `json:"tile_id"`
	}
	if err := json.Unmarshal([]byte(ackLine), &ack); err != nil || !ack.OK {
		t.Fatalf("stream ack failed: %q (%v)", ackLine, err)
	}

	nodeMark := len(app.Log())
	if _, err := io.WriteString(conn, "{\"nodes\":[{\"id\":\"t\",\"k\":\"text\",\"p\":{\"text\":\"stay\"}}]}\n"); err != nil {
		t.Fatalf("write initial node: %v", err)
	}
	testworld.AwaitSince(app, nodeMark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
		return m.Module == "_surface" && slices.ContainsFunc(m.Changes, func(c protocol.ModuleDataChange) bool {
			return len(c.Path) >= 3 && c.Path[0] == ack.Surface && c.Path[2] == "t"
		})
	})

	if uc, ok := conn.(*net.UnixConn); ok {
		_ = uc.SetReadBuffer(4096)
	}
	chunk := strings.Repeat("{\"hello\":1}\n", 256)
	for range 512 {
		_ = conn.SetWriteDeadline(time.Now().Add(200 * time.Millisecond))
		if _, err := io.WriteString(conn, chunk); err != nil {
			break
		}
	}
	_ = conn.SetWriteDeadline(time.Time{})

	listed := runSurface[protocol.SurfaceListResult](t, cli, "", "surface ls", command.SurfaceLsArgs{})
	if len(listed.Surfaces) != 1 || !protocol.Deref(listed.Surfaces[0].Streaming) {
		t.Fatalf("expected stalled stream to still be attached before tile close, got %+v", listed.Surfaces)
	}

	reqID := "rm-stalled-1"
	mark := len(app.Log())
	app.Send(protocol.DesktopRemoveLeafMessage{
		Cmd:       protocol.CmdDesktopRemoveLeaf,
		DesktopID: ack.DesktopID,
		LeafID:    ack.TileID,
		RequestID: reqID,
	})
	res := testworld.AwaitSince(app, mark, protocol.EventProfileActionResult, func(m protocol.ProfileActionResultMessage) bool {
		return m.RequestID == reqID
	})
	if !res.Success {
		t.Fatalf("DesktopRemoveLeaf failed: %+v", res)
	}
}

func TestSurfaceTilesAreSweptOnDaemonRestartAndAcrossAllDockedCopies(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "surfaces_enabled", "true")

	file := filepath.Join(t.TempDir(), "copy.json")
	if err := os.WriteFile(file, []byte(`{"title":"Copies","nodes":[{"id":"t","k":"text","p":{"text":"hello"}}]}`), 0o644); err != nil {
		t.Fatal(err)
	}

	opened := runSurface[protocol.SurfaceOpenResult](t, cli, "s1", "surface open", command.SurfaceOpenArgs{Path: file})

	secondTileID := "tile-surface-copy-" + opened.Surface
	dockReqID := "dock-copy-1"
	dockMark := len(app.Log())
	app.Send(protocol.DesktopDockTileMessage{
		Cmd:        protocol.CmdDesktopDockTile,
		DesktopID:  opened.DesktopID,
		TileID:     secondTileID,
		TileKind:   string(layouttree.TileKindSurface),
		TileParams: protocol.Ptr(`{"surface":"` + opened.Surface + `","title":"Copies"}`),
		RequestID:  dockReqID,
	})
	dockRes := testworld.AwaitSince(app, dockMark, protocol.EventProfileActionResult, func(m protocol.ProfileActionResultMessage) bool {
		return m.RequestID == dockReqID
	})
	if !dockRes.Success {
		t.Fatalf("dock second tile failed: %+v", dockRes)
	}

	rmMark := len(app.Log())
	app.Send(protocol.DesktopRemoveLeafMessage{
		Cmd:       protocol.CmdDesktopRemoveLeaf,
		DesktopID: opened.DesktopID,
		LeafID:    secondTileID,
		RequestID: "rm-second-copy",
	})
	testworld.AwaitSince(app, rmMark, protocol.EventProfileArrangementChanged, func(m protocol.ProfileArrangementChangedMessage) bool {
		for _, d := range m.Desktops {
			var tree layouttree.Node
			if json.Unmarshal([]byte(d.TreeJson), &tree) != nil {
				continue
			}
			for _, leaf := range layouttree.TileLeaves(tree) {
				if leaf.TileKind == string(layouttree.TileKindSurface) {
					return false
				}
			}
		}
		return true
	})

	opened2 := runSurface[protocol.SurfaceOpenResult](t, cli, "s1", "surface open", command.SurfaceOpenArgs{Path: file})
	if opened2.Surface == "" {
		t.Fatal("expected opened surface id")
	}
	w.restart()
	freshApp := w.App()
	for _, d := range freshApp.Initial.Desktops {
		var tree layouttree.Node
		if json.Unmarshal([]byte(d.TreeJson), &tree) != nil {
			continue
		}
		for _, leaf := range layouttree.TileLeaves(tree) {
			if leaf.TileKind == string(layouttree.TileKindSurface) {
				t.Fatalf("orphan surface tile %s survived daemon restart on desktop %s", leaf.TileID, d.ID)
			}
		}
	}
}

func TestOwnerlessSurfaceSubmitRefusesWhenNoStreamOrSessionListens(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "surfaces_enabled", "true")

	conn, err := w.DialUnix()
	if err != nil {
		t.Fatalf("dial socket: %v", err)
	}
	start := protocol.SurfaceStreamMessage{
		Cmd:       protocol.CmdSurfaceStream,
		ProfileID: protocol.Ptr(app.SelectedProfile()),
		Title:     protocol.Ptr("Ownerless form"),
	}
	rawStart, _ := json.Marshal(start)
	if _, err := conn.Write(append(rawStart, '\n')); err != nil {
		t.Fatal(err)
	}
	reader := bufio.NewReader(conn)
	ackLine, err := reader.ReadString('\n')
	if err != nil {
		t.Fatal(err)
	}
	var ack struct {
		OK      bool   `json:"ok"`
		Surface string `json:"surface"`
	}
	if err := json.Unmarshal([]byte(ackLine), &ack); err != nil || !ack.OK {
		t.Fatalf("ack failed: %q (%v)", ackLine, err)
	}
	if desktop := jsonOf(t, currentDesktop(t, w)); !strings.Contains(desktop, ack.Surface) || strings.Contains(desktop, "tile_session_id") {
		t.Fatalf("the desktop %s, want the surface's tile on it tied to no session", desktop)
	}

	mark := len(app.Log())
	if _, err := io.WriteString(conn, "{\"nodes\":[{\"id\":\"f\",\"k\":\"form\",\"p\":{\"submit\":\"Send\"},\"c\":[{\"id\":\"t\",\"k\":\"field\",\"p\":{\"label\":\"Note\"}}]}]}\n"); err != nil {
		t.Fatal(err)
	}
	testworld.AwaitSince(app, mark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
		return m.Module == "_surface" && slices.ContainsFunc(m.Changes, func(c protocol.ModuleDataChange) bool {
			return len(c.Path) >= 3 && c.Path[0] == ack.Surface && c.Path[2] == "f"
		})
	})

	if uc, ok := conn.(*net.UnixConn); ok {
		_ = uc.CloseWrite()
	}
	_, _ = io.ReadAll(reader)
	_ = conn.Close()

	reqID := "ownerless-submit-1"
	actMark := len(app.Log())
	app.Send(protocol.SurfaceActionMessage{
		Cmd:       protocol.CmdSurfaceAction,
		ProfileID: app.SelectedProfile(),
		Surface:   ack.Surface,
		Action:    "submit",
		NodeID:    "f",
		RunID:     "run-ownerless",
		RequestID: protocol.Ptr(reqID),
		Args: protocol.RecordUnknown{
			"surface": ack.Surface,
			"id":      "f",
			"values":  map[string]any{"t": "hello"},
		},
	})
	res := testworld.AwaitSince(app, actMark, protocol.EventSurfaceActionResult, func(m protocol.SurfaceActionResultEvent) bool {
		return protocol.Deref(m.RequestID) == reqID
	})
	if res.Outcome == nil || *res.Outcome != protocol.ModuleCommandOutcomeRefused {
		t.Fatalf("ownerless submit without live stream = %+v, want outcome=refused", res)
	}
}

func TestOutpostSessionSurfaceKeepsHostAndTitleAcrossLinksAndReconnect(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		farConnCh := make(chan *bridge.Conn, 1)
		doc := `{"title":"Outpost review","nodes":[{"id":"img","k":"media","p":{"src":"shot.png","alt":"Preview"}}]}`
		startFarOutpostWith(t, w, func(conn *bridge.Conn) { farConnCh <- conn }, bridge.Handlers{
			daemon.BridgeCall: func(_ *bridge.Conn, incoming bridge.NewChannel) {
				bridge.Answer(incoming, func(_ context.Context, raw []byte) (any, error) {
					var call struct {
						Cmd string `json:"cmd"`
					}
					if err := json.Unmarshal(raw, &call); err != nil {
						return nil, err
					}
					if call.Cmd == protocol.CmdTileDocumentRead {
						return protocol.TileDocument{Content: doc, Version: 1}, nil
					}
					return struct{}{}, nil
				})
			},
		})

		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		setSetting(t, app, "surfaces_enabled", "true")
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: farDestination})
		host := testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
			return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
		}).Outposts[0].ID
		farConn := <-farConnCh

		openMark := len(app.Log())
		openArgs := mustJSON(t, command.SurfaceOpenArgs{Path: "/far/review/form.surface.json"})
		frame := mustJSON(t, protocol.RunCommandMessage{
			Cmd:       protocol.CmdRunCommand,
			Command:   "surface open",
			SessionID: protocol.Ptr(protocol.SessionID("s1")),
			Args:      json.RawMessage(openArgs),
		})
		ch, reqs, err := farConn.Open(context.Background(), "forward", []byte(`{"caller":"s1"}`))
		if err != nil {
			t.Fatalf("open forward channel: %v", err)
		}
		go bridge.DiscardRequests(reqs)
		if _, err := ch.Write(append(frame, '\n')); err != nil {
			t.Fatalf("write forward frame: %v", err)
		}
		var openReply protocol.Response
		if err := json.NewDecoder(ch).Decode(&openReply); err != nil || !openReply.Ok {
			t.Fatalf("outpost surface open: ok=%v error=%q refusal=%+v err=%v", openReply.Ok, protocol.Deref(openReply.Error), openReply.Refusal, err)
		}
		_ = ch.Close()

		var opened protocol.SurfaceOpenResult
		rawResult, err := json.Marshal(openReply.CommandResult)
		if err != nil {
			t.Fatalf("marshal CommandResult: %v", err)
		}
		if err := json.Unmarshal(rawResult, &opened); err != nil {
			t.Fatalf("decode SurfaceOpenResult: %v", err)
		}

		hasMeta := func(changes []protocol.ModuleDataChange, field, want string) bool {
			return slices.ContainsFunc(changes, func(c protocol.ModuleDataChange) bool {
				return len(c.Path) == 2 && c.Path[0] == opened.Surface && c.Path[1] == field && c.Value == want
			})
		}
		testworld.AwaitSince(app, openMark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
			return m.Module == "_surface" && hasMeta(m.Changes, "host", host) && hasMeta(m.Changes, "title", "Outpost review")
		})

		linkTileID := "tile-surface-link-" + opened.Surface
		dockReqID := "dock-bare-link"
		dockMark := len(app.Log())
		app.Send(protocol.DesktopDockTileMessage{
			Cmd:        protocol.CmdDesktopDockTile,
			DesktopID:  opened.DesktopID,
			TileID:     linkTileID,
			TileKind:   string(layouttree.TileKindSurface),
			TileParams: protocol.Ptr(`{"surface":"` + opened.Surface + `"}`),
			RequestID:  dockReqID,
		})
		dockRes := testworld.AwaitSince(app, dockMark, protocol.EventProfileActionResult, func(m protocol.ProfileActionResultMessage) bool {
			return m.RequestID == dockReqID
		})
		if !dockRes.Success {
			t.Fatalf("dock bare surface link failed: %+v", dockRes)
		}

		var docked struct {
			Surface string `json:"surface"`
			Title   string `json:"title"`
			Host    string `json:"host"`
		}
		var foundLinkTile bool
		for _, leaf := range desktopTree(t, currentDesktop(t, w)).tiles() {
			if leaf.TileID == linkTileID {
				foundLinkTile = true
				if err := json.Unmarshal([]byte(leaf.TileParams), &docked); err != nil {
					t.Fatalf("parse docked tile_params %q: %v", leaf.TileParams, err)
				}
			}
		}
		if !foundLinkTile {
			t.Fatalf("docked link tile %s not found on desktop", linkTileID)
		}
		if docked.Title != "Outpost review" || docked.Host != host {
			t.Fatalf("bare link tile_params = %+v, want title=%q host=%q", docked, "Outpost review", host)
		}

		fresh := w.App()
		testworld.Await(fresh, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
			return m.Module == "_surface" && hasMeta(m.Changes, "host", host) && hasMeta(m.Changes, "title", "Outpost review")
		})
	})
}
