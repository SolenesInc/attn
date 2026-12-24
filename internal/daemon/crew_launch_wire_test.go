package daemon_test

import (
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestCrewReachesSharedCodexWithoutHarnessMemory(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Codex)
	cli, app := w.Client(), w.App()
	setCrew(t, cli, "keel", protocol.CrewSetMessage{Agent: protocol.Ptr("codex")})
	day := startCrew(t, cli, "keel", "")
	t.Cleanup(func() {
		if t.Failed() {
			if peek, err := cli.AgentPeek(string(day.SessionID)); err == nil && peek.Screen != nil {
				t.Log(peek.Screen.Text)
			}
		}
	})
	run := w.Launched(string(day.SessionID))
	if got, want := run.Prompted(), prompts.RenderText("crew", "new-session", nil); got != want {
		t.Fatalf("wake prompt = %q, want %q", got, want)
	}
	testworld.AwaitSession(app, string(day.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	config := w.CodexServer().MemoryConfig(run.ConversationID)
	if config["features.memories"] != false || config["memories.generate_memories"] != false {
		t.Fatalf("shared Codex memory config = %v", config)
	}
	if instructions := w.CodexServer().Instructions(run.ConversationID); !strings.Contains(instructions, "## How you work") {
		t.Fatalf("shared Codex missed the crew priming: %s", instructions)
	}
}

func TestCrewDisablesClaudeMemoryAtLaunch(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	woken := startCrew(t, cli, "trellis", "")
	run := w.Launched(string(woken.SessionID))
	if got, want := run.Prompted(), prompts.RenderText("crew", "new-session", nil); got != want {
		t.Fatalf("wake prompt = %q, want %q", got, want)
	}
	if !strings.Contains(strings.Join(run.Argv, "\n"), "## How you work") {
		t.Fatalf("Claude missed the operating model")
	}
	if !slices.Contains(run.Env, "CLAUDE_CODE_DISABLE_AUTO_MEMORY=1") {
		t.Fatalf("Claude launched with memory on: %q", run.Env)
	}
	agent := w.Spawn(app, fakeagent.Claude, w.Path("work"))
	if slices.Contains(w.Launched(agent).Env, "CLAUDE_CODE_DISABLE_AUTO_MEMORY=1") {
		t.Fatal("an ordinary agent launched with memory off")
	}
}

func TestCrewStartWithChatAloneStartsAChatOnTheMembersHarness(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "chat_agents_enabled", "true")
	setCrew(t, cli, "keel", protocol.CrewSetMessage{Agent: protocol.Ptr(string(fakeagent.Claude))})
	var started protocol.CrewStartResult
	if err := cli.RunCommand("crew start", "", map[string]any{"member": "keel", "chat": true}, &started); err != nil {
		t.Fatalf("attn crew start keel --chat: %v", err)
	}
	w.HeadlessTask().Answer("awake")
	if session := sessionOfDelegate(t, w, string(started.SessionID)); session.Agent != string(fakeagent.Claude) || session.Kind != protocol.SessionKindChat {
		t.Fatalf("attn crew start keel --chat started %s in a %s, want a chat on claude", session.Agent, session.Kind)
	}
}

func TestACrewStartThatAsksForNoFocusLeavesTheWindowWhereItIs(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	app := w.App()
	setCrew(t, w.Client(), "keel", protocol.CrewSetMessage{Agent: protocol.Ptr(string(fakeagent.Claude))})
	profileID := app.SelectedProfile()
	injectAgent(t, w, "reading")
	reading, pane := viewProfile(t, w, profileID).paneOf(t, "reading")
	shownIn(t, requestShowSession(app, "reading"), reading.ID, pane)
	start := func(noFocus *bool) protocol.CrewStartResultMessage {
		id := uuid.NewString()
		started := testworld.Request(app, protocol.CrewStartMessage{Cmd: protocol.CmdCrewStart, RequestID: protocol.Ptr(id), Member: "keel", NoFocus: noFocus}, protocol.EventCrewStartResult, func(m protocol.CrewStartResultMessage) bool { return m.RequestID == id })
		if !started.Success {
			t.Fatalf("starting keel failed: %s", protocol.Deref(started.Error))
		}
		return started
	}
	for _, already := range []bool{false, true} {
		started := start(protocol.Ptr(true))
		if protocol.Deref(started.AlreadyInSession) != already {
			t.Fatalf("starting keel = %+v, want already in session %v", started, already)
		}
		if view := viewProfile(t, w, profileID); view.profile.CurrentDesktopID != reading.ID || view.desktops[reading.ID].ActivePaneID != pane {
			t.Fatalf("starting keel with no focus (already in session: %v) moved the window from %s to %s", already, reading.ID, view.profile.CurrentDesktopID)
		}
	}
	started := start(nil)
	keel, _ := viewProfile(t, w, profileID).paneOf(t, string(*started.SessionID))
	if current := viewProfile(t, w, profileID).profile.CurrentDesktopID; current != keel.ID || current == reading.ID {
		t.Fatalf("starting keel left the window on %s, want keel's desktop %s", current, keel.ID)
	}
}

func TestACrewMemberRunsOneChatWithTheOperatingModelAsItsInstructions(t *testing.T) {
	w := newCrewWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "chat_agents_enabled", "true")
	setCrew(t, cli, "keel", protocol.CrewSetMessage{Agent: protocol.Ptr(string(fakeagent.Claude)), Kind: protocol.Ptr(protocol.SessionKindChat)})
	day := string(startCrew(t, cli, "keel", "").SessionID)
	wake := w.HeadlessTask()
	if !strings.Contains(wake.Instructions, "## How you work") {
		t.Fatalf("the chat member's claude started without the crew priming as its instructions: %q", wake.Instructions)
	}
	if got, want := wake.Prompt, prompts.RenderText("crew", "new-session", nil); got != want {
		t.Fatalf("wake prompt = %q, want %q", got, want)
	}
	defer wake.Answer("awake")
	if again := startCrew(t, cli, "keel", ""); !again.AlreadyInSession || string(again.SessionID) != day {
		t.Fatalf("starting keel while its chat runs = %+v, want it already in session %s", again, day)
	}
}
