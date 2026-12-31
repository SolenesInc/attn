package daemon_test

import (
	"bufio"
	"encoding/json"
	"fmt"
	"io"
	"maps"
	"net"
	"path/filepath"
	"reflect"
	"strings"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/cloudlink"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/layouttree"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

type surfaceWorld struct {
	t   *testing.T
	w   *world
	app *testworld.Peer
	cli *client.Client
}

func newSurfaceWorld(t *testing.T, sessions ...string) surfaceWorld {
	t.Helper()
	w := newWorld(t)
	s := surfaceWorld{t: t, w: w, app: w.App(), cli: w.Client()}
	placeSessions(t, w, s.app, s.cli, sessions...)
	for _, key := range []string{"phone_access_enabled", "asks_enabled", "modules_enabled"} {
		setSetting(t, s.app, key, "true")
	}
	return s
}

func (s surfaceWorld) phone(name, profileID string) *testPhone {
	s.t.Helper()
	phone := connectPhone(s.t, s.w, name, profileID)
	phone.welcomed()
	return phone
}

func (s surfaceWorld) openFile(session, id, content string) protocol.SurfaceOpenResult {
	s.t.Helper()
	path := s.w.Path("docs", "form.surface.json")
	writeFileAt(s.t, path, []byte(content))
	return runSurface[protocol.SurfaceOpenResult](s.t, s.cli, protocol.SessionID(session), "surface open", command.SurfaceOpenArgs{Path: path, ID: id})
}

func (s surfaceWorld) closeTile(tile protocol.SurfaceOpenResult) {
	s.t.Helper()
	request := uuid.NewString()
	result := testworld.Request(s.app, protocol.DesktopRemoveLeafMessage{
		Cmd: protocol.CmdDesktopRemoveLeaf, DesktopID: tile.DesktopID, LeafID: tile.TileID, RequestID: request,
	}, protocol.EventProfileActionResult, func(m protocol.ProfileActionResultMessage) bool { return m.RequestID == request })
	if !result.Success {
		s.t.Fatalf("close tile %s: %+v", tile.TileID, result)
	}
}

func (s surfaceWorld) ask(session, markdown string) string {
	s.t.Helper()
	opened, err := s.cli.AskOpen(protocol.SessionID(session), "", markdown, "", s.w.Path("docs"))
	if err != nil {
		s.t.Fatalf("ask: %v", err)
	}
	return opened.ID
}

func (s surfaceWorld) lists(id string) bool {
	s.t.Helper()
	for _, listed := range runSurface[protocol.SurfaceListResult](s.t, s.cli, "", "surface ls", command.SurfaceLsArgs{}).Surfaces {
		if listed.Surface == id {
			return true
		}
	}
	return false
}

type surfaceScript struct {
	t      *testing.T
	conn   net.Conn
	reader *bufio.Reader
	id     string
}

func (s surfaceWorld) script(session string) *surfaceScript {
	s.t.Helper()
	conn, err := s.w.DialUnix()
	if err != nil {
		s.t.Fatalf("dial socket: %v", err)
	}
	s.t.Cleanup(func() { _ = conn.Close() })
	start := protocol.SurfaceStreamMessage{Cmd: protocol.CmdSurfaceStream, ProfileID: protocol.Ptr(protocol.ProfileRef(s.app.SelectedProfile())), Title: protocol.Ptr("Live")}
	if session != "" {
		start.SessionID = protocol.Ptr(protocol.SessionID(session))
	}
	script := &surfaceScript{t: s.t, conn: conn, reader: bufio.NewReader(conn)}
	script.say(string(mustJSON(s.t, start)))
	var ack struct {
		OK      bool   `json:"ok"`
		Surface string `json:"surface"`
	}
	if line := script.hears(); json.Unmarshal([]byte(line), &ack) != nil || !ack.OK {
		s.t.Fatalf("the stream answered %s", line)
	}
	script.id = ack.Surface
	return script
}

func (s *surfaceScript) say(line string) {
	s.t.Helper()
	if _, err := io.WriteString(s.conn, line+"\n"); err != nil {
		s.t.Fatal(err)
	}
}

func (s *surfaceScript) hears() string {
	s.t.Helper()
	line, err := s.reader.ReadString('\n')
	if err != nil {
		s.t.Fatalf("read what attn told the script: %v", err)
	}
	return line
}

func (s *surfaceScript) ends() {
	s.t.Helper()
	if err := s.conn.(*net.UnixConn).CloseWrite(); err != nil {
		s.t.Fatal(err)
	}
	if _, err := io.ReadAll(s.reader); err != nil {
		s.t.Fatal(err)
	}
}

func (p *testPhone) surface() homegateway.HomeGatewaySurfaceChanged {
	p.t.Helper()
	var changed homegateway.HomeGatewaySurfaceChanged
	p.next("surface_changed", &changed)
	return changed
}

func (p *testPhone) opensSurface(id string) homegateway.HomeGatewaySurfaceChanged {
	p.t.Helper()
	p.send(homegateway.HomeGatewaySurfaceOpen{Cmd: "surface_open", Surface: id})
	changed := p.surface()
	if changed.Surface != id {
		p.t.Fatalf("opening %s answered %+v", id, changed)
	}
	return changed
}

// showsSurface waits for the surface as match wants it: the home may send a state between two changes.
func (p *testPhone) showsSurface(what string, match func(homegateway.HomeGatewaySurfaceChanged) bool) homegateway.HomeGatewaySurfaceChanged {
	p.t.Helper()
	for {
		if changed := p.surface(); match(changed) {
			return changed
		} else if protocol.Deref(changed.Closed) {
			p.t.Fatalf("the surface closed before it showed %s", what)
		}
	}
}

func (p *testPhone) acts(surface, node, action string, args map[string]any) (request string) {
	p.t.Helper()
	request = uuid.NewString()
	if args == nil {
		args = map[string]any{}
	}
	p.send(homegateway.HomeGatewaySurfaceAction{Cmd: "surface_action", RequestID: request, RunID: "run-" + request, Surface: surface, NodeID: node, Action: action, Args: args})
	return request
}

func (p *testPhone) actionEnds(request string, want homegateway.HomeGatewayActionOutcome, reason string) {
	p.t.Helper()
	var result homegateway.HomeGatewaySurfaceActionResult
	p.answered(request, []string{"surface_action_result"}, &result)
	if result.Error != nil || protocol.Deref(result.Outcome) != want || !strings.Contains(protocol.Deref(result.Reason), reason) {
		p.t.Fatalf("the action ended as %+v (outcome %s, reason %q, error %q), want %s with a reason naming %q", result, protocol.Deref(result.Outcome), protocol.Deref(result.Reason), protocol.Deref(result.Error), want, reason)
	}
}

func (p *testPhone) actionFails(request, want string) {
	p.t.Helper()
	var result homegateway.HomeGatewaySurfaceActionResult
	p.answered(request, []string{"surface_action_result"}, &result)
	if result.Outcome != nil || !strings.Contains(protocol.Deref(result.Error), want) {
		p.t.Fatalf("the action ended as outcome %v, error %q; want an error naming %q", result.Outcome, protocol.Deref(result.Error), want)
	}
}

func textOf(changed homegateway.HomeGatewaySurfaceChanged, node string) string {
	held, _ := changed.Nodes[node].(map[string]any)
	props, _ := held["p"].(map[string]any)
	text, _ := props["text"].(string)
	return text
}

const oneText = `{"title":"%s","nodes":[{"id":"box","k":"col","c":[{"id":"t","k":"text","p":{"text":"%s"}}]}]}`

func TestAPhoneGetsASurfaceWholeWhileItHoldsItOpen(t *testing.T) {
	s := newSurfaceWorld(t, "s1")
	phone, other := s.phone("phone", s.app.SelectedProfile()), s.phone("other", s.app.SelectedProfile())
	opened := s.openFile("s1", "", fmt.Sprintf(oneText, "Plan", "one"))

	first := phone.opensSurface(opened.Surface)
	want := map[string]any{"box": map[string]any{"k": "col", "parent": "", "at": first.Nodes["box"].(map[string]any)["at"]}, "t": map[string]any{"k": "text", "parent": "box", "at": first.Nodes["t"].(map[string]any)["at"], "p": map[string]any{"text": "one"}}}
	if protocol.Deref(first.Title) != "Plan" || !reflect.DeepEqual(map[string]any(first.Nodes), want) {
		t.Fatalf("the phone got %+v, want the whole surface %v titled Plan", first, want)
	}

	s.openFile("s1", opened.Surface, fmt.Sprintf(oneText, "Plan two", "two"))
	updated := phone.showsSurface("the file's update", func(c homegateway.HomeGatewaySurfaceChanged) bool { return textOf(c, "t") == "two" })
	if len(updated.Nodes) != 2 || protocol.Deref(updated.Title) != "Plan two" {
		t.Fatalf("after the file changed the phone got %+v, want both nodes and the new title", updated)
	}

	script := s.script("s1")
	script.say(`{"nodes":[{"id":"t","k":"text","p":{"text":"live"}},{"id":"u","k":"text","p":{"text":"still"}}]}`)
	phone.send(homegateway.HomeGatewaySurfaceOpen{Cmd: "surface_open", Surface: script.id})
	phone.showsSurface("the script's nodes", func(c homegateway.HomeGatewaySurfaceChanged) bool { return textOf(c, "t") == "live" })
	script.say(`{"ops":[["text","t","append"," now"]]}`)
	streamed := phone.showsSurface("the script's change", func(c homegateway.HomeGatewaySurfaceChanged) bool { return textOf(c, "t") == "live now" })
	if textOf(streamed, "u") != "still" {
		t.Fatalf("after a stream's change the phone got %+v, want the unchanged node too", streamed)
	}

	other.hearsNo("surface_changed")
	phone.send(homegateway.HomeGatewaySurfaceClose{Cmd: "surface_close", Surface: script.id})
	phone.hearsNo("surface_changed")
	script.say(`{"ops":[["text","t","append"," unseen"]]}`)
	script.say(`{"hello":1}`)
	script.hears()
	phone.hearsNo("surface_changed")

	runSurface[protocol.SurfaceCloseResult](t, s.cli, "s1", "surface close", command.SurfaceCloseArgs{Surface: opened.Surface})
	if closed := phone.surface(); closed.Surface != opened.Surface || !protocol.Deref(closed.Closed) || closed.Nodes != nil {
		t.Fatalf("after the surface closed the phone got %+v, want it closed", closed)
	}
	if never := phone.opensSurface("sf-never1"); !protocol.Deref(never.Closed) {
		t.Fatalf("a surface that never was = %+v, want closed", never)
	}
}

func TestAPhoneGetsALongSurfaceWholeAndIsToldWhenOneIsTooLargeOrSurfacesAreOff(t *testing.T) {
	s := newSurfaceWorld(t, "s1")
	phone := s.phone("phone", s.app.SelectedProfile())
	manyFrames := strings.Repeat("a", 5*cloudlink.MaxMessageBytes)
	opened := s.openFile("s1", "", fmt.Sprintf(oneText, "Long", manyFrames))
	if whole := phone.opensSurface(opened.Surface); textOf(whole, "t") != manyFrames || whole.TooLargeBytes != nil {
		t.Fatalf("a surface of several frames came with %d bytes of its text, too_large_bytes %v; want its %d bytes", len(textOf(whole, "t")), whole.TooLargeBytes, len(manyFrames))
	}
	const line = 512 << 10
	script := s.script("s1")
	script.say(`{"nodes":[{"id":"t","k":"text","p":{"text":""}}]}`)
	for range 9 {
		script.say(`{"ops":[["text","t","append","` + strings.Repeat("a", line) + `"]]}`)
	}
	script.say(`{"hello":1}`)
	script.hears()
	if large := phone.opensSurface(script.id); protocol.Deref(large.TooLargeBytes) <= 9*line || large.Nodes != nil || large.Closed != nil {
		t.Fatalf("a surface too large to send = %+v, want only its size", large)
	}
	setSetting(t, s.app, "modules_enabled", "false")
	phone.showsSurface("that surfaces are off", func(c homegateway.HomeGatewaySurfaceChanged) bool { return protocol.Deref(c.Off) })
	phone.actionFails(phone.acts(opened.Surface, "t", "press", nil), "modules_enabled")
}

func surfaceWorldWithAgent(t *testing.T) (surfaceWorld, string, *fakeagent.Run) {
	t.Helper()
	w := newWorld(t, fakeagent.Claude)
	s := surfaceWorld{t: t, w: w, app: w.App(), cli: w.Client()}
	setSetting(t, s.app, "phone_access_enabled", "true")
	setSetting(t, s.app, "modules_enabled", "true")
	asker := w.Spawn(s.app, fakeagent.Claude, w.Path("docs"))
	agent := w.Launched(asker)
	s.app.TypeLine(asker, "open the form")
	agent.Prompted()
	agent.Reply("Opening it. <!-- attn:state=waiting_input -->")
	return s, asker, agent
}

func TestAPhoneActsOnASurfaceAsTheDesktopDoes(t *testing.T) {
	s, asker, agent := surfaceWorldWithAgent(t)
	phone := s.phone("phone", s.app.SelectedProfile())
	form := s.openFile(asker, "", `{"title":"Deploy","nodes":[{"id":"f","k":"form","p":{"submit":"Ship"},"c":[{"id":"tag","k":"field"}]}]}`)

	phone.actionEnds(phone.acts(form.Surface, "f", "submit", map[string]any{"values": map[string]any{"tag": "v2.4.1"}}), homegateway.HomeGatewayActionOutcomeOk, "")
	if typed := agent.Prompted(); !strings.Contains(typed, "Deploy") || !strings.Contains(typed, "v2.4.1") {
		t.Fatalf("the agent was told %q, want the form's answers", typed)
	}

	script := s.script(asker)
	held := phone.acts(script.id, "go", "ship", map[string]any{"values": map[string]any{"tag": "v3"}})
	var call struct {
		Run     string         `json:"run"`
		Command string         `json:"command"`
		Args    map[string]any `json:"args"`
	}
	if line := script.hears(); json.Unmarshal([]byte(line), &call) != nil || call.Command != "ship" || call.Args["id"] != "go" || !reflect.DeepEqual(call.Args["values"], map[string]any{"tag": "v3"}) {
		t.Fatalf("the script heard %s, want ship from node go with its values", line)
	}
	if closed := phone.closedAmong("no-such-session"); len(closed) != 0 {
		t.Fatalf("while the script held its answer the home answered %v, want no closed sessions", closed)
	}
	script.say(fmt.Sprintf(`{"run":%q,"outcome":"ok"}`, call.Run))
	phone.actionEnds(held, homegateway.HomeGatewayActionOutcomeOk, "")

	refused := phone.acts(script.id, "go", "ship", nil)
	_ = json.Unmarshal([]byte(script.hears()), &call)
	script.say(fmt.Sprintf(`{"run":%q,"outcome":"refused","reason":"the freeze is on"}`, call.Run))
	phone.actionEnds(refused, homegateway.HomeGatewayActionOutcomeRefused, "the freeze is on")

	lost := phone.acts(script.id, "go", "ship", nil)
	script.hears()
	script.ends()
	phone.actionEnds(lost, homegateway.HomeGatewayActionOutcomeUnknown, "the script ended before it answered")

	phone.actionFails(phone.acts("sf-never1", "go", "ship", nil), "no surface sf-never1 in this profile")
}

func (s surfaceWorld) desktopActs(surface, node, action string, args map[string]any) protocol.SurfaceActionResultEvent {
	s.t.Helper()
	request := uuid.NewString()
	sent := protocol.RecordUnknown{"surface": surface, "id": node}
	maps.Copy(sent, args)
	return testworld.Request(s.app, protocol.SurfaceActionMessage{
		Cmd: protocol.CmdSurfaceAction, ProfileID: protocol.ProfileID(s.app.SelectedProfile()), RequestID: protocol.Ptr(request), RunID: "run-" + request,
		Surface: surface, NodeID: node, Action: action, Args: sent,
	}, protocol.EventSurfaceActionResult, func(m protocol.SurfaceActionResultEvent) bool { return protocol.Deref(m.RequestID) == request })
}

func (s surfaceWorld) answers(surface string) map[string]any {
	s.t.Helper()
	return runSurface[protocol.SurfaceReadResult](s.t, s.cli, "", "surface read", command.SurfaceReadArgs{Surface: surface}).Answers
}

func TestAnAgentLearnsWhichButtonSentAReplyFromTheDesktopAndThePhone(t *testing.T) {
	s, asker, agent := surfaceWorldWithAgent(t)
	phone := s.phone("phone", s.app.SelectedProfile())
	opened := s.openFile(asker, "", `{"title":"Review a post","nodes":[{"id":"post","k":"form","c":[{"id":"title","k":"field"},
		{"id":"draft","k":"button","p":{"label":"Save draft","actions":{"press":"save"}}},{"id":"send","k":"button","p":{"label":"Publish","actions":{"press":"publish"}}}]}]}`)
	title := map[string]any{"values": map[string]any{"title": "Trip to Rome"}}
	for _, reply := range []struct {
		name, node, action string
		args               map[string]any
		inbox              string
	}{
		{"one button of a form", "draft", "save", title, "Action: \"save\" (node \"draft\")\n- title = \"Trip to Rome\""},
		{"the other button with the same title", "send", "publish", title, "Action: \"publish\" (node \"send\")\n- title = \"Trip to Rome\""},
		{"a form with inputs named like the reply's own fields", "f", "submit", map[string]any{"values": map[string]any{"action": "refund", "node_id": "n-1"}},
			"Action: \"submit\" (node \"f\")\n- action = \"refund\"\n- node_id = \"n-1\""},
		{"steps", "review", "submit", map[string]any{
			"items": map[string]any{
				"one": map[string]any{"verdict": "kept", "values": map[string]any{"pick": "Leave"}},
				"two": map[string]any{"verdict": "skipped", "values": map[string]any{}},
			},
			"values": map[string]any{"pick": "Leave"},
		}, "Action: \"submit\" (node \"review\")\n- one (kept): {\"pick\":\"Leave\"}\n- two: skipped"},
		{"a button outside a form", "go", "release", nil, `{"action":"release","node_id":"go"}`},
		{"a choice of several outside a form", "teams", "pick", map[string]any{"value": "web", "values": []any{"core", "web"}},
			`{"action":"pick","node_id":"teams","value":"web","values":["core","web"]}`},
	} {
		want := map[string]any{"action": reply.action, "node_id": reply.node}
		maps.Copy(want, reply.args)
		for from, send := range map[string]func(){
			"the desktop": func() {
				if result := s.desktopActs(opened.Surface, reply.node, reply.action, reply.args); protocol.Deref(result.Outcome) != protocol.ModuleCommandOutcomeOk {
					t.Fatalf("%s from the desktop ended as %+v, want ok", reply.name, result)
				}
			},
			"the phone": func() {
				phone.actionEnds(phone.acts(opened.Surface, reply.node, reply.action, reply.args), homegateway.HomeGatewayActionOutcomeOk, "")
			},
		} {
			send()
			told := fmt.Sprintf("The user submitted \"Review a post\" (%s):\n%s", opened.Surface, reply.inbox)
			if got := agent.Prompted(); !strings.Contains(got, told) {
				t.Errorf("%s from %s told the agent\n%s\nwant\n%s", reply.name, from, got, told)
			}
			agent.Reply("Noted. <!-- attn:state=waiting_input -->")
			if got := s.answers(opened.Surface); !reflect.DeepEqual(got, want) {
				t.Errorf("%s from %s reads as %v, want %v", reply.name, from, got, want)
			}
		}
	}

	s.desktopActs(opened.Surface, "send", "publish", title)
	allow := s.w.RefuseDatabaseCommits()
	failed := s.desktopActs(opened.Surface, "draft", "save", map[string]any{"values": map[string]any{"title": "Lost"}})
	allow()
	if protocol.Deref(failed.Outcome) != protocol.ModuleCommandOutcomeRefused || !strings.Contains(protocol.Deref(failed.Reason), "could not deliver answers") {
		t.Fatalf("a reply that could not be delivered ended as %+v, want it refused", failed)
	}
	if got := s.answers(opened.Surface); got["action"] != "publish" || !reflect.DeepEqual(got["values"], title["values"]) {
		t.Errorf("after a failed delivery the surface reads as %v, want the reply before it", got)
	}
	file := runSurface[protocol.SurfaceReadResult](t, s.cli, protocol.SessionID(asker), "surface read", command.SurfaceReadArgs{Path: s.w.Path("docs", "form.surface.json")})
	if file.Answers != nil {
		t.Errorf("reading the file gave the answers %v, want none", file.Answers)
	}
}

func TestAScriptAnswersTheDesktopAndThePhoneInAnyOrderAndOnlyWithRun(t *testing.T) {
	s := newSurfaceWorld(t, "s1")
	phone := s.phone("phone", s.app.SelectedProfile())
	script := s.script("s1")
	hears := func(node, action string) string {
		t.Helper()
		var line struct {
			Run, Command string
			Args         map[string]any
		}
		if err := json.Unmarshal([]byte(script.hears()), &line); err != nil || line.Run == "" || line.Command != action || line.Args["id"] != node {
			t.Fatalf("the script heard %+v (%v), want %s from node %s", line, err, action, node)
		}
		return line.Run
	}
	desktop := make(chan protocol.SurfaceActionResultEvent, 1)
	go func() { desktop <- s.desktopActs(script.id, "draft", "save", nil) }()
	save := hears("draft", "save")
	held := phone.acts(script.id, "send", "publish", nil)
	publish := hears("send", "publish")

	script.say(fmt.Sprintf(`{"done":%q,"outcome":"refused","reason":"the old spelling"}`, save))
	if line := script.hears(); !strings.Contains(line, `"refused"`) || !strings.Contains(line, `use \"run\" instead`) {
		t.Fatalf("an answer with done heard %s, want a refusal that names run", line)
	}
	script.say(fmt.Sprintf(`{"run":%q,"outcome":"refused","reason":"the freeze is on"}`, publish))
	phone.actionEnds(held, homegateway.HomeGatewayActionOutcomeRefused, "the freeze is on")
	script.say(fmt.Sprintf(`{"run":%q,"outcome":"ok"}`, save))
	if result := <-desktop; protocol.Deref(result.Outcome) != protocol.ModuleCommandOutcomeOk {
		t.Fatalf("the desktop's action ended as %+v, want ok", result)
	}
}

func TestAPhoneGetsWhatAScriptChangedBeforeItsOutcomeNoLaterThanTheOutcome(t *testing.T) {
	s := newSurfaceWorld(t, "s1")
	phone := s.phone("phone", s.app.SelectedProfile())
	script := s.script("s1")
	script.say(`{"nodes":[{"id":"t","k":"text","p":{"text":"start"}}]}`)
	phone.send(homegateway.HomeGatewaySurfaceOpen{Cmd: "surface_open", Surface: script.id})
	phone.showsSurface("the script's nodes", func(c homegateway.HomeGatewaySurfaceChanged) bool { return textOf(c, "t") == "start" })

	for move := range 30 {
		request := phone.acts(script.id, "t", "move", nil)
		script.hears()
		now := fmt.Sprintf("after move %d", move)
		script.say(fmt.Sprintf(`{"nodes":[{"id":"t","k":"text","p":{"text":%q}}]}`, now))
		script.say(fmt.Sprintf(`{"run":%q,"outcome":"ok"}`, "run-"+request))
		shown := ""
		for ended := false; !ended; {
			var heard homegateway.HomeGatewaySurfaceChanged
			frame := phone.frame()
			if err := json.Unmarshal(frame, &heard); err != nil {
				continue
			}
			switch heard.Event {
			case "surface_changed":
				shown = textOf(heard, "t")
			case "surface_action_result":
				ended = true
			}
		}
		if shown != now {
			t.Fatalf("when move %d ended, the phone still showed %q, want %q", move, shown, now)
		}
	}
}

func TestASurfaceNobodyListensToRefusesAPhonesAnswers(t *testing.T) {
	s := newSurfaceWorld(t, "s1")
	phone := s.phone("phone", s.app.SelectedProfile())
	script := s.script("")
	script.say(`{"nodes":[{"id":"f","k":"form","p":{"submit":"Send"}}]}`)
	script.ends()
	phone.actionEnds(phone.acts(script.id, "f", "submit", map[string]any{"values": map[string]any{}}), homegateway.HomeGatewayActionOutcomeRefused, "no script or session is listening")
}

func TestAPhoneReachesOnlyItsOwnProfilesSurfacesAndTheFilesTheyShow(t *testing.T) {
	s := newSurfaceWorld(t, "s1")
	picture, dragged, secret := s.w.Path("docs", "shot.png"), s.w.Path("docs", "report.txt"), s.w.Path("docs", "secret.txt")
	content := flatPNG(t, 3, 2)
	writeFileAt(t, picture, content)
	writeFileAt(t, dragged, []byte("the report"))
	writeFileAt(t, secret, []byte("not shown"))
	opened := s.openFile("s1", "", string(mustJSON(t, map[string]any{"nodes": []any{
		map[string]any{"id": "m", "k": "media", "p": map[string]any{"src": "shot.png"}},
		map[string]any{"id": "c", "k": "card", "p": map[string]any{"file": dragged}},
		map[string]any{"id": "t", "k": "text", "p": map[string]any{"text": secret}},
	}})))
	shown := homegateway.HomeGatewayFileShownBy{SurfaceID: &opened.Surface}

	phone := s.phone("phone", s.app.SelectedProfile())
	if read := phone.readFile(phone.opensFile(shown, picture)); !reflect.DeepEqual(read, content) {
		t.Fatalf("the picture read %d bytes, want its %d", len(read), len(content))
	}
	if read := phone.readFile(phone.opensFile(shown, dragged)); string(read) != "the report" {
		t.Fatalf("the dragged file read %q", read)
	}
	for _, target := range []string{secret, filepath.Dir(secret), "secret.txt", ""} {
		phone.refusedFile("a path the surface does not show", shown, target)
	}

	stranger := s.phone("stranger", string(createProfile(s.app, "Side").ID))
	if seen := stranger.opensSurface(opened.Surface); !protocol.Deref(seen.Closed) || seen.Nodes != nil || seen.Title != nil {
		t.Fatalf("a phone of another profile got %+v, want the surface closed", seen)
	}
	stranger.actionFails(stranger.acts(opened.Surface, "m", "press", nil), "no surface "+opened.Surface+" in this profile")
	stranger.refusedFile("another profile's picture", shown, picture)
	s.openFile("s1", opened.Surface, fmt.Sprintf(oneText, "Changed", "again"))
	stranger.toldOfNoSurface("a change of another profile's surface")
	runSurface[protocol.SurfaceCloseResult](t, s.cli, "s1", "surface close", command.SurfaceCloseArgs{Surface: opened.Surface})
	stranger.toldOfNoSurface("the close of another profile's surface")
}

// toldOfNoSurface fails when the home tells this phone of a surface after what: a surface the phone
// opens now is told with or after every change before it.
func (p *testPhone) toldOfNoSurface(what string) {
	p.t.Helper()
	if told := p.opensSurface("sf-fence1"); !protocol.Deref(told.Closed) {
		p.t.Fatalf("a surface that never was = %+v, want closed", told)
	}
	p.hearsNo("surface_changed")
}

func TestASurfaceThatAnOpenAskLinksOutlivesItsTile(t *testing.T) {
	question := "\n\n:::question\nShip it?\n- [ ] Yes\n- [ ] No\n:::\n"
	link := func(id string) string { return "Look at [the plan](attn://surface/" + id + "#top) first." }
	for name, end := range map[string]func(s surfaceWorld, phone *testPhone, ask string){
		"answered": func(s surfaceWorld, phone *testPhone, ask string) {
			if result := phone.answer(ask, []homegateway.HomeGatewayAskAnswer{{Key: "q1", Picked: []string{"Yes"}}}, ""); result.Error != nil {
				s.t.Fatalf("answer: %s", *result.Error)
			}
		},
		"dismissed": func(s surfaceWorld, phone *testPhone, ask string) {
			if result := phone.dismiss(ask); result.Error != nil {
				s.t.Fatalf("dismiss: %s", *result.Error)
			}
		},
		"withdrawn": func(s surfaceWorld, _ *testPhone, ask string) {
			if err := s.cli.AskClose("s1", ask, ""); err != nil {
				s.t.Fatalf("withdraw: %v", err)
			}
		},
	} {
		t.Run(name, func(t *testing.T) {
			s := newSurfaceWorld(t, "s1")
			phone, watcher := s.phone("phone", s.app.SelectedProfile()), s.phone("watcher", s.app.SelectedProfile())
			opened := s.openFile("s1", "", fmt.Sprintf(oneText, "Plan", "one"))
			markdown := "# Ship the plan\n\n" + link(opened.Surface)
			if name != "dismissed" {
				markdown += question
			}
			asked := s.ask("s1", markdown)

			s.closeTile(opened)
			if again := watcher.opensSurface(opened.Surface); textOf(again, "t") != "one" {
				t.Fatalf("after its tile closed the ask's surface = %+v, want it still open", again)
			}
			end(s, phone, asked)
			watcher.showsClosed(opened.Surface)
			if s.lists(opened.Surface) {
				t.Fatal("the surface is still listed after its ask closed")
			}
		})
	}
}

func (p *testPhone) showsClosed(id string) {
	p.t.Helper()
	if changed := p.surface(); changed.Surface != id || !protocol.Deref(changed.Closed) {
		p.t.Fatalf("the phone got %+v, want %s closed", changed, id)
	}
}

func TestASurfaceStaysWhileATileShowsItAndClosesWithItsTileWhenNoAskLinksIt(t *testing.T) {
	s := newSurfaceWorld(t, "s1")
	phone := s.phone("phone", s.app.SelectedProfile())
	linked := s.openFile("s1", "", fmt.Sprintf(oneText, "Linked", "one"))
	asked := s.ask("s1", "# Read it\n\n[the plan](attn://surface/"+linked.Surface+")")
	phone.opensSurface(linked.Surface)
	if result := phone.dismiss(asked); result.Error != nil {
		t.Fatalf("dismiss: %s", *result.Error)
	}
	if after := phone.opensSurface(linked.Surface); textOf(after, "t") != "one" {
		t.Fatalf("with its tile open, the surface after its ask closed = %+v, want it open", after)
	}
	s.closeTile(linked)
	phone.showsClosed(linked.Surface)

	alone := s.openFile("s1", "", fmt.Sprintf(oneText, "Alone", "two"))
	phone.opensSurface(alone.Surface)
	s.ask("s1", "# Not a link\n\nThe address is `attn://surface/"+alone.Surface+"`.")
	s.closeTile(alone)
	phone.showsClosed(alone.Surface)
}

func TestClosingTheLastDesktopThatShowsASurfaceKeepsItForTheOpenAskThatLinksIt(t *testing.T) {
	s := newSurfaceWorld(t, "s1")
	profile := s.app.SelectedProfile()
	phone := s.phone("phone", profile)
	kept := s.openFile("s1", "", fmt.Sprintf(oneText, "Kept", "one"))
	s.ask("s1", "# Read it\n\n[the plan](attn://surface/"+kept.Surface+")")
	other := createDesktop(s.app, profile)
	docked := dockOnDesktop(s.app, other, protocol.DesktopDockTileMessage{TileID: "copy", TileKind: string(layouttree.TileKindSurface), TileParams: protocol.Ptr(`{"surface":"` + kept.Surface + `"}`)})
	if !docked.Success {
		t.Fatalf("dock a copy: %s", protocol.Deref(docked.Error))
	}
	s.closeTile(kept)
	if closed := requestCloseDesktop(s.app, viewProfile(t, s.w, profile).desktops[other.ID]); !closed.Success {
		t.Fatalf("close the desktop: %s", protocol.Deref(closed.Error))
	}
	if after := phone.opensSurface(kept.Surface); textOf(after, "t") != "one" {
		t.Fatalf("after the desktop closed the ask's surface = %+v, want it open", after)
	}
	if again := s.openFile("s1", kept.Surface, fmt.Sprintf(oneText, "Kept", "two")); again.TileID == "" {
		t.Fatal("opening the surface again put it in no tile")
	}
	phone.showsSurface("the reopened surface", func(c homegateway.HomeGatewaySurfaceChanged) bool { return textOf(c, "t") == "two" })
}
