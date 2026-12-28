package daemon_test

import (
	"fmt"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAnOpenCodeTerminalIsTaughtAsksAndItsAnsweredAskArrivesThroughItsServer(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	setSetting(t, app, "asks_enabled", "true")
	asker := w.Spawn(app, fakeagent.OpenCode, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.Kind = protocol.Ptr(protocol.SessionKindTerminal)
		m.InitialPrompt = protocol.Ptr("say asking about the store")
	})
	terminal := app.Terminal(asker)
	app.AwaitTerminalScreen(terminal, "opencode follows the server")
	testworld.AwaitSession(app, asker, func(s protocol.Session) bool {
		return s.Label == "fake title: say asking about the store" && s.State == protocol.SessionStateIdle
	})
	taught := false
	for _, m := range openCodeMessages(t, w, "synthetic") {
		taught = taught || (strings.Contains(m.Text, "attn_record") && strings.Contains(m.Text, askGuidanceLead))
	}
	if !taught {
		t.Fatalf("the OpenCode conversation was not given attn's launch instructions with asks: %+v", openCodeRoot(t, w).Messages)
	}

	asked, err := cli.AskOpen(protocol.SessionID(asker), "", cacheAsk, "", w.Path("shop"))
	if err != nil {
		t.Fatalf("ask: %v", err)
	}
	shown := testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool { return len(m.Asks) == 1 })
	if shown.Asks[0].ID != asked.ID || string(shown.Asks[0].SessionID) != asker {
		t.Fatalf("the app shows %+v, want %s from %s", shown.Asks[0], asked.ID, asker)
	}

	mark := len(app.Log())
	requestID := uuid.NewString()
	answered := testworld.Request(app, protocol.AskAnswerMessage{
		Cmd: protocol.CmdAskAnswer, RequestID: requestID, AskID: asked.ID,
		Answers: []protocol.AskAnswer{{Key: "q1", Picked: []string{"Postgres"}}},
		Note:    protocol.Ptr("Keep it boring."),
	}, protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool { return r.RequestID == requestID })
	if !answered.Success {
		t.Fatalf("answering failed: %s", protocol.Deref(answered.Error))
	}
	app.AwaitTerminalScreen(terminal, "opencode turn 1 succeeded")
	testworld.AwaitSessionSince(app, mark, asker, func(s protocol.Session) bool {
		return s.TurnOwed == nil && protocol.Deref(s.TurnByAgent)
	})
	delivered := slices.ContainsFunc(openCodeRoot(t, w).Messages, func(m fakeagent.OpenCodeMessage) bool {
		return m.Type != "assistant" && strings.Contains(m.Text, "Postgres") && strings.Contains(m.Text, "Keep it boring.")
	})
	if !delivered {
		t.Fatalf("the answer never reached the OpenCode conversation: %+v", openCodeRoot(t, w).Messages)
	}
	if listed, err := cli.AskList(protocol.SessionID(asker)); err != nil || len(listed.Asks) != 0 {
		t.Fatalf("after the answer the agent lists %+v (%v), want no open ask", listed, err)
	}
}

func TestAnOpenCodeConversationIsOpenInATerminalOrAChatButNotBoth(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode, fakeagent.OpenCode)
	app := w.App()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	chat := acpChat(t, w, app, fakeagent.OpenCode, "hello")
	idleRows(t, app, chat, 0)
	conversation := w.AwaitACPRead(acpNew).Session

	refused, _, _ := w.RequestSpawn(app, fakeagent.OpenCode, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.Kind = protocol.Ptr(protocol.SessionKindTerminal)
		m.ResumeSessionID = protocol.Ptr(conversation)
	})
	if reason := protocol.Deref(refused.Error); refused.Success || !strings.Contains(reason, conversation) || !strings.Contains(reason, chat) {
		t.Fatalf("resuming the chat's OpenCode conversation in a terminal answered %+v, want a refusal that names the conversation and the chat", refused)
	}

	terminal := spawnOpenCode(w, app, w.Path("shop"))
	app.AwaitTerminalScreen(app.Terminal(terminal), "opencode follows the server")
	held := openCodeRoot(t, w).ID
	refusedChat := refuseSpawnLikeTheApp(w, app, fakeagent.OpenCode, w.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) {
		m.ResumeSessionID = protocol.Ptr(held)
	})
	if reason := protocol.Deref(refusedChat.Error); !strings.Contains(reason, held) || !strings.Contains(reason, terminal) {
		t.Fatalf("opening the terminal's OpenCode conversation in a chat was refused with %q, want a reason that names the conversation and the terminal", reason)
	}
}

func TestClosingTheLastOpenCodeTerminalFilesItInTheLedgerAndReleasesItsServer(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app := w.App()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	checkout := w.Spawn(app, fakeagent.OpenCode, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.Kind = protocol.Ptr(protocol.SessionKindTerminal)
		m.InitialPrompt = protocol.Ptr("say the coupon field is in")
	})
	app.AwaitTerminalScreen(app.Terminal(checkout), "opencode follows the server")
	testworld.AwaitSession(app, checkout, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateIdle && s.Usage != nil && s.Usage.TotalTokens == 110
	})

	boots := len(onlyOpenCodeDB(t, w).Boots)
	closeSessions(t, app, checkout)
	closed := awaitClosed(app, checkout)
	if closed.Usage == nil || closed.Usage.TotalTokens != 110 || closed.Kind != protocol.SessionKindTerminal {
		t.Fatalf("the Ledger files %+v, want the terminal with the server's usage", closed)
	}

	next := spawnOpenCode(w, app, w.Path("shop"))
	app.AwaitTerminalScreen(app.Terminal(next), fmt.Sprintf("opencode attached to server boot %d", boots+1))
}

func TestAnOpenCodeApprovalReachesThePhoneAndThePhoneAnswersItInTheTerminal(t *testing.T) {
	t.Run("push", func(t *testing.T) {
		w, app, _, phone := phonePushWorldRunning(t, false, false, pairHybrid, fakeagent.OpenCode)
		setSetting(t, app, "opencode_terminal_enabled", "true")
		session := spawnOpenCode(w, app, w.Path("shop"))
		terminal := app.Terminal(session)
		app.AwaitTerminalScreen(terminal, "opencode follows the server")
		typeInto(app, terminal, "prompt ask npm publish\r")
		app.AwaitTerminalScreen(terminal, "opencode asks npm publish")
		phone.expect("needs_approval", "")
	})
	t.Run("answer", func(t *testing.T) {
		w := newWorld(t, fakeagent.OpenCode)
		app := w.App()
		setSetting(t, app, "opencode_terminal_enabled", "true")
		setSetting(t, app, "phone_access_enabled", "true")
		session := spawnOpenCode(w, app, w.Path("shop"))
		terminal := app.Terminal(session)
		app.AwaitTerminalScreen(terminal, "opencode follows the server")
		mark := len(app.Log())
		typeInto(app, terminal, "prompt ask npm publish\r")
		testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })

		phone, _ := welcomedPhone(t, w, app.SelectedProfile())
		watching := phone.attach(terminal, 100, 30, phoneCredit)
		watching.keepUp = true
		watching.awaitShown("opencode asks npm publish")
		mark = len(app.Log())
		watching.typeLine("approve")
		watching.awaitShown("opencode turn 1 succeeded")
		testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	})
}

func TestASubagentsApprovalHoldsTheOpenCodeSessionThatShowsItsRoot(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app := w.App()
	setSetting(t, app, "opencode_terminal_enabled", "true")
	session := spawnOpenCode(w, app, w.Path("shop"))
	terminal := app.Terminal(session)
	app.AwaitTerminalScreen(terminal, "opencode follows the server")
	mark := len(app.Log())
	typeInto(app, terminal, "prompt child ask npm publish\r")
	app.AwaitTerminalScreen(terminal, "opencode asks npm publish")
	testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
	mark = len(app.Log())
	typeInto(app, terminal, "approve\r")
	app.AwaitTerminalScreen(terminal, "opencode turn 1 succeeded")
	testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
}
