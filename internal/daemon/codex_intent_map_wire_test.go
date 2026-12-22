package daemon_test

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
	"github.com/victorarias/attn/internal/transcript"
)

func intentMapServedTo(t *testing.T, caller agentToolsCaller) string {
	t.Helper()
	client, err := caller.connect(t)
	if err != nil {
		t.Fatal(err)
	}
	served := client.InitializeResult().Instructions
	if !strings.Contains(served, "seed_show") {
		t.Fatalf("attn's server serves no intent map:\n%s", served)
	}
	return served
}

func wantOneIntentMap(t *testing.T, w *world, conversation, intentMap, when string) {
	t.Helper()
	texts := w.CodexServer().DeveloperTexts(conversation)
	if got := strings.Count(strings.Join(texts, "\n"), intentMap); got != 1 {
		t.Errorf("%s, the model reads attn's intent map %d times, want once, in:\n%s", when, got, strings.Join(texts, "\n---\n"))
	}
}

func TestEveryWayIntoASharedCodexConversationShowsTheModelOneIntentMapBesideTheUsersInstructions(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	const own = "Answer in British English."
	plantFiles(t, os.Getenv("CODEX_HOME"), map[string]string{"config.toml": "developer_instructions = \"" + own + "\"\n"})
	checkout, codex, terminal := sharedCodexWaiting(t, w, app)
	server, first := w.CodexServer(), codex.ConversationID
	intentMap := intentMapServedTo(t, agentToolsCaller{w: w, bearer: terminalCredential(t, w, terminal)})
	carries := func(conversation, beside, when string) {
		t.Helper()
		instructions := server.Instructions(conversation)
		if strings.Count(instructions, intentMap) != 1 || strings.Count(instructions, beside) != 1 {
			t.Errorf("%s, Codex holds these instructions, want attn's intent map and %q once each:\n%s", when, beside, instructions)
		}
	}
	carries(first, own, "after a launch")
	wantOneIntentMap(t, w, first, intentMap, "after a launch")

	typeInto(app, terminal, "/side\r")
	codex.Prompted()
	carries(codex.ConversationID, fakeagent.CodexSideInstructions, "in a side conversation")
	moveOn(t, app, codex, terminal, "/resume "+first, "back to the flaky test")
	codex.Reply("Fixed. <!-- attn:state=idle -->")

	moveOn(t, app, codex, terminal, "/fork", "try a lock instead")
	carries(codex.ConversationID, own, "after a fork")
	wantOneIntentMap(t, w, codex.ConversationID, intentMap, "after a fork")
	codex.Reply("Locked. <!-- attn:state=idle -->")

	testworld.AwaitSession(app, checkout, func(s protocol.Session) bool { return protocol.Deref(s.Hidden) })
	if got := submitSessionAnnotationFeedback(app, checkout, sessionAnnotationFeedback); !got.success {
		t.Fatalf("feedback to the hidden session = %+v", got)
	}
	server.Prompted(first)
	carries(first, own, "after attn wakes a hidden session")
	wantOneIntentMap(t, w, first, intentMap, "after attn wakes a hidden session")
}

func compactOutsideAttn(t *testing.T, conversation, instructions string) {
	t.Helper()
	rollout, err := os.OpenFile(transcript.FindCodexTranscriptForResume(os.Getenv("CODEX_HOME"), conversation), os.O_APPEND|os.O_WRONLY, 0)
	if err != nil {
		t.Fatal(err)
	}
	defer rollout.Close()
	if _, err := rollout.WriteString(`{"timestamp":"2026-07-18T10:00:00Z","type":"compacted","payload":{"message":"","replacement_history":[{"type":"message","role":"developer","content":[{"type":"input_text","text":"` + instructions + `"}]}]}}` + "\n"); err != nil {
		t.Fatal(err)
	}
}

func openStartedOutsideAttn(t *testing.T, w *world, app *testworld.Peer, conversation, cwd, own string) (session, intentMap string) {
	t.Helper()
	plantFiles(t, os.Getenv("CODEX_HOME"), map[string]string{
		filepath.Join("sessions", "2026", "07", "17", "rollout-2026-07-17T10-00-00-"+conversation+".jsonl"): `{"timestamp":"2026-07-17T10:00:00Z","type":"session_meta","payload":{"id":"` + conversation + `","cwd":"` + cwd + `","source":"cli"}}` + "\n" +
			`{"timestamp":"2026-07-17T10:00:01Z","type":"response_item","payload":{"type":"message","role":"developer","content":[{"type":"input_text","text":"` + own + `"}]}}` + "\n",
	})
	session = w.Spawn(app, fakeagent.Codex, cwd, func(m *protocol.SpawnSessionMessage) { m.ResumeSessionID = protocol.Ptr(conversation) })
	return session, intentMapServedTo(t, agentToolsCaller{w: w, bearer: terminalCredential(t, w, app.Terminal(session))})
}

func TestASideConversationOfACodexConversationStartedWithoutTheIntentMapInheritsIt(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	const conversation = "019a0000-0000-7000-8000-00000000beef"
	session, intentMap := openStartedOutsideAttn(t, w, app, conversation, w.Path("shop"), "Answer in British English.")
	codex := w.Launched(session)

	typeInto(app, app.Terminal(session), "/side\r")
	codex.Prompted()
	wantOneIntentMap(t, w, conversation, intentMap, "when a side conversation inherits it")
}

func TestAPromptAttnDeliversToACodexConversationStartedWithoutTheIntentMapBringsIt(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	const conversation = "019a0000-0000-7000-8000-00000000beef"
	session, intentMap := openStartedOutsideAttn(t, w, app, conversation, w.Path("shop"), "Answer in British English.")
	w.Launched(session)

	if got := submitSessionAnnotationFeedback(app, session, sessionAnnotationFeedback); !got.success {
		t.Fatalf("feedback to the session = %+v", got)
	}
	w.CodexServer().Prompted(conversation)
	wantOneIntentMap(t, w, conversation, intentMap, "when attn delivers the first prompt")
}

func TestACodexConversationStartedWithoutTheIntentMapGetsItOnceBeforeItsNextPrompt(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	cwd := w.Path("shop")
	const own, conversation = "Answer in British English.", "019a0000-0000-7000-8000-00000000beef"
	session, intentMap := openStartedOutsideAttn(t, w, app, conversation, cwd, own)
	codex := w.Launched(session)
	ask := func(prompt, when string) {
		t.Helper()
		app.TypeLine(session, prompt)
		if got := codex.Prompted(); got != prompt || codex.ConversationID != conversation {
			t.Fatalf("codex took %q in %s, want %q in %s", got, codex.ConversationID, prompt, conversation)
		}
		wantOneIntentMap(t, w, conversation, intentMap, when)
		codex.Reply("Done. <!-- attn:state=idle -->")
		testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	}

	ask("find the flaky test", "on the first prompt after opening it")
	if texts := w.CodexServer().DeveloperTexts(conversation); texts[0] != own {
		t.Errorf("the conversation's own history starts with %q, want %q", texts[0], own)
	}
	ask("lock the tax lookup", "on a later prompt")
	codex = respawn(w, app, fakeagent.Codex, session, cwd)
	ask("run the tests", "after its terminal is opened again")

	app.Send(protocol.KillSessionMessage{Cmd: protocol.CmdKillSession, ID: protocol.SessionID(session)})
	testworld.Await(app, protocol.EventSessionExited, func(e protocol.SessionExitedMessage) bool { return string(e.SessionID) == session })
	compactOutsideAttn(t, conversation, own)
	codex = revive(w, app, fakeagent.Codex, session, cwd)
	ask("check the coverage", "after a Codex without attn compacted it away")

	closeCompacting(t, w.Client(), session)
	awaitClosed(app, session)
	w.CodexServer().AwaitArchived(conversation)
	session = w.Spawn(app, fakeagent.Codex, cwd, func(m *protocol.SpawnSessionMessage) { m.ResumeSessionID = protocol.Ptr(conversation) })
	codex = w.Launched(session)
	wantOneIntentMap(t, w, conversation, intentMap, "after a compaction")
	ask("write the changelog", "when reopened after a compaction")
}

func TestACodexConversationKeepsAnOlderIntentMapUntilItCompacts(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	session, codex, _ := sharedCodexWaiting(t, w, app)
	conversation, cwd := codex.ConversationID, w.Path("shop")
	older := w.CodexServer().DeveloperTexts(conversation)

	setSetting(t, app, "surfaces_enabled", "true")
	codex = respawn(w, app, fakeagent.Codex, session, cwd)
	app.TypeLine(session, "run the tests")
	codex.Prompted()
	if got := w.CodexServer().DeveloperTexts(conversation); !slices.Equal(got, older) {
		t.Errorf("a changed setting left the model reading:\n%s\nwant what it read before:\n%s", strings.Join(got, "\n---\n"), strings.Join(older, "\n---\n"))
	}
	codex.Reply("Green. <!-- attn:state=idle -->")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	current := intentMapServedTo(t, agentToolsCaller{w: w, bearer: terminalCredential(t, w, app.Terminal(session))})
	closeCompacting(t, w.Client(), session)
	awaitClosed(app, session)
	w.CodexServer().AwaitArchived(conversation)
	w.Launched(w.Spawn(app, fakeagent.Codex, cwd, func(m *protocol.SpawnSessionMessage) { m.ResumeSessionID = protocol.Ptr(conversation) }))
	wantOneIntentMap(t, w, conversation, current, "after a compaction")
}
