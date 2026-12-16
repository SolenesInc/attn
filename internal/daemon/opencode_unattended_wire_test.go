package daemon_test

import (
	"encoding/json"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const allowEverything = `[{"action":"*","resource":"*","effect":"allow"}]`

func openCodeRootOf(t *testing.T, w *world, session string) *fakeagent.OpenCodeSession {
	t.Helper()
	for _, s := range onlyOpenCodeDB(t, w).Sessions {
		if s.Metadata["attn"] == session {
			return s
		}
	}
	t.Fatalf("the OpenCode server holds no conversation of session %s", session)
	return nil
}

// callOpenCodeServer calls the world's one OpenCode server as attn does.
func callOpenCodeServer(t *testing.T, w *world, method, path, body string) {
	t.Helper()
	db, _ := onlyOpenCodeDBAt(t, w)
	dir := filepath.Dir(db)
	password, err := os.ReadFile(filepath.Join(dir, "password"))
	if err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(filepath.Join(dir, "address.json"))
	if err != nil {
		t.Fatal(err)
	}
	var address struct{ URL string }
	if err := json.Unmarshal(data, &address); err != nil {
		t.Fatal(err)
	}
	req, err := http.NewRequest(method, address.URL+path, strings.NewReader(body))
	if err != nil {
		t.Fatal(err)
	}
	req.SetBasicAuth("opencode", strings.TrimSpace(string(password)))
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	resp.Body.Close()
	if resp.StatusCode/100 != 2 {
		t.Fatalf("%s %s answered HTTP %d", method, path, resp.StatusCode)
	}
}

func TestAYoloOpenCodeSessionRunsWithoutAskingWhileAnInteractiveOneOnTheSameServerStillAsks(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app := w.App()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	shop := w.Path("shop")
	spawn := func(yolo bool) (string, string) {
		session := w.Spawn(app, fakeagent.OpenCode, shop, func(m *protocol.SpawnSessionMessage) {
			m.Kind = protocol.Ptr(protocol.SessionKindTerminal)
			m.YoloMode = protocol.Ptr(yolo)
		})
		terminal := app.Terminal(session)
		app.AwaitTerminalScreen(terminal, "opencode follows the server")
		return session, terminal
	}
	attended, attendedTerminal := spawn(false)
	unattended, unattendedTerminal := spawn(true)
	if got := string(openCodeRootOf(t, w, unattended).Permissions); got != allowEverything {
		t.Errorf("the yolo session's conversation has the rules %s, want %s", got, allowEverything)
	}
	if got := string(openCodeRootOf(t, w, attended).Permissions); got != "[]" {
		t.Errorf("the attended session's conversation has the rules %s, want none", got)
	}

	mark := len(app.Log())
	typeInto(app, attendedTerminal, "prompt ask npm publish\r")
	app.AwaitTerminalScreen(attendedTerminal, "opencode asks npm publish")
	testworld.AwaitSessionSince(app, mark, attended, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
	typeInto(app, unattendedTerminal, "prompt child ask rm -rf build\r")
	app.AwaitTerminalScreen(unattendedTerminal, "opencode said: allowed: rm -rf build")
	for _, raw := range app.Log()[mark:] {
		var carrier struct{ Session *protocol.Session }
		if json.Unmarshal(raw, &carrier) == nil && carrier.Session != nil && string(carrier.Session.ID) == unattended && carrier.Session.State == protocol.SessionStatePendingApproval {
			t.Fatalf("the yolo session waited on an approval: %+v", carrier.Session)
		}
	}
	typeInto(app, attendedTerminal, "approve\r")
	app.AwaitTerminalScreen(attendedTerminal, "opencode said: once: npm publish")

	callOpenCodeServer(t, w, http.MethodPatch, "/api/session/"+openCodeRootOf(t, w, attended).ID, `{"permissions":`+allowEverything+`}`)
	if r := reloadOpenCode(app, attended); !r.Success {
		t.Fatalf("reloading the attended session: %+v", r)
	}
	if got := string(openCodeRootOf(t, w, attended).Permissions); got != "[]" {
		t.Errorf("after a reload the attended session's conversation has the rules %s, want none again", got)
	}
	if r := reloadOpenCode(app, unattended); !r.Success {
		t.Fatalf("reloading the yolo session: %+v", r)
	}
	if got := string(openCodeRootOf(t, w, unattended).Permissions); got != allowEverything {
		t.Errorf("after a reload the yolo session's conversation has the rules %s, want %s", got, allowEverything)
	}
}

func openCodeModelCall(t *testing.T, w *world, token *protocol.PairedSenderToken, limit time.Duration, edit func(*protocol.SenderModelCallMessage)) *protocol.SenderModelCallResult {
	t.Helper()
	msg := protocol.SenderModelCallMessage{
		Cmd: protocol.CmdSenderModelCall, Harness: protocol.Ptr("opencode"), Input: "hello",
		LimitMs: int(limit.Milliseconds()), Purpose: "test", SenderToken: token.Token, System: "Answer briefly.",
	}
	edit(&msg)
	var response protocol.Response
	commandSocketRoundTrip(t, w, msg, &response)
	if !response.Ok || response.SenderModelCallResult == nil {
		t.Fatalf("the model call was refused: %+v", response)
	}
	return response.SenderModelCallResult
}

func commandSocketRoundTrip(t *testing.T, w *world, msg any, out any) {
	t.Helper()
	conn, err := w.DialUnix()
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	if err := conn.SetDeadline(time.Now().Add(fakeagent.HangGuard)); err != nil {
		t.Fatal(err)
	}
	if err := json.NewEncoder(conn).Encode(msg); err != nil {
		t.Fatal(err)
	}
	if err := json.NewDecoder(conn).Decode(out); err != nil {
		t.Fatal(err)
	}
}

func TestOpenCodeAnswersModelCallsInAConversationThatAllowsNoToolAndLeavesNone(t *testing.T) {
	w := &world{World: prepareWorld(t, fakeagent.OpenCode)}
	t.Setenv("ATTN_HEADLESS_TASKS", "on")
	w.start()
	app := w.TrustedApp()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	token := pairSenderInApp(t, w.Client(), app, "Dictation")

	answered := openCodeModelCall(t, w, token, fakeagent.HangGuard, func(m *protocol.SenderModelCallMessage) { m.Model = protocol.Ptr("fakeprov/fake-large") })
	if protocol.Deref(answered.Text) != "answer: hello" || answered.Model != "fakeprov/fake-large" || answered.Error != nil {
		t.Fatalf("the model call answered %+v, want fake-large's answer", answered)
	}
	profile, _ := onlyOpenCodeDBAt(t, w)
	fakeagent.AwaitOpenCodeServerGone(t, profile)

	session := w.Spawn(app, fakeagent.OpenCode, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.Kind = protocol.Ptr(protocol.SessionKindTerminal)
	})
	app.AwaitTerminalScreen(app.Terminal(session), "opencode follows the server")
	light := openCodeModelCall(t, w, token, fakeagent.HangGuard, func(m *protocol.SenderModelCallMessage) { m.Tier = protocol.Ptr(protocol.ModelTierLight) })
	if light.Model != "fakeprov/fake-luna" {
		t.Errorf("a light call ran on %q, want fakeprov/fake-luna, the model the shipped rules put in the light tier", light.Model)
	}
	failed := openCodeModelCall(t, w, token, fakeagent.HangGuard, func(m *protocol.SenderModelCallMessage) { m.Input = "fail" })
	if !strings.Contains(protocol.Deref(failed.Error), "authentication failed") {
		t.Errorf("a call the provider refused answered %+v, want an authentication failure", failed)
	}
	generating := fakeagent.OpenCodeGenerating(t, profile)
	lateCall := make(chan *protocol.SenderModelCallResult, 1)
	go func() {
		lateCall <- openCodeModelCall(t, w, token, time.Second, func(m *protocol.SenderModelCallMessage) { m.Input = "slow" })
	}()
	select {
	case <-generating:
	case <-time.After(fakeagent.HangGuard):
		t.Fatalf("the slow call did not reach the server within %s", fakeagent.HangGuard)
	}
	if db, _ := fakeagent.ReadOpenCodeDB(profile); len(db.Sessions) != 2 {
		t.Errorf("while the slow call ran the profile's server held %d conversations, want the session's and the call's: the earlier calls' deleted", len(db.Sessions))
	}
	w.clock.Fire(daemon.ModelCallLimitTimer)
	if late := <-lateCall; late.LimitMs == nil {
		t.Errorf("a call past its limit answered %+v, want the limit", late)
	}
	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(session)})
	fakeagent.AwaitOpenCodeServerGone(t, profile)

	if dbs := openCodeDBs(t, w); len(dbs) != 1 {
		t.Errorf("the calls ran on %d OpenCode servers, want the profile's alone", len(dbs))
	}
	db, err := fakeagent.ReadOpenCodeDB(profile)
	if err != nil {
		t.Fatal(err)
	}
	for _, kept := range db.Sessions {
		if kept.Metadata["attn"] != session {
			t.Errorf("the server keeps conversation %s (%v) after the calls, want only the session's", kept.ID, kept.Metadata)
		}
	}
	outcomes := []string{"answered", "answered", "failed", "cancelled"}
	if len(db.Generated) != len(outcomes) {
		t.Fatalf("the server answered %d calls, want %d: %+v", len(db.Generated), len(outcomes), db.Generated)
	}
	for i, call := range db.Generated {
		if call.Outcome != outcomes[i] {
			t.Errorf("call %d ended %s, want %s", i+1, call.Outcome, outcomes[i])
		}
		if string(call.Permissions) != `[{"action":"*","resource":"*","effect":"deny"}]` || !call.Archived {
			t.Errorf("call %d ran in a conversation with the rules %s, archived %v, want every tool denied and archived, so no session list shows it", i+1, call.Permissions, call.Archived)
		}
		if len(call.Context) != 0 || !strings.HasPrefix(call.Prompt, "Answer briefly.\n\n") || filepath.Base(call.Directory) != "calls" {
			t.Errorf("call %d ran in %q with context %q and prompt %q, want attn's calls folder and the system text before the input", i+1, call.Directory, call.Context, call.Prompt)
		}
	}

	var log protocol.Response
	commandSocketRoundTrip(t, w, protocol.ModelCallLogMessage{Cmd: protocol.CmdModelCallLog}, &log)
	if len(log.ModelCalls) != len(outcomes) {
		t.Fatalf("the model call log holds %d calls, want %d", len(log.ModelCalls), len(outcomes))
	}
	for _, call := range log.ModelCalls {
		if call.Model != "fakeprov/fake-large" || call.Outcome != protocol.ModelCallOutcomeAnswered {
			continue
		}
		if call.TokensIn != 125 || call.TokensOut != 10 || protocol.Deref(call.CostUsd) != 0.01 || call.UsdSource != protocol.ModelCallUsdSourceReported {
			t.Errorf("the answered call's usage = %d in, %d out, $%v (%s), want 125 in, 10 out, $0.01 reported", call.TokensIn, call.TokensOut, protocol.Deref(call.CostUsd), call.UsdSource)
		}
	}
}

func TestAnAttendedSessionThatPicksUpAYoloConversationMakesItsExistingSubagentsAsk(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app := w.App()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	shop := w.Path("shop")
	unattended := w.Spawn(app, fakeagent.OpenCode, shop, func(m *protocol.SpawnSessionMessage) {
		m.Kind = protocol.Ptr(protocol.SessionKindTerminal)
		m.YoloMode = protocol.Ptr(true)
	})
	unattendedTerminal := app.Terminal(unattended)
	app.AwaitTerminalScreen(unattendedTerminal, "opencode follows the server")
	typeInto(app, unattendedTerminal, "prompt child ask rm -rf build\r")
	app.AwaitTerminalScreen(unattendedTerminal, "opencode said: allowed: rm -rf build")
	conversation := openCodeRootOf(t, w, unattended).ID
	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(unattended)})
	testworld.Await(app, protocol.EventSessionUnregistered, func(m protocol.SessionUnregisteredMessage) bool { return string(m.Session.ID) == unattended })

	attended := w.Spawn(app, fakeagent.OpenCode, shop, func(m *protocol.SpawnSessionMessage) {
		m.Kind = protocol.Ptr(protocol.SessionKindTerminal)
		m.ResumeSessionID = protocol.Ptr(conversation)
	})
	attendedTerminal := app.Terminal(attended)
	app.AwaitTerminalScreen(attendedTerminal, "opencode follows the server")
	for _, s := range onlyOpenCodeDB(t, w).Sessions {
		if string(s.Permissions) != "[]" {
			t.Errorf("after an attended session picked up the conversation, %s (parent %q) keeps the rules %s, want none", s.ID, s.ParentID, s.Permissions)
		}
	}
	mark := len(app.Log())
	typeInto(app, attendedTerminal, "prompt again ask rm -rf build\r")
	app.AwaitTerminalScreen(attendedTerminal, "opencode asks rm -rf build")
	testworld.AwaitSessionSince(app, mark, attended, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
}

func TestAnOpenCodeModelCallAnswersWithTheCallingProfilesSignInsAlone(t *testing.T) {
	w := &world{World: prepareWorld(t, fakeagent.OpenCode)}
	t.Setenv("ATTN_HEADLESS_TASKS", "on")
	w.start()
	app := w.TrustedApp()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	work := pairSenderInApp(t, w.Client(), app, "Dictation")
	side := createProfile(app, "Side")
	elsewhere := pairSenderInApp(t, w.Client(), w.TrustedApp(side.ID), "Dictation")

	session := w.Spawn(app, fakeagent.OpenCode, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.Kind = protocol.Ptr(protocol.SessionKindTerminal)
	})
	app.AwaitTerminalScreen(app.Terminal(session), "opencode follows the server")
	account := fakeagent.OpenCodeAccountModel.Provider + "/" + fakeagent.OpenCodeAccountModel.ID
	callOpenCodeServer(t, w, http.MethodPost, "/api/fake/signin", `{"provider":"`+fakeagent.OpenCodeAccountModel.Provider+`"}`)
	const leftover = "ses_attncall000000000000000000"
	callOpenCodeServer(t, w, http.MethodPost, "/api/session", `{"id":"`+leftover+`","location":{"directory":"/tmp"},"metadata":{"attn":"model call"}}`)
	callOpenCodeServer(t, w, http.MethodPatch, "/api/session/"+leftover, `{"archived":true}`)
	for i := range fakeagent.OpenCodeSessionPage {
		archived := fmt.Sprintf("ses_aa%03d", i)
		callOpenCodeServer(t, w, http.MethodPost, "/api/session", `{"id":"`+archived+`","location":{"directory":"/tmp"}}`)
		callOpenCodeServer(t, w, http.MethodPatch, "/api/session/"+archived, `{"archived":true}`)
	}
	path, _ := onlyOpenCodeDBAt(t, w)
	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(session)})
	fakeagent.AwaitOpenCodeServerGone(t, path)

	signedIn := openCodeModelCall(t, w, work, fakeagent.HangGuard, func(m *protocol.SenderModelCallMessage) { m.Model = protocol.Ptr(account) })
	if protocol.Deref(signedIn.Text) != "answer: hello" || signedIn.Error != nil {
		t.Errorf("a call for the profile that signed in to %s answered %+v, want its answer", account, signedIn)
	}
	if db, _ := fakeagent.ReadOpenCodeDB(path); db.Sessions[leftover] != nil {
		t.Errorf("the server kept the model call conversation a stopped daemon left, want it deleted when the server started")
	}
	other := openCodeModelCall(t, w, elsewhere, fakeagent.HangGuard, func(m *protocol.SenderModelCallMessage) { m.Model = protocol.Ptr(account) })
	if other.Error == nil {
		t.Errorf("a call for another profile on %s answered %+v, want a refusal: that profile never signed in", account, other)
	}
}
