package daemon_test

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAResumedConversationCountsOnlyTheUsageAfterTheResume(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	cwd := w.Path("shop")
	earlier := w.Spawn(app, fakeagent.Claude, cwd)
	first := w.Launched(earlier)
	app.TypeLine(earlier, "find the flaky checkout test")
	first.Prompted()
	oldResearch, oldAnswer := "The flaky test races the tax lookup.", "It races the tax lookup. <!-- attn:state=idle -->"
	first.Subagent(oldResearch)
	first.Reply(oldAnswer)
	awaitUsageTokens(app, earlier, claudeTokens(oldResearch)+claudeTokens(oldAnswer))
	app.Send(protocol.KillSessionMessage{Cmd: protocol.CmdKillSession, ID: protocol.SessionID(earlier)})
	testworld.Await(app, protocol.EventSessionExited, func(e protocol.SessionExitedMessage) bool { return string(e.SessionID) == earlier })

	session := w.Spawn(app, fakeagent.Claude, cwd, func(m *protocol.SpawnSessionMessage) {
		m.ResumeSessionID = protocol.Ptr(first.ConversationID)
	})
	resumed := w.Launched(session)
	if !resumed.Resumed || resumed.ConversationID != first.ConversationID {
		t.Fatalf("the launch ran claude %q, want it to resume %s", resumed.Argv, first.ConversationID)
	}
	if window := messageWindowShowing(app, session, strings.TrimSuffix(oldAnswer, " <!-- attn:state=idle -->")); window.Status != protocol.SessionMessageWindowStatusReady || len(window.Messages) != 1 {
		t.Fatalf("the resumed session shows %s %+v, want the conversation it resumed", window.Status, window.Messages)
	}
	app.TypeLine(session, "fix it")
	resumed.Prompted()
	newResearch, newAnswer := "The lookup needs a lock.", "Fixed with a lock. <!-- attn:state=idle -->"
	resumed.Subagent(newResearch)
	resumed.Reply(newAnswer)
	if usage := awaitUsageTokens(app, session, claudeTokens(newResearch)+claudeTokens(newAnswer)); usage.MeasurementIncomplete != nil {
		t.Errorf("usage of the resumed conversation = %+v, want it complete", usage)
	}
}

func TestAResumedAppServerConversationCountsOnlyTheUsageAfterTheResume(t *testing.T) {
	eachAppServer(t, func(t *testing.T, h fakeagent.Harness) {
		w := newWorld(t, h)
		app := w.App()
		first, _, server := appServerSession(t, w, app, h)
		server.StartedElsewhere("earlier-conversation", w.Path("shop"), "price the cart")
		server.SetUsage("earlier-conversation", "openai/gpt-5.5", serverUsage(5000))

		started := w.PauseAt(pausepoint.AgentTerminalStarted)
		baselined := w.PauseAt(pausepoint.ServerFeedBaselined)
		resume := protocol.SpawnSessionMessage{
			Cmd: protocol.CmdSpawnSession, ID: protocol.SessionID(uuid.NewString()), Agent: string(h),
			Cwd: w.Path("shop"), ProfileID: app.SelectedProfile(), Placement: &protocol.SessionPlacement{}, Cols: 100, Rows: 30,
			ResumeSessionID: protocol.Ptr("earlier-conversation"),
		}
		app.Send(resume)
		started.Await()
		baselined.Await()
		baselined.Release()
		started.Release()
		resumed := testworld.Await(app, protocol.EventSpawnResult, func(r protocol.SpawnResultMessage) bool { return r.ID == resume.ID })
		if !resumed.Success {
			t.Fatalf("resume the earlier conversation: %s", protocol.Deref(resumed.Error))
		}
		session := string(resumed.ID)
		promptUntilWorking(app, session, w.Launched(session), server, "carry on")
		server.SetUsage("earlier-conversation", "openai/gpt-5.5", serverUsage(5100))
		awaitUsageTokens(app, session, 100)

		launched := w.AppServers(h)
		w.restart()
		app = w.App()
		rejoinAppServer(t, w, h)
		started.Await()
		started.Release()
		server = w.AppServerAfter(h, launched)
		w.Launched(first)
		w.Launched(session)
		server.SetUsage("earlier-conversation", "openai/gpt-5.5", serverUsage(5150))
		awaitUsageTokens(app, session, 150)
	})
}
func TestAReplacedTranscriptFlagsTheUsageIncomplete(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	claude := w.Launched(session)
	app.TypeLine(session, "find the flaky checkout test")
	claude.Prompted()
	answer := "It races the tax lookup. <!-- attn:state=idle -->"
	claude.Reply(answer)
	awaitUsageTokens(app, session, claudeTokens(answer))

	transcripts, err := filepath.Glob(filepath.Join(w.Dir, "toolhome", ".claude", "projects", "*", claude.ConversationID+".jsonl"))
	if err != nil || len(transcripts) != 1 {
		t.Fatalf("the conversation's transcript = %q, %v", transcripts, err)
	}
	replacement := `{"type":"summary","summary":"` + strings.Repeat("compacted ", 200) + `"}` + "\n"
	if err := os.WriteFile(transcripts[0], []byte(replacement), 0o600); err != nil {
		t.Fatal(err)
	}
	w.readTranscripts()
	w.endCostWindow()
	testworld.AwaitSession(app, session, func(s protocol.Session) bool {
		return s.Usage != nil && protocol.Deref(s.Usage.MeasurementIncomplete)
	})
}
