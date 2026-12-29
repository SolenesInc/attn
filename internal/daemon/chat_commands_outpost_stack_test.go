package daemon_test

import (
	"slices"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestChatSlashCommandsWorkOnOutpostAndPhone(t *testing.T) {
	t.Run("outpost", func(t *testing.T) {
		home := testworld.NewStack(t)
		outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
		var outpostTurns atomic.Int32
		outpost.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
			outpostTurns.Add(1)
			task.Answer("done: " + task.Prompt)
		})
		pair := testworld.PrepareOutpostPair(t, home, outpost)
		pair.Start()
		app := pair.App
		awaitOutpostInSync(app, pair.Host)
		there := outpost.App()
		setSetting(t, app, "chat_agents_enabled", "true")
		testworld.Await(there, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
			return m.Settings["chat_agents_enabled"] == "true"
		})
		session := home.Spawn(app, fakeagent.Claude, outpost.Path("shop"), func(m *protocol.SpawnSessionMessage) {
			inChat(m)
			m.Host = protocol.Ptr(pair.Host)
			m.Model = protocol.Ptr("claude-opus-fake")
		})
		testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
		screen := watchChat(t, app, session, "outpost-cmds", nil)
		initial := screen.awaitState(func(st protocol.ChatState) bool { return len(st.Commands) >= 3 })
		wantPrefix := []string{"compact:", "effort:[low|medium|high|max]", "model:[id]"}
		if got := slashCommandTags(initial.Commands); len(got) < len(wantPrefix) || !slices.Equal(got[:len(wantPrefix)], wantPrefix) {
			t.Fatalf("outpost initial commands = %v, want prefix %v", got, wantPrefix)
		}

		refused := func(req, text string) string {
			t.Helper()
			r := talkToChat(app, req, protocol.ChatSendMessage{
				Cmd:       protocol.CmdChatSend,
				RequestID: req,
				SessionID: protocol.SessionID(session),
				Text:      text,
			})
			if r.Success {
				t.Fatalf("%q on outpost succeeded, want refusal", text)
			}
			if r.Failure == nil {
				t.Fatalf("%q on outpost refused without failure", text)
			}
			if r.Failure.Details != nil && *r.Failure.Details != "" {
				return *r.Failure.Details
			}
			return r.Failure.Text
		}

		if msg := refused("bare-effort", "/effort"); !strings.Contains(msg, "Current effort: default") || !strings.Contains(msg, "low, medium, high, max") {
			t.Fatalf("outpost bare /effort = %q", msg)
		}
		if msg := refused("bare-model", "/model"); !strings.Contains(msg, "claude-opus-fake") || !strings.Contains(msg, "Use /model <id>.") {
			t.Fatalf("outpost bare /model = %q", msg)
		}

		sendToChat(t, app, session, "effort-high", "/effort HIGH")
		screen.awaitState(func(st protocol.ChatState) bool {
			return st.Model != nil && protocol.Deref(st.Model.Effort) == "high"
		})
		if msg := refused("bad-effort", "/effort bogus"); !strings.Contains(msg, "low, medium, high, max") {
			t.Fatalf("outpost invalid /effort = %q", msg)
		}

		sendToChat(t, app, session, "model-sonnet", "/model claude-sonnet-fake")
		onSonnet := screen.awaitState(func(st protocol.ChatState) bool {
			return st.Model != nil && protocol.Deref(st.Model.Model) == "claude-sonnet-fake"
		})
		if got := protocol.Deref(onSonnet.Model.Effort); got != "high" {
			t.Fatalf("outpost effort after /model claude-sonnet-fake = %q, want high", got)
		}

		sendToChat(t, app, session, "model-opus", "/model claude-opus-fake")
		screen.awaitState(func(st protocol.ChatState) bool {
			return st.Model != nil && protocol.Deref(st.Model.Model) == "claude-opus-fake"
		})
		sendToChat(t, app, session, "effort-max", "/effort max")
		screen.awaitState(func(st protocol.ChatState) bool {
			return st.Model != nil && protocol.Deref(st.Model.Effort) == "max"
		})
		if got := outpostTurns.Load(); got != 0 {
			t.Fatalf("outpost ran %d LLM turns for slash commands, want 0", got)
		}
		turnRows(t, app, session, sendToChat(t, app, session, "turn-1", "hello"))

		sendToChat(t, app, session, "model-sonnet-2", "/model claude-sonnet-fake")
		cleared := screen.awaitState(func(st protocol.ChatState) bool {
			return st.Model != nil && protocol.Deref(st.Model.Model) == "claude-sonnet-fake"
		})
		if got := protocol.Deref(cleared.Model.Effort); got != "" {
			t.Fatalf("outpost effort after switching from opus@max to sonnet = %q, want empty", got)
		}

		sendToChat(t, app, session, "model-haiku", "/model claude-haiku-fake")
		onHaiku := screen.awaitState(func(st protocol.ChatState) bool {
			return st.Model != nil && protocol.Deref(st.Model.Model) == "claude-haiku-fake"
		})
		if slices.ContainsFunc(onHaiku.Commands, func(c protocol.ChatSlashCommand) bool { return c.Name == "effort" }) {
			t.Fatalf("outpost haiku commands = %+v, want effort omitted", onHaiku.Commands)
		}
		if msg := refused("haiku-effort", "/effort low"); !strings.Contains(msg, "does not support reasoning effort") {
			t.Fatalf("outpost haiku /effort = %q", msg)
		}
		if got := outpostTurns.Load(); got != 1 {
			t.Fatalf("outpost ran %d LLM turns total, want 1", got)
		}
	})

	t.Run("phone", func(t *testing.T) {
		w, app := phoneWorld(t, fakeagent.Claude)
		setSetting(t, app, "chat_agents_enabled", "true")
		session := w.Spawn(app, fakeagent.Claude, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
			inChat(m)
			m.Model = protocol.Ptr("claude-opus-fake")
		})
		testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
		screen := watchChat(t, app, session, "phone-cmds", nil)
		screen.awaitState(func(st protocol.ChatState) bool { return len(st.Commands) > 0 })

		phone, _ := welcomedPhone(t, w, app.SelectedProfile())

		bareEffort := phone.submitToChat(session, "p-bare-effort", "/effort")
		if bareEffort.Delivered || !strings.Contains(protocol.Deref(bareEffort.Message), "Current effort: default") || !strings.Contains(protocol.Deref(bareEffort.Message), "Use /effort <level>") {
			t.Fatalf("phone bare /effort = %+v, want usage message", bareEffort)
		}
		bareModel := phone.submitToChat(session, "p-bare-model", "/model")
		if bareModel.Delivered || !strings.Contains(protocol.Deref(bareModel.Message), "claude-opus-fake") || !strings.Contains(protocol.Deref(bareModel.Message), "Use /model <id>.") {
			t.Fatalf("phone bare /model = %+v, want usage message", bareModel)
		}

		requireSubmitted(t, "/effort HIGH", phone.submitToChat(session, "p-effort", "/effort HIGH"))
		screen.awaitState(func(st protocol.ChatState) bool {
			return st.Model != nil && protocol.Deref(st.Model.Effort) == "high"
		})
		requireSubmitted(t, "/model claude-sonnet-fake", phone.submitToChat(session, "p-model", "/model claude-sonnet-fake"))
		switched := screen.awaitState(func(st protocol.ChatState) bool {
			return st.Model != nil && protocol.Deref(st.Model.Model) == "claude-sonnet-fake"
		})
		if got := protocol.Deref(switched.Model.Effort); got != "high" {
			t.Fatalf("phone effort after /model claude-sonnet-fake = %q, want high", got)
		}
	})
}

func slashCommandTags(cmds []protocol.ChatSlashCommand) []string {
	tags := make([]string, 0, len(cmds))
	for _, c := range cmds {
		tags = append(tags, c.Name+":"+protocol.Deref(c.Hint))
	}
	return tags
}
