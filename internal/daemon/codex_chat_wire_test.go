package daemon_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestATerminalCodexRefusesToOpenTheConversationACodexChatHolds(t *testing.T) {
	w := newWorld(t, fakeagent.Codex, fakeagent.CodexChat)
	app := w.App()
	chat := acpChat(t, w, app, fakeagent.CodexChat, "")
	testworld.AwaitSession(app, chat, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	thread := w.AwaitACPRead("session/new").Session

	resume := func(what string) {
		t.Helper()
		refused, _, _ := w.RequestSpawn(app, fakeagent.Codex, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
			m.ResumeSessionID = protocol.Ptr(thread)
		})
		if reason := protocol.Deref(refused.Error); refused.Success || !strings.Contains(reason, thread) || !strings.Contains(reason, chat) {
			t.Fatalf("%s, resuming the chat's Codex thread in a terminal was refused with %q, want a reason that names the thread and the chat that holds it", what, reason)
		}
	}
	resume("with chats on")
	setSetting(t, app, "chat_agents_enabled", "false")
	resume("with chats turned off while the chat's agent still runs")
}

func TestACodexChatRefusesToOpenTheConversationATerminalCodexHolds(t *testing.T) {
	w := newWorld(t, fakeagent.Codex, fakeagent.CodexChat)
	app := w.App()
	terminal, codex, _ := sharedCodexWaiting(t, w, app)
	setSetting(t, app, "chat_agents_enabled", "true")

	refused := refuseSpawnLikeTheApp(w, app, fakeagent.CodexChat, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.ResumeSessionID = protocol.Ptr(codex.ConversationID)
	})
	if reason := protocol.Deref(refused.Error); !strings.Contains(reason, codex.ConversationID) || !strings.Contains(reason, terminal) {
		t.Fatalf("opening the terminal's Codex thread in a chat was refused with %q, want a reason that names the thread and the session that holds it", reason)
	}
}
