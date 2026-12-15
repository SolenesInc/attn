package daemon_test

import (
	"encoding/json"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"testing"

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
	typeInto(app, terminal, "prompt ask rm -rf build\r")
	approval := testworld.AwaitSessionSince(app, mark, checkout, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
	if reason := protocol.Deref(approval.StateReason); reason != "approval_open" {
		t.Errorf("the pending approval's reason = %q, want approval_open", reason)
	}
	typeInto(app, terminal, "approve\r")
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

	mark = len(app.Log())
	typeInto(app, terminal, "prompt fail\r")
	failed := testworld.AwaitSessionSince(app, mark, checkout, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
	if reason := protocol.Deref(failed.StateReason); reason != "stop_failed" {
		t.Errorf("after a turn the provider refused, the session's reason = %q, want stop_failed", reason)
	}

	server := onlyOpenCodeDB(t, w).Boots[0]
	mark = len(app.Log())
	typeInto(app, terminal, "prompt ask deploy to production\r")
	app.AwaitTerminalScreen(terminal, "opencode asks deploy to production")
	testworld.AwaitSessionSince(app, mark, checkout, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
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
	mark = len(app.Log())
	app.AwaitTerminalScreen(terminal, "opencode turn 2 succeeded")
	settled := testworld.AwaitSessionSince(app, 0, checkout, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateIdle && s.Usage != nil && s.Usage.TotalTokens == 220
	})
	if cost := protocol.Deref(settled.Usage.CostUsd); cost < 0.0199 || cost > 0.0201 {
		t.Errorf("after attn returned, the session's cost = %v, want the server's $0.02 counted once", cost)
	}
}
