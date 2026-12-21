package daemon_test

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"syscall"
	"testing"

	"github.com/modelcontextprotocol/go-sdk/mcp"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/testworld"
)

func openCodeRoot(t *testing.T, w *world) *fakeagent.OpenCodeSession {
	t.Helper()
	for _, s := range onlyOpenCodeDB(t, w).Sessions {
		if s.ParentID == "" && s.Fork == nil {
			return s
		}
	}
	t.Fatal("the OpenCode server holds no root conversation")
	return nil
}

func openCodeMessages(t *testing.T, w *world, kind string) []fakeagent.OpenCodeMessage {
	t.Helper()
	var out []fakeagent.OpenCodeMessage
	for _, m := range openCodeRoot(t, w).Messages {
		if m.Type == kind {
			out = append(out, m)
		}
	}
	return out
}

// stateAfter is the first state of session id, after it reached reason in the app's log since mark, that is not working.
func stateAfter(app *testworld.Peer, mark int, id string, reason string) protocol.Session {
	reached := false
	for _, raw := range app.Log()[mark:] {
		var carrier struct {
			Session  *protocol.Session  `json:"session"`
			Sessions []protocol.Session `json:"sessions"`
		}
		if json.Unmarshal(raw, &carrier) != nil {
			continue
		}
		if carrier.Session != nil {
			carrier.Sessions = append(carrier.Sessions, *carrier.Session)
		}
		for _, s := range carrier.Sessions {
			switch {
			case string(s.ID) != id:
			case protocol.Deref(s.StateReason) == reason:
				reached = true
			case reached && s.State != protocol.SessionStateWorking:
				return s
			}
		}
	}
	return protocol.Session{}
}

func TestAnOpenCodeTerminalsStateTitleAndCostComeFromItsServer(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "lead")
	setSetting(t, app, "opencode_terminal_enabled", "true")
	mark := len(app.Log())
	checkout := w.Spawn(app, fakeagent.OpenCode, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.Kind = protocol.Ptr(protocol.SessionKindTerminal)
		m.InitialPrompt = protocol.Ptr("say the coupon field is in")
	})
	terminal := app.Terminal(checkout)
	app.AwaitTerminalScreen(terminal, "opencode follows the server")
	settled := testworld.AwaitSessionSince(app, mark, checkout, func(s protocol.Session) bool {
		return s.Label == "fake title: say the coupon field is in" && s.State != protocol.SessionStateWorking && s.State != protocol.SessionStateLaunching &&
			s.Usage != nil && s.Usage.TotalTokens == 110
	})
	if cost := protocol.Deref(settled.Usage.CostUsd); cost < 0.0099 || cost > 0.0101 {
		t.Errorf("the session's cost = %v, want the server's $0.01", cost)
	}

	mark = len(app.Log())
	typeInto(app, terminal, "prompt asks rm -rf build|npm publish\r")
	app.AwaitTerminalScreen(terminal, "opencode asks npm publish")
	approval := testworld.AwaitSessionSince(app, mark, checkout, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
	if reason := protocol.Deref(approval.StateReason); reason != "approval_open" {
		t.Errorf("the pending approval's reason = %q, want approval_open", reason)
	}
	typeInto(app, terminal, "approve\r")
	typeInto(app, terminal, "approve\r")
	app.AwaitTerminalScreen(terminal, "opencode said: once, once: rm -rf build|npm publish")
	app.AwaitTerminalScreen(terminal, "opencode turn 1 succeeded")
	testworld.AwaitSessionSince(app, mark, checkout, func(s protocol.Session) bool {
		return s.State != protocol.SessionStatePendingApproval && s.State != protocol.SessionStateWorking
	})

	mark = len(app.Log())
	typeInto(app, terminal, "prompt hold\r")
	app.AwaitTerminalScreen(terminal, "opencode turn 2 started")
	testworld.AwaitSessionSince(app, mark, checkout, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	steered := sendPeerMessage(t, cli, "lead", checkout, "Use the shared coupon table.", "steer")
	if steered.Status != protocol.AgentMsgStatusSteered {
		t.Fatalf("a steer to the working session = %+v, want steered", steered)
	}
	mark = len(app.Log())
	typeInto(app, terminal, "release\r")
	app.AwaitTerminalScreen(terminal, "opencode turn 2 succeeded")
	testworld.AwaitSessionSince(app, mark, checkout, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if as := protocol.Deref(peerMessageStatus(t, cli, "lead", steered.MessageID).DeliveredAs); as != protocol.PeerTurnSteer {
		t.Errorf("the steer was delivered as %q, want as a steer", as)
	}

	mark = len(app.Log())
	typeInto(app, terminal, "prompt hold\r")
	app.AwaitTerminalScreen(terminal, "opencode turn 3 started")
	testworld.AwaitSessionSince(app, mark, checkout, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	stopped := sendPeerMessage(t, cli, "lead", checkout, "say stop and use the shared table", "interrupt")
	if stopped.Status != protocol.AgentMsgStatusInterrupted {
		t.Fatalf("an interrupt of the working session = %+v, want interrupted", stopped)
	}
	app.AwaitTerminalScreen(terminal, "opencode turn 3 interrupted")
	app.AwaitTerminalScreen(terminal, "opencode turn 4 succeeded")
	if as := protocol.Deref(peerMessageStatus(t, cli, "lead", stopped.MessageID).DeliveredAs); as != protocol.PeerTurnInterrupt {
		t.Errorf("the interrupt was delivered as %q, want as an interrupt", as)
	}
	synthetic := 0
	for _, m := range openCodeMessages(t, w, "synthetic") {
		if strings.Contains(m.Text, "Use the shared coupon table.") || strings.Contains(m.Text, "say stop and use the shared table") {
			synthetic++
		}
	}
	if synthetic != 2 {
		t.Errorf("the conversation holds the two peer messages %d times as attn's own input, want twice", synthetic)
	}

	failedAt := len(app.Log())
	typeInto(app, terminal, "prompt fail\r")
	failed := testworld.AwaitSessionSince(app, failedAt, checkout, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
	if reason := protocol.Deref(failed.StateReason); reason != "stop_failed" {
		t.Errorf("after a turn the provider refused, the session's reason = %q, want stop_failed", reason)
	}

	server := onlyOpenCodeDB(t, w).Boots[0]
	mark = len(app.Log())
	typeInto(app, terminal, "prompt ask deploy to production\r")
	app.AwaitTerminalScreen(terminal, "opencode asks deploy to production")
	testworld.AwaitSessionSince(app, mark, checkout, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
	if after := stateAfter(app, failedAt, checkout, "stop_failed"); after.State != protocol.SessionStatePendingApproval {
		t.Errorf("after the failed turn the session went %s (%s) before its next turn, want it to wait on the failure", after.State, protocol.Deref(after.StateReason))
	}
	mark = len(app.Log())
	if err := syscall.Kill(server, syscall.SIGKILL); err != nil {
		t.Fatal(err)
	}
	aborted := testworld.AwaitSessionSince(app, mark, checkout, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if reason := protocol.Deref(aborted.StateReason); reason != "turn_aborted" {
		t.Errorf("after the server died during an approval, the session's reason = %q, want turn_aborted", reason)
	}
	testworld.AwaitSince(app, mark, protocol.EventRuntimeRespawned, func(e protocol.WebSocketEvent) bool { return protocol.Deref(e.ID) == terminal })
	w.App().AwaitTerminalScreen(terminal, "opencode attached to server boot 2")
	for _, m := range openCodeMessages(t, w, "assistant") {
		if strings.Contains(m.Text, "deploy to production") {
			t.Errorf("the conversation ran the approval cut short by its server's death: %q", m.Text)
		}
	}
}

// releaseOpenCodeTurns ends the held turns of the world's one OpenCode server, as its user would while attn is away.
func releaseOpenCodeTurns(t *testing.T, w *world) {
	t.Helper()
	path, _ := onlyOpenCodeDBAt(t, w)
	dir := filepath.Dir(path)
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
	req, err := http.NewRequest(http.MethodPost, address.URL+"/api/fake/release", strings.NewReader("{}"))
	if err != nil {
		t.Fatal(err)
	}
	req.SetBasicAuth("opencode", strings.TrimSpace(string(password)))
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	resp.Body.Close()
	if resp.StatusCode != http.StatusNoContent {
		t.Fatalf("releasing the held turns answered HTTP %d", resp.StatusCode)
	}
}

func TestAnOpenCodeTurnThatEndsWhileAttnIsDownSettlesOnceWhenAttnReturns(t *testing.T) {
	t.Setenv("ATTN_PTY_HOST_BINARY", testworld.SharedHostBinary(t))
	w := newWorld(t, fakeagent.OpenCode)
	t.Cleanup(func() { ptyhost.ReapDataDir(w.Dir) })
	app := w.App()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	checkout := spawnOpenCode(w, app, w.Path("shop"))
	terminal := app.Terminal(checkout)
	app.AwaitTerminalScreen(terminal, "opencode follows the server")

	mark := len(app.Log())
	typeInto(app, terminal, "prompt say first\r")
	app.AwaitTerminalScreen(terminal, "opencode turn 1 succeeded")
	testworld.AwaitSessionSince(app, mark, checkout, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateIdle && s.Usage != nil && s.Usage.TotalTokens == 110
	})

	mark = len(app.Log())
	typeInto(app, terminal, "prompt hold\r")
	app.AwaitTerminalScreen(terminal, "opencode turn 2 started")
	testworld.AwaitSessionSince(app, mark, checkout, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	w.stop()
	releaseOpenCodeTurns(t, w)
	w.start()
	app = w.App()
	app.AwaitTerminalScreen(terminal, "opencode turn 2 succeeded")
	settled := testworld.AwaitSessionSince(app, 0, checkout, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateIdle && s.Usage != nil && s.Usage.TotalTokens == 220
	})
	if cost := protocol.Deref(settled.Usage.CostUsd); cost < 0.0199 || cost > 0.0201 {
		t.Errorf("after attn returned, the session's cost = %v, want the server's $0.02 counted once", cost)
	}
}

func TestOpenCodeConversationsCallAttnAsTheSessionThatShowsThem(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app := w.App()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	checkout, tax := spawnOpenCode(w, app, w.Path("shop")), spawnOpenCode(w, app, w.Path("shop"))
	const (
		throughCLI = `run echo %s $("$ATTN_WRAPPER_PATH" presence --session-id)`
		throughMCP = `mcp attn_record {"script":"console.log('%s ' + presence().session_id)"}`
	)
	asked := 0
	ask := func(session, terminal, step string) {
		t.Helper()
		asked++
		tag := fmt.Sprintf("call-%d", asked)
		typeInto(app, terminal, "prompt "+fmt.Sprintf(step, tag)+"\r")
		app.AwaitTerminalScreen(terminal, "opencode said: "+tag+" ")
		app.AwaitTerminalScreen(terminal, "opencode said: "+tag+" "+session)
	}
	for _, session := range []string{checkout, tax} {
		terminal := app.Terminal(session)
		app.AwaitTerminalScreen(terminal, "opencode follows the server")
		ask(session, terminal, throughCLI)
		ask(session, terminal, throughMCP)
	}
	shared := regexp.MustCompile(`opencode session (ses_\w+)`).FindSubmatch(app.Screen(checkout))
	if shared == nil {
		t.Fatalf("terminal of %s names no conversation: %s", checkout, app.Screen(checkout))
	}
	switched := app.Terminal(tax)
	mark := len(app.Log())
	typeInto(app, switched, "open "+string(shared[1])+"\r")
	if shows := awaitTerminalSessionChange(app, mark, switched, tax); shows != checkout {
		t.Fatalf("after its TUI opened the conversation of %s, terminal %s shows %s", checkout, switched, shows)
	}
	ask(checkout, switched, throughCLI)
	ask(checkout, switched, throughMCP)
	mark = len(app.Log())
	typeInto(app, switched, "prompt ask npm publish\r")
	app.AwaitTerminalScreen(switched, "opencode asks npm publish")
	testworld.AwaitSessionSince(app, mark, checkout, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
	typeInto(app, switched, "approve\r")
	testworld.AwaitSessionSince(app, mark, checkout, func(s protocol.Session) bool {
		return s.State != protocol.SessionStatePendingApproval && s.State != protocol.SessionStateWorking
	})

	taught := 0
	for _, m := range openCodeMessages(t, w, "synthetic") {
		if strings.Contains(m.Text, "`attn_record` runs a script") {
			taught++
		}
	}
	if taught != 1 {
		t.Errorf("the conversation's launch instructions name attn's tools %d times, want once, since its server carries them", taught)
	}
	terminal := app.Terminal(checkout)
	ask(checkout, terminal, "child "+throughCLI)
	ask(checkout, terminal, "child "+throughMCP)

	mark = len(app.Log())
	typeInto(app, terminal, "fork\r")
	forked := awaitTerminalSessionChange(app, mark, terminal, checkout)
	ask(forked, terminal, throughCLI)
	ask(forked, terminal, throughMCP)

	agent := agentToolsCaller{w: w, bearer: agentCredential(t, w, "s.opencode:"+app.SelectedProfile())}
	for name, meta := range map[string]mcp.Meta{
		"no_conversation": nil,
		"no_session":      {"ai.opencode/sessionID": "ses_nobodyholds"},
	} {
		refused, err := agent.tool(t, "attn_record", map[string]any{"script": "return presence()"}, meta)
		if err != nil {
			t.Fatal(err)
		}
		if text := resultText(refused); !refused.IsError || !strings.HasPrefix(text, name+": ") {
			t.Errorf("a call with _meta %v answered %q, want the %s refusal", meta, text, name)
		}
	}
	forged := agentToolsCaller{w: w, bearer: "s.opencode:" + app.SelectedProfile() + ".00"}
	if _, err := forged.connect(t); err == nil {
		t.Error("a server credential with a wrong signature connected to attn's tools")
	}
	other := agentToolsCaller{w: w, bearer: agentCredential(t, w, "s.opencode:another-profile")}
	refused, err := other.tool(t, "attn_record", map[string]any{"script": "return presence()"}, mcp.Meta{"ai.opencode/sessionID": openCodeRoot(t, w).ID})
	if err != nil {
		t.Fatal(err)
	}
	if text := resultText(refused); !refused.IsError || !strings.HasPrefix(text, "no_session: ") {
		t.Errorf("another profile's credential naming this profile's conversation answered %q, want the no_session refusal", text)
	}
}

func TestAnOpenCodeTerminalsHistoryLastReplyAndMessagesComeFromItsServer(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	checkout := w.Spawn(app, fakeagent.OpenCode, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.Kind = protocol.Ptr(protocol.SessionKindTerminal)
		m.InitialPrompt = protocol.Ptr("say the coupon field is in")
	})
	terminal := app.Terminal(checkout)
	app.AwaitTerminalScreen(terminal, "opencode follows the server")
	testworld.AwaitSession(app, checkout, func(s protocol.Session) bool { return s.Usage != nil && s.Usage.TotalTokens == 110 })

	read, err := cli.SessionTranscript(checkout, "")
	if err != nil {
		t.Fatal(err)
	}
	want := []string{"assistant: the coupon field is in", "user: say the coupon field is in"}
	if got := transcriptTexts(read.Events); !slices.Equal(got, want) || !read.AtEnd || !protocol.Deref(read.AtStart) || read.NextCursor == "" {
		t.Fatalf("the conversation's history = %q (at end %v, at start %v, cursor %q), want %q with a cursor", got, read.AtEnd, protocol.Deref(read.AtStart), read.NextCursor, want)
	}

	typeInto(app, terminal, "prompt fail\r")
	app.AwaitTerminalScreen(terminal, "opencode turn 1 failed")
	typeInto(app, terminal, "prompt say the tax table is fine\r")
	app.AwaitTerminalScreen(terminal, "opencode turn 2 succeeded")
	next, err := cli.SessionTranscript(checkout, read.NextCursor)
	if err != nil {
		t.Fatal(err)
	}
	want = []string{"user: fail", "error: provider.auth: Unauthorized", "user: say the tax table is fine", "assistant: the tax table is fine"}
	if got := transcriptTexts(next.Events); !slices.Equal(got, want) || !next.AtEnd {
		t.Fatalf("the history after its cursor = %q (at end %v), want only what came since, %q", got, next.AtEnd, want)
	}

	peek, err := cli.AgentPeek(checkout)
	if err != nil || protocol.Deref(peek.LastAssistantMessage) != "the tax table is fine" {
		t.Fatalf("peek at the session = %q, %v, want its last reply", protocol.Deref(peek.LastAssistantMessage), err)
	}
	window := messageWindowShowing(app, checkout, "the tax table is fine")
	if got, want := messageMarkdowns(window), []string{"the coupon field is in", "the tax table is fine"}; !slices.Equal(got, want) {
		t.Errorf("the message window shows %q, want the replies alone, without attn's launch instructions: %q", got, want)
	}
	keys := map[string]bool{}
	for _, m := range window.Messages {
		if m.Key == "" || keys[m.Key] {
			t.Fatalf("the message window's keys = %+v, want each message keyed once", window.Messages)
		}
		keys[m.Key] = true
	}

	typeInto(app, terminal, "prompt hold\r")
	app.AwaitTerminalScreen(terminal, "opencode turn 3 started")
	if peek, err := cli.AgentPeek(checkout); err != nil || protocol.Deref(peek.LastAssistantMessage) != "the tax table is fine" {
		t.Errorf("peek during a turn whose reply is still being written = %q, %v, want the last finished reply", protocol.Deref(peek.LastAssistantMessage), err)
	}
	mark := len(app.Log())
	typeInto(app, terminal, "release\r")
	testworld.AwaitSince(app, mark, protocol.EventSessionMessagesChanged, func(e protocol.SessionMessagesChangedMessage) bool { return string(e.SessionID) == checkout })
}

func TestAnOpenCodeTerminalThatClosesCompactingCompactsItsConversationOnceAndCloses(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	mark := len(app.Log())
	checkout := w.Spawn(app, fakeagent.OpenCode, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.Kind = protocol.Ptr(protocol.SessionKindTerminal)
	})
	terminal := app.Terminal(checkout)
	app.AwaitTerminalScreen(terminal, "opencode follows the server")
	typeInto(app, terminal, "prompt hold\r")
	app.AwaitTerminalScreen(terminal, "opencode turn 1 started")
	testworld.AwaitSessionSince(app, mark, checkout, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })

	closeCompacting(t, cli, checkout)
	if got := len(openCodeMessages(t, w, "compaction")); got != 0 {
		t.Fatalf("the conversation compacted %d times during the turn that asked for the close", got)
	}
	typeInto(app, terminal, "release\r")
	closed := awaitClosed(app, checkout)
	if protocol.Deref(closed.CloseReason) != compactReason || protocol.Deref(closed.ClosedBy) != checkout {
		t.Errorf("ledger entry = %+v, want it closed by itself for %q", closed, compactReason)
	}
	if got := len(openCodeMessages(t, w, "compaction")); got != 1 {
		t.Errorf("the conversation compacted %d times before the close, want once", got)
	}
}

func TestAClosedOpenCodeSessionsTranscriptAndLastReplyStayReadable(t *testing.T) {
	inProcess(t, needsDaemonHook)
	w := newWorld(t, fakeagent.OpenCode)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	checkout := w.Spawn(app, fakeagent.OpenCode, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.Kind = protocol.Ptr(protocol.SessionKindTerminal)
		m.InitialPrompt = protocol.Ptr("say the coupon field is in")
	})
	terminal := app.Terminal(checkout)
	app.AwaitTerminalScreen(terminal, "opencode follows the server")
	testworld.AwaitSession(app, checkout, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateIdle && s.Usage != nil && s.Usage.TotalTokens == 110
	})
	typeInto(app, terminal, "prompt say the tax table is fine\r")
	app.AwaitTerminalScreen(terminal, "opencode turn 1 succeeded")
	path, _ := onlyOpenCodeDBAt(t, w)

	closeSessions(t, app, checkout)
	awaitClosed(app, checkout)
	fakeagent.AwaitOpenCodeServerGone(t, path)

	read, err := cli.SessionTranscript(checkout, "")
	if err != nil {
		t.Fatalf("closed OpenCode session transcript failed: %v", err)
	}
	want := []string{
		"assistant: the tax table is fine",
		"user: say the tax table is fine",
		"assistant: the coupon field is in",
		"user: say the coupon field is in",
	}
	if got := transcriptTexts(read.Events); !slices.Equal(got, want) || !read.AtEnd || !protocol.Deref(read.AtStart) {
		t.Fatalf("closed OpenCode transcript = %q (atEnd=%v, atStart=%v), want %q", got, read.AtEnd, protocol.Deref(read.AtStart), want)
	}

	reply, err := w.daemon.MonitorLastAssistant(context.Background(), protocol.SessionID(checkout))
	if err != nil {
		t.Fatalf("closed OpenCode session LastReply failed: %v", err)
	}
	if reply != "the tax table is fine" {
		t.Fatalf("closed OpenCode LastReply = %q, want %q", reply, "the tax table is fine")
	}
	fakeagent.AwaitOpenCodeServerGone(t, path)
}

func TestAnOpenCodeSessionReturnsToWorkingAfterApprovalWhileTheTurnContinues(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app := w.App()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	checkout := spawnOpenCode(w, app, w.Path("shop"))
	terminal := app.Terminal(checkout)
	app.AwaitTerminalScreen(terminal, "opencode follows the server")

	mark := len(app.Log())
	typeInto(app, terminal, "prompt ask npm publish\r")
	app.AwaitTerminalScreen(terminal, "opencode asks npm publish")
	testworld.AwaitSessionSince(app, mark, checkout, func(s protocol.Session) bool {
		return s.State == protocol.SessionStatePendingApproval
	})

	callOpenCodeServer(t, w, http.MethodPost, "/api/session/"+openCodeRoot(t, w).ID+"/prompt", `{"id":"msg_hold_after_approve","text":"hold","resume":true}`)

	mark = len(app.Log())
	typeInto(app, terminal, "approve\r")
	testworld.AwaitSessionSince(app, mark, checkout, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateWorking
	})

	mark = len(app.Log())
	typeInto(app, terminal, "release\r")
	app.AwaitTerminalScreen(terminal, "opencode turn 1 succeeded")
	testworld.AwaitSessionSince(app, mark, checkout, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateIdle
	})
}
