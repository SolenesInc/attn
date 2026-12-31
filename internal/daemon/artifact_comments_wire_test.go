package daemon_test

import (
	"bufio"
	"encoding/json"
	"fmt"
	"net"
	"net/http"
	"os"
	"strings"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

var launcherComments = []protocol.ArtifactComment{
	{Version: 1, Text: "oma ×3", Path: "div.as > span.mchips > span.mchip", Box: protocol.ArtifactBox{X: 694, Y: 380, Width: 54, Height: 18}, Words: "what is the x2, x3 in the machines?"},
	{Version: 2, Text: "  ", Path: "div.q > div.qbox > input#qin", Box: protocol.ArtifactBox{X: 308, Y: 248, Width: 670, Height: 20}, Words: "positioning of form fields seems misaligned\nthe buttons too"},
}

const launcherCommentsMessage = "The user commented on artifact launcher, seen in a 1100×813 window:\n\n" +
	"1. On “oma ×3” in version 1 (div.as > span.mchips > span.mchip, 54×18 at 694,380): what is the x2, x3 in the machines?\n" +
	"2. On an element with no text in version 2 (div.q > div.qbox > input#qin, 670×20 at 308,248):\n   > positioning of form fields seems misaligned\n   > the buttons too"

func commentFromApp(app *testworld.Peer, id string, comments []protocol.ArtifactComment) protocol.ArtifactCommentResultMessage {
	app.T.Helper()
	requestID := uuid.NewString()
	return testworld.Request(app, protocol.ArtifactCommentMessage{
		Cmd: protocol.CmdArtifactComment, RequestID: requestID, ArtifactID: id,
		Window: protocol.ArtifactWindow{Width: 1100, Height: 813}, Comments: comments,
	}, protocol.EventArtifactCommentResult, func(r protocol.ArtifactCommentResultMessage) bool { return r.RequestID == requestID })
}

func (p *testPhone) comment(id string, words string) homegateway.HomeGatewayArtifactCommentResult {
	p.t.Helper()
	requestID := uuid.NewString()
	frame := p.request(homegateway.HomeGatewayArtifactCommentCommand{
		Cmd: "artifact_comment", RequestID: requestID, ArtifactID: id,
		Window:   homegateway.HomeGatewayArtifactWindow{Width: 390, Height: 760},
		Comments: []homegateway.HomeGatewayArtifactComment{{Version: 1, Text: "Two layouts", Path: "body > p", Box: homegateway.HomeGatewayArtifactBox{X: 8, Y: 16, Width: 374, Height: 18}, Words: words}},
	}, requestID)
	var result homegateway.HomeGatewayArtifactCommentResult
	if err := json.Unmarshal(frame, &result); err != nil || result.Event != "artifact_comment_result" {
		p.t.Fatalf("the home answered %s, want artifact_comment_result", frame)
	}
	return result
}

func (p *testPhone) receiverOf(id string) bool {
	p.t.Helper()
	p.send(homegateway.HomeGatewayArtifactOpen{Cmd: "artifact_open", ArtifactID: id})
	var changed homegateway.HomeGatewayArtifactChanged
	p.next("artifact_changed", &changed)
	p.send(homegateway.HomeGatewayArtifactClose{Cmd: "artifact_close", ArtifactID: id})
	if changed.ArtifactID != id || changed.Receiver == nil {
		p.t.Fatalf("artifact_changed = %+v, want %s saying whether it has a receiver", changed, id)
	}
	return *changed.Receiver
}

// streamedReceiver reads the artifact's /events stream as the Mac app does, up to its first version.
func streamedReceiver(t *testing.T, w *world, id string) string {
	t.Helper()
	_, receiver := streamedOpening(t, w, id)
	return receiver
}

// streamedOpening reads the artifact's /events stream as the Mac app does, up to its first version: the name and
// whether someone receives comments.
func streamedOpening(t *testing.T, w *world, id string) (name, receiver string) {
	t.Helper()
	conn, err := net.Dial("tcp", w.WSAddr)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	_, port, _ := net.SplitHostPort(w.WSAddr)
	fmt.Fprintf(conn, "GET /events HTTP/1.0\r\nHost: %s:%s\r\nAccept: text/event-stream\r\n\r\n", hostOf(id), port)
	lines := bufio.NewScanner(conn)
	for lines.Scan() {
		switch line := lines.Text(); {
		case line == "event: name":
			lines.Scan()
			name = strings.TrimPrefix(lines.Text(), "data: ")
		case line == "event: receiver":
			lines.Scan()
			receiver = strings.TrimPrefix(lines.Text(), "data: ")
		case line == "event: version":
			return name, receiver
		}
	}
	t.Fatalf("the /events stream of %s ended before a version: %v", id, lines.Err())
	return "", ""
}

// artifactStream is one artifact /events stream held open, read as the Mac app reads it.
type artifactStream struct {
	t     *testing.T
	lines *bufio.Scanner
}

func openArtifactStream(t *testing.T, w *world, id string) artifactStream {
	t.Helper()
	conn, err := net.Dial("tcp", w.WSAddr)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { conn.Close() })
	_, port, _ := net.SplitHostPort(w.WSAddr)
	fmt.Fprintf(conn, "GET /events HTTP/1.0\r\nHost: %s:%s\r\nAccept: text/event-stream\r\n\r\n", hostOf(id), port)
	return artifactStream{t: t, lines: bufio.NewScanner(conn)}
}

// awaitEvent reads the stream until the event says data.
func (s artifactStream) awaitEvent(event, data string) {
	s.t.Helper()
	var heard []string
	for s.lines.Scan() {
		if s.lines.Text() != "event: "+event {
			continue
		}
		s.lines.Scan()
		heard = append(heard, strings.TrimPrefix(s.lines.Text(), "data: "))
		if heard[len(heard)-1] == data {
			return
		}
	}
	s.t.Fatalf("the stream ended having said %s %q, want %s: %v", event, heard, data, s.lines.Err())
}

// awaitReceiver reads the stream's receiver events until one says want, and gives those it read.
func (s artifactStream) awaitReceiver(want string) []string {
	s.t.Helper()
	var heard []string
	for s.lines.Scan() {
		if s.lines.Text() != "event: receiver" {
			continue
		}
		s.lines.Scan()
		heard = append(heard, strings.TrimPrefix(s.lines.Text(), "data: "))
		if heard[len(heard)-1] == want {
			return heard
		}
	}
	s.t.Fatalf("the stream ended having said receivers %q, want %s: %v", heard, want, s.lines.Err())
	return nil
}

func TestAnOpenArtifactStreamSaysWhoReceivesCommentsEachTimeThatChanges(t *testing.T) {
	w := newWorld(t, fakeagent.Codex, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	if err := os.MkdirAll(w.Path("shop"), 0o700); err != nil {
		t.Fatal(err)
	}
	a := artifactWorld{t: t, w: w}
	publish := func(session, name string) string {
		t.Helper()
		published, err := a.publish(session, name+".html", "<!doctype html><p>Two layouts</p>", nil)
		if err != nil {
			t.Fatal(err)
		}
		return published.Artifact.ID
	}
	nameOf := func(session string) string {
		t.Helper()
		return testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.Label != "" }).Label
	}

	notes := w.Spawn(app, fakeagent.Claude, w.Path("shop"), func(m *protocol.SpawnSessionMessage) { m.Label = protocol.Ptr("Board notes") })
	notesRun := w.Launched(notes)
	awaitClaudeAtItsPrompt(app, notes)
	takeTurn(app, notesRun, notes)
	board := openArtifactStream(t, w, publish(notes, "board"))
	t.Logf("the publisher: %q", board.awaitReceiver(`{"to":"Board notes"}`))
	if renamed := renameFromApp(app, protocol.RenameSessionMessage{Cmd: protocol.CmdRenameSession, SessionID: protocol.SessionID(notes), Label: "Fix the parser"}, notes); !renamed.Success {
		t.Fatalf("renaming the publisher: %+v", renamed)
	}
	t.Logf("renamed: %q", board.awaitReceiver(`{"to":"Fix the parser"}`))
	if closed := closeFromApp(app, notes); !closed.Accepted {
		t.Fatalf("close %s: %+v", notes, closed)
	}
	t.Logf("closed: %q", board.awaitReceiver(`{"none":"the session that published it has ended"}`))
	if reopened := reopenOverTheWebSocket(app, notes); !reopened.Success {
		t.Fatalf("reopen %s: %s", notes, protocol.Deref(reopened.Error))
	}
	w.Launched(notes)
	t.Logf("reopened: %q", board.awaitReceiver(`{"to":"Fix the parser"}`))

	cwd := registerDelegationCaller(t, w, cli, "caller")
	seed := plantDelegationSeed(t, cli, "caller", "Lay out the launcher")
	first, err := cli.Delegate(delegateAtSeed("caller", cwd, seed))
	if err != nil {
		t.Fatal(err)
	}
	w.Launched(string(first.SessionID))
	launcher := openArtifactStream(t, w, publish(string(first.SessionID), "launcher"))
	t.Logf("the tender: %q", launcher.awaitReceiver(`{"to":"`+nameOf(string(first.SessionID))+`"}`))
	handover := delegateAtSeed("caller", cwd, seed)
	handover.Assignment.Handover = &protocol.DelegateHandover{}
	second, err := cli.Delegate(handover)
	if err != nil {
		t.Fatal(err)
	}
	w.Launched(string(second.SessionID))
	t.Logf("handed over: %q", launcher.awaitReceiver(`{"to":"`+nameOf(string(second.SessionID))+`"}`))
}

func TestCommentsOnAnArtifactReachItsSeedsTenderElseItsPublisherAsOneMessage(t *testing.T) {
	w := newWorld(t, fakeagent.Codex, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	if err := os.MkdirAll(w.Path("shop"), 0o700); err != nil {
		t.Fatal(err)
	}
	_, port, err := net.SplitHostPort(w.WSAddr)
	if err != nil {
		t.Fatal(err)
	}
	a := artifactWorld{t: t, w: w, port: port}
	start := func() (string, *fakeagent.Run) {
		t.Helper()
		id := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
		run := w.Launched(id)
		awaitClaudeAtItsPrompt(app, id)
		return id, run
	}
	publish := func(session, name, page string) string {
		t.Helper()
		published, err := a.publish(session, name+".html", page, nil)
		if err != nil {
			t.Fatal(err)
		}
		return published.Artifact.ID
	}

	cwd := registerDelegationCaller(t, w, cli, "caller")
	seed := plantDelegationSeed(t, cli, "caller", "Lay out the launcher")
	first, err := cli.Delegate(delegateAtSeed("caller", cwd, seed))
	if err != nil {
		t.Fatal(err)
	}
	w.Launched(string(first.SessionID))
	launcher := publish(string(first.SessionID), "launcher", "<!doctype html><p>Two layouts</p>")
	publish(string(first.SessionID), "launcher", "<!doctype html><p>Two layouts, closer</p>")
	handover := delegateAtSeed("caller", cwd, seed)
	handover.Assignment.Handover = &protocol.DelegateHandover{}
	second, err := cli.Delegate(handover)
	if err != nil {
		t.Fatal(err)
	}
	tender := w.Launched(string(second.SessionID))
	tender.Prompted()
	tender.Reply("Picked up the launcher. <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(app, string(second.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })

	if result := commentFromApp(app, launcher, launcherComments); !result.Success {
		t.Fatalf("commenting on the seed's artifact answered %s, want it sent", protocol.Deref(result.Error))
	}
	if got := tender.DeliveredPrompt(); got != launcherCommentsMessage {
		t.Fatalf("the seed's tender was typed\n%s\nwant\n%s", got, launcherCommentsMessage)
	}

	notes, notesRun := start()
	board := publish(notes, "board", "<!doctype html><p>Two layouts</p>")
	phone := connectPhone(t, w, "phone", app.SelectedProfile())
	phone.welcomed()
	if !phone.receiverOf(board) || !strings.HasPrefix(streamedReceiver(t, w, board), `{"to":`) {
		t.Fatalf("an artifact whose publisher runs says it has no receiver")
	}
	if name, _ := streamedOpening(t, w, board); name != "board" {
		t.Fatalf("the /events stream of board names it %q, want its name for the Mac app's tab", name)
	}
	if result := phone.comment(board, "make the heading smaller"); result.Error != nil {
		t.Fatalf("commenting from the phone answered %s, want it sent", *result.Error)
	}
	if got := notesRun.Prompted(); !strings.HasPrefix(got, "The user commented on artifact board (version 1), seen in a 390×760 window:") || !strings.HasSuffix(got, "): make the heading smaller") {
		t.Fatalf("the publisher of an artifact of no seed was typed %q, want the phone's comment", got)
	}

	draft, draftRun := start()
	sheet := publish(draft, "launcher", "<!doctype html><p>One layout</p>")
	publish(draft, "launcher", "<!doctype html><p>One layout, wider</p>")
	for _, origin := range []string{hostOf(sheet), "127.0.0.1", "evil.example", ""} {
		if status, why := a.commentFromPage(pageOf(sheet), origin, launcherComments); status != http.StatusForbidden {
			t.Fatalf("a comment post with Origin %q answered %d %s, want 403", origin, status, why)
		}
	}
	if status, why := a.commentFromPage(pageOf(sheet), pageOf(sheet), launcherComments); status != http.StatusNoContent {
		t.Fatalf("commenting from the artifact's page answered %d %s, want it sent", status, why)
	}
	if got := draftRun.Prompted(); got != launcherCommentsMessage {
		t.Fatalf("the publisher was typed\n%s\nfrom the artifact's page, want the message the app sends\n%s", got, launcherCommentsMessage)
	}
	draftRun.Reply("Moved the fields.")
	a.commentAndLeave(pageOf(sheet), launcherComments)
	if got := draftRun.Prompted(); got != launcherCommentsMessage {
		t.Fatalf("the publisher was typed\n%s\nfrom a page that closed at once, want\n%s", got, launcherCommentsMessage)
	}

	if closed := closeFromApp(app, notes); !closed.Accepted {
		t.Fatalf("close %s: %+v", notes, closed)
	}
	if phone.receiverOf(board) || streamedReceiver(t, w, board) != `{"none":"the session that published it has ended"}` {
		t.Fatalf("an artifact whose publisher ended says it has a receiver")
	}
	if result := phone.comment(board, "still too big"); result.Error == nil || !strings.Contains(*result.Error, "has ended") {
		t.Fatalf("commenting with no receiver from the phone answered %+v, want a refusal saying the publisher ended", result)
	}
	if result := commentFromApp(app, board, launcherComments[:1]); result.Success || !strings.Contains(protocol.Deref(result.Error), "no agent receives your comments") {
		t.Fatalf("commenting with no receiver from the app answered %+v, want a refusal", result)
	}
	if status, why := a.commentFromPage(pageOf(board), pageOf(board), launcherComments[:1]); status != http.StatusUnprocessableEntity || !strings.Contains(why, "no agent receives your comments") {
		t.Fatalf("commenting with no receiver from the artifact's page answered %d %s, want a refusal saying why", status, why)
	}

	side := createProfile(app, "Side")
	selectProfile(app, string(side.ID))
	if result := commentFromApp(app, launcher, launcherComments); result.Success || protocol.Deref(result.Error) != "no artifact "+launcher {
		t.Fatalf("an app on another profile commenting answered %+v, want no artifact %s", result, launcher)
	}
	stranger := connectPhone(t, w, "stranger", string(side.ID))
	stranger.welcomed()
	if result := stranger.comment(launcher, "from elsewhere"); result.Error == nil || *result.Error != "no artifact "+launcher {
		t.Fatalf("a phone of another profile commenting answered %+v, want no artifact %s", result, launcher)
	}
}

func TestASessionThatClaimsASeedPublishesNewVersionsOfTheSeedsArtifacts(t *testing.T) {
	w := newWorld(t, fakeagent.Codex, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	if err := os.MkdirAll(w.Path("shop"), 0o700); err != nil {
		t.Fatal(err)
	}
	a := artifactWorld{t: t, w: w}
	cwd := registerDelegationCaller(t, w, cli, "caller")
	seed := plantDelegationSeed(t, cli, "caller", "Lay out the launcher")
	first, err := cli.Delegate(delegateAtSeed("caller", cwd, seed))
	if err != nil {
		t.Fatal(err)
	}
	w.Launched(string(first.SessionID))
	published, err := a.publish(string(first.SessionID), "launcher.html", "<!doctype html><p>Two layouts</p>", nil)
	if err != nil {
		t.Fatal(err)
	}

	claimer := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	w.Launched(claimer)
	awaitClaudeAtItsPrompt(app, claimer)
	var tended map[string]any
	if err := cli.RunCommand("seed tend", protocol.SessionID(claimer), map[string]any{"seed": seed, "force": true}, &tended); err != nil {
		t.Fatal(err)
	}
	again, err := a.publish(claimer, "launcher.html", "<!doctype html><p>Two layouts, closer</p>", nil)
	if err != nil {
		t.Fatal(err)
	}
	if again.Artifact.ID != published.Artifact.ID || again.Artifact.Version != 2 {
		t.Fatalf("the seed's new tender publishing launcher made %s version %d, want %s version 2", again.Artifact.ID, again.Artifact.Version, published.Artifact.ID)
	}
}
