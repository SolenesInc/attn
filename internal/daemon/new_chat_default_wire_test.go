package daemon_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// newChat starts a chat the way the launcher's Chat entry does, naming no harness, and answers the session, the
// harness it runs and the rows of its first turn.
func newChat(t *testing.T, w *world, app *testworld.Peer, folder string) (session, agent, rows string) {
	t.Helper()
	session = w.Spawn(app, "", w.Path(folder), inChat, func(m *protocol.SpawnSessionMessage) { m.InitialPrompt = protocol.Ptr("model") })
	rows = strings.Join(rowTexts(idleRows(t, app, session, 0)), " | ")
	agent = string(testworld.AwaitSession(app, session, func(protocol.Session) bool { return true }).Agent)
	return session, agent, rows
}

func homeSettings(app *testworld.Peer) protocol.RecordString {
	mark := len(app.Log())
	app.Send(protocol.GetSettingsMessage{Cmd: protocol.CmdGetSettings})
	settings := testworld.AwaitSince(app, mark, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool { return m.ChangedKey == nil })
	return settings.Settings
}

func TestANewChatOpensOnTheNewChatDefaultAndAPickInsideAChatChangesThatChatAlone(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	if harness := homeSettings(app)["new_chat_harness"]; harness != "claude" {
		t.Fatalf("with no new_chat_harness set the settings name %q as the harness new chats open on, want claude", harness)
	}

	if _, agent, rows := newChat(t, w, app, "out-of-the-box"); agent != "claude" || rows != "user: model | assistant: on default at default" {
		t.Fatalf("a new chat with no default set runs %s with rows %q, want Claude Code on its own default model", agent, rows)
	}

	setSetting(t, app, "new_chat_model", "claude-sonnet-fake")
	setSetting(t, app, "new_chat_effort", "high")
	chat, agent, rows := newChat(t, w, app, "on-haiku")
	if agent != "claude" || rows != "user: model | assistant: on claude-sonnet-fake at high" {
		t.Fatalf("a new chat runs %s with rows %q, want its first turn on new_chat_model at new_chat_effort", agent, rows)
	}

	requireTalked(t, "pick opus at low", pickModel(t, app, chat, "model-1", "claude-opus-fake", "low"))
	settings := homeSettings(app)
	if settings["new_chat_model"] != "claude-sonnet-fake" || settings["new_chat_effort"] != "high" {
		t.Fatalf("after a pick inside a chat the new chat default is %q at %q, want haiku at high", settings["new_chat_model"], settings["new_chat_effort"])
	}
	for key := range settings {
		if strings.HasPrefix(key, "chat_model_") || strings.HasPrefix(key, "chat_effort_") {
			t.Fatalf("a pick inside a chat wrote %s = %q", key, settings[key])
		}
	}
	if _, agent, rows := newChat(t, w, app, "after-the-pick"); agent != "claude" || rows != "user: model | assistant: on claude-sonnet-fake at high" {
		t.Fatalf("the next new chat runs %s with rows %q, want the default, not the pick made inside the last chat", agent, rows)
	}

	setSetting(t, app, "new_chat_harness", "codex")
	setSetting(t, app, "new_chat_model", "")
	setSetting(t, app, "new_chat_effort", "")
	if _, agent, rows := newChat(t, w, app, "on-codex"); agent != "codex" || rows != "user: model | assistant: on gpt-6.2-sol at low" {
		t.Fatalf("a new chat after the default moved to Codex runs %s with rows %q, want Codex on its own default", agent, rows)
	}

	setSetting(t, app, "new_chat_harness", "claude")
	setSetting(t, app, "new_chat_model", "claude-opus-fake")
	setSetting(t, app, "new_chat_effort", "low")
	if _, agent, rows := newChat(t, w, app, "on-opus"); agent != "claude" || rows != "user: model | assistant: on claude-opus-fake at low" {
		t.Fatalf("a new chat after the default changed runs %s with rows %q, want Claude Code on opus at low", agent, rows)
	}
}

func TestNewChatHarnessTakesOnlyAHarnessThatRunsInAChat(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	if refused := trySetSetting(app, "new_chat_harness", "nonesuch"); protocol.Deref(refused.Success) {
		t.Fatalf("new_chat_harness took an unknown harness")
	}
	setSetting(t, app, "new_chat_harness", "claude")
	setSetting(t, app, "new_chat_harness", "")
}
