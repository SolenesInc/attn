package daemon_test

import (
	"encoding/json"
	"os"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func delegatedSession(t *testing.T, w *world, source string, args map[string]any) protocol.Session {
	t.Helper()
	cwd := w.Path("api")
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	args["cwd"], args["brief"] = cwd, "# Discount field\n\nImplement the discount field"
	var result struct {
		SessionID protocol.SessionID `json:"session_id"`
	}
	if err := w.Client().RunCommand("delegate", protocol.SessionID(source), args, &result); err != nil {
		t.Fatalf("attn delegate %v: %v", args, err)
	}
	return queriedSession(t, w.Client(), string(result.SessionID))
}

func TestAttnDelegateWithChatStartsTheNamedHarnessInAChat(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	registerSessions(t, w, w.Client(), "lead")

	delegate := delegatedSession(t, w, "lead", map[string]any{"agent": "claude", "chat": true, "model": "default"})
	if delegate.Agent != "claude" || delegate.Kind != protocol.SessionKindChat || app.Pane(string(delegate.ID)).Kind != protocol.LayoutPaneKindChat {
		t.Fatalf("attn delegate --agent claude --chat started %s in a %s session, want claude in a chat", delegate.Agent, delegate.Kind)
	}
	w.HeadlessTask().Answer("on it")
}

func TestAttnDelegateToAClaudeChatTakesOnlyAModelItsClaudeOffers(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	setSetting(t, w.App(), "chat_agents_enabled", "true")
	registerSessions(t, w, w.Client(), "lead")
	if err := os.MkdirAll(w.Path("api"), 0o755); err != nil {
		t.Fatal(err)
	}
	var refused struct {
		State string `json:"state"`
		Error string `json:"error"`
	}
	if err := w.Client().RunCommand("delegate", "lead", map[string]any{"cwd": w.Path("api"), "brief": "# Discount field", "agent": "claude", "chat": true, "model": "claude-nope"}, &refused); err != nil {
		t.Fatal(err)
	}
	if refused.State != "failed" || !strings.Contains(refused.Error, "claude-nope") || !strings.Contains(refused.Error, "claude-sonnet-fake") {
		t.Fatalf("attn delegate --agent claude --chat --model claude-nope answered %+v, want a failure that names the model and the ones Claude Code offers", refused)
	}

	delegatedSession(t, w, "lead", map[string]any{"agent": "claude", "chat": true, "model": "claude-sonnet-fake"})
	task := w.HeadlessTask()
	if task.Model != "claude-sonnet-fake" {
		t.Fatalf("the delegated chat's first turn ran on %q, want claude-sonnet-fake", task.Model)
	}
	task.Answer("on it")
}

func TestADelegationFromAChatThatNamesNoHarnessStartsAChatOnTheCallersHarness(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	caller := acpChat(t, w, app, fakeagent.Codex, "")
	testworld.AwaitSession(app, caller, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	delegate := delegatedSession(t, w, caller, map[string]any{"model": "default"})
	if delegate.Agent != "codex" || delegate.Kind != protocol.SessionKindChat {
		t.Fatalf("a delegation from a Codex chat started %s in a %s session, want codex in a chat", delegate.Agent, delegate.Kind)
	}
}

func TestTheRetiredChatHarnessIdsStartNothing(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	registerSessions(t, w, w.Client(), "lead")
	for _, retired := range []string{string(fakeagent.Claude) + "-chat", string(fakeagent.Codex) + "-chat"} {
		refused := refuseSpawnLikeTheApp(w, app, fakeagent.Harness(retired), w.Path("shop"), inChat)
		if !strings.Contains(protocol.Deref(refused.Error), retired) {
			t.Errorf("spawning %s was refused with %q, want a reason that names it", retired, protocol.Deref(refused.Error))
		}
		var result struct{}
		if err := w.Client().RunCommand("delegate", "lead", map[string]any{"cwd": w.Path("shop"), "brief": "# Discount field", "agent": retired, "chat": true}, &result); err == nil {
			t.Errorf("attn delegate --agent %s --chat was accepted, want it refused", retired)
		}
	}
}

func TestAClaudeConversationIsOpenInOneKindOfSessionAtATime(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	chat := acpChat(t, w, app, fakeagent.Claude, "hello")
	first := w.HeadlessTask()
	first.Answer("hi")
	idleRows(t, app, chat, 0)
	held := first.Session
	refused, _, _ := w.RequestSpawn(app, fakeagent.Claude, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.ResumeSessionID = protocol.Ptr(held)
	})
	if reason := protocol.Deref(refused.Error); refused.Success || !strings.Contains(reason, held) || !strings.Contains(reason, chat) {
		t.Fatalf("resuming the chat's Claude conversation in a terminal answered %q, want a refusal that names the conversation and the chat", reason)
	}

	terminal := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	run := w.Launched(terminal)
	app.TypeLine(terminal, "price the cart")
	run.Prompted()
	run.Reply("Priced. <!-- attn:state=idle -->")
	conversation := run.ConversationID
	if conversation == "" {
		t.Fatal("the terminal's Claude named no conversation")
	}
	refused = refuseSpawnLikeTheApp(w, app, fakeagent.Claude, w.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) {
		m.ResumeSessionID = protocol.Ptr(conversation)
	})
	if reason := protocol.Deref(refused.Error); !strings.Contains(reason, conversation) || !strings.Contains(reason, terminal) {
		t.Fatalf("opening the terminal's Claude conversation in a chat answered %q, want a refusal that names the conversation and the terminal session", reason)
	}

}

func TestNamingARolesOwnHarnessAgainKeepsItsPinnedModel(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	pinned := protocol.DelegationSelection{Harness: "codex", Model: "gpt-6.1-sol", Effort: "low"}
	saved := addAttnDelegationRoles(app, protocol.DelegationPreferences{
		Enabled: true, WorkflowSkillEnabled: true,
		Roles: []protocol.DelegationRole{{ID: "build", Name: "Builder", Enabled: true, DefaultChoiceID: "default",
			Choices: []protocol.DelegationChoice{{ID: "default", Name: "Everyday", Selection: pinned}}}},
		Fallback: protocol.DelegationFallback{Selection: protocol.DelegationSelection{Harness: "codex"}},
	})
	if !saved.Success {
		t.Fatalf("saving the role: %s", protocol.Deref(saved.Error))
	}

	var changed json.RawMessage
	if err := cli.RunCommand("delegate roles set", "", map[string]any{"target": "build", "agent": "codex", "effort": "high", "message": "more effort"}, &changed); err != nil {
		t.Fatalf("attn delegate roles set build --agent codex --effort high: %v", err)
	}
	offered, err := offeredRoles(cli)
	if err != nil {
		t.Fatal(err)
	}
	if got := offered.Roles[0].Choices[0].Selection; got.Harness != "codex" || got.Model != "gpt-6.1-sol" || got.Effort != "high" {
		t.Fatalf("after --agent codex --effort high the role runs %+v, want codex on gpt-6.1-sol at high", got)
	}
}
