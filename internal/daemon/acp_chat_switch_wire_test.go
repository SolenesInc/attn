package daemon_test

import (
	"bytes"
	"math"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func pickHarnessModel(t *testing.T, app *testworld.Peer, session, request string, h fakeagent.Harness, model string) protocol.ChatResultMessage {
	t.Helper()
	return talkToChat(app, request, protocol.ChatModelMessage{Cmd: protocol.CmdChatModel, RequestID: request, SessionID: protocol.SessionID(session), Harness: protocol.Ptr(string(h)), Model: model})
}

// switchTo picks a model of harness h in the chat and waits until the session runs on h.
func switchTo(t *testing.T, app *testworld.Peer, session, request string, h fakeagent.Harness, model string) {
	t.Helper()
	switching := len(app.Log())
	requireTalked(t, "a pick of "+string(h)+"'s "+model, pickHarnessModel(t, app, session, request, h, model))
	testworld.AwaitSessionSince(app, switching, session, func(s protocol.Session) bool { return s.Agent == string(h) })
}

func requireTold(t *testing.T, who, prompt string, want, notWant []string, words string) {
	t.Helper()
	for _, w := range want {
		if !strings.Contains(prompt, w) {
			t.Fatalf("%s's prompt is %q, want %q in it", who, prompt, w)
		}
	}
	for _, w := range notWant {
		if strings.Contains(prompt, w) {
			t.Fatalf("%s's prompt is %q, want no %q in it", who, prompt, w)
		}
	}
	if !strings.HasSuffix(prompt, words) {
		t.Fatalf("%s's prompt is %q, want it to end with the words sent, %q", who, prompt, words)
	}
}

func requireToldOfPicture(t *testing.T, prompt string, picture []byte) {
	t.Helper()
	_, after, _ := strings.Cut(prompt, "<user>\nmodel\n[picture: ")
	path, _, named := strings.Cut(after, "]\n</user>")
	if !named {
		t.Fatalf("the prompt is %q, want it to name the file of the picture sent with the words", prompt)
	}
	if got, err := os.ReadFile(path); err != nil || !bytes.Equal(got, picture) {
		t.Fatalf("the prompt names %s, which holds %d bytes (%v), want the picture", path, len(got), err)
	}
}

func TestAChatSwitchesHarnessAndBackAndEachHarnessResumesItsOwnSessionToldOnlyWhatItMissed(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	app := w.TrustedApp()
	session := acpChat(t, w, app, fakeagent.Claude, "find the flaky test")
	first := w.HeadlessTask()
	if slices.ContainsFunc(first.Argv, func(arg string) bool { return strings.HasPrefix(arg, "--resume") }) || first.Prompt != "find the flaky test" {
		t.Fatalf("Claude's first turn ran %q as %q, want the words on a new session", first.Prompt, first.Argv)
	}
	first.Answer("found it")
	watchChat(t, app, session, "screen-0", nil).awaitRow(func(r chatRow) bool { return r.Tag == "assistant" })

	switchTo(t, app, session, "model-1", fakeagent.Codex, "gpt-6.2-astra")
	picture := testworld.NoisePNG(t, 1, 40, 30)
	pasted, err := pasteIntoChat(app, session, picture)
	if err != nil {
		t.Fatalf("paste into the chat: %v", err)
	}
	sending := len(app.Log())
	requireTalked(t, "words with a picture", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "model", Pictures: []string{pasted}}))
	if codex := w.AwaitACPRead("session/new").Session; codex == "" {
		t.Fatal("Codex opened no session of its own")
	}
	requireTold(t, "Codex", w.AwaitACPRead(acpPrompt).Text, []string{"<user>\nfind the flaky test\n</user>", "<assistant>\nfound it\n</assistant>"}, nil, "model")
	rows := rowTexts(turnRows(t, app, session, sending))
	if len(rows) != 5 || rows[0] != "user: find the flaky test" || rows[1] != "assistant: found it" ||
		!strings.Contains(rows[2], " switched from Claude Code") || !strings.HasSuffix(rows[2], " to Codex · 6.2 Astra") || rows[4] != "assistant: on gpt-6.2-astra at low" {
		t.Fatalf("the chat's rows are %q, want Claude's turn, a row for the switch, then the turn on Codex's Astra", rows)
	}

	switchTo(t, app, session, "model-2", fakeagent.Claude, "claude-sonnet-fake")
	sendToChat(t, app, session, "words-2", "and now?")
	back := w.HeadlessTask()
	if !slices.ContainsFunc(back.Argv, func(arg string) bool { return strings.HasPrefix(arg, "--resume=fake-claude-") }) {
		t.Fatalf("Claude came back as %q, want it resuming its own session", back.Argv)
	}
	requireTold(t, "Claude", back.Prompt, []string{"<assistant>\non gpt-6.2-astra at low\n</assistant>"}, []string{"find the flaky test"}, "and now?")
	requireToldOfPicture(t, back.Prompt, picture)
	back.Answer("still flaky")
}

func claudeListsNoModels(t *testing.T, w *world) {
	t.Helper()
	if err := os.WriteFile(filepath.Join(w.Dir, "bin", "claude-models.json"), nil, 0o600); err != nil {
		t.Fatal(err)
	}
}

func TestAPickOfAnotherHarnessAsClaudeNotesItsModelShowsOneSwitchAndRunsThePick(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	app := w.App()
	claudeListsNoModels(t, w)
	noted := w.PauseAt(pausepoint.StreamJSONModelNoted)
	session := acpChat(t, w, app, fakeagent.Claude, "find the flaky test")
	w.HeadlessTask().Answer("found it")
	noted.Await()
	switching := len(app.Log())
	requireTalked(t, "a pick of Codex's Astra as Claude notes its model", pickHarnessModel(t, app, session, "model-1", fakeagent.Codex, "gpt-6.2-astra"))
	noted.Release()
	testworld.AwaitSessionSince(app, switching, session, func(s protocol.Session) bool { return s.Agent == string(fakeagent.Codex) })

	sending := sendToChat(t, app, session, "words-1", "model")
	rows := rowTexts(turnRows(t, app, session, sending))
	switches := slices.DeleteFunc(slices.Clone(rows), func(row string) bool { return !strings.Contains(row, " switched from ") })
	if len(switches) != 1 || !strings.HasSuffix(switches[0], " to Codex · 6.2 Astra") || rows[len(rows)-1] != "assistant: on gpt-6.2-astra at low" {
		t.Fatalf("the chat's rows are %q, want one row for the switch to Codex's Astra and the next turn on it", rows)
	}
	if got := chatModelShown(t, app, session, "screen-1"); got.Harness != string(fakeagent.Codex) || protocol.Deref(got.Model) != "gpt-6.2-astra" {
		t.Fatalf("after the switch the chat shows %+v, want Codex's Astra", got)
	}
}

func TestWordsGoingToAChatAsItSwitchesHarnessAreAnsweredOnceByTheHarnessPicked(t *testing.T) {
	w := newWorld(t, fakeagent.Agy, fakeagent.Codex)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Agy, "find the flaky test")
	claude := w.AwaitACPRead("session/new").Session
	w.AwaitACPRead(acpPrompt)
	idleRows(t, app, session, 0)

	delivering, held := w.PauseAt(pausepoint.SessionInputDelivering), w.PauseAt(pausepoint.ChatSwitchHeld)
	awaitsInput := w.PassesOf(pausepoint.ChatSwitchAwaitsInput)
	prompts, sending := w.ACPReadCount(acpPrompt), len(app.Log())
	app.Send(protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "model"})
	delivering.Await()
	requireTalked(t, "a pick of Codex's Astra while words go to Claude", pickHarnessModel(t, app, session, "model-1", fakeagent.Codex, "gpt-6.2-astra"))
	codexHeldFirst := held.AwaitBefore(awaitsInput)
	delivering.Release()
	if !codexHeldFirst {
		held.Await()
	}
	held.Release()

	requireTalked(t, "the words sent as the chat switched", testworld.Await(app, protocol.EventChatResult, func(r protocol.ChatResultMessage) bool { return r.RequestID == "words-1" }))
	rows := rowTexts(turnRows(t, app, session, sending))
	if last := rows[len(rows)-1]; last != "assistant: on gpt-6.2-astra at low" {
		t.Fatalf("the chat's rows are %q, want the words sent as it switched answered by Codex's Astra", rows)
	}
	if codex := w.AwaitACPRead("session/new").Session; codex == "" || codex == claude {
		t.Fatalf("Codex opened session %q, want a session of its own beside Claude's %q", codex, claude)
	}
	if got := w.ACPReadCount(acpPrompt) - prompts; got != 1 {
		t.Fatalf("the words sent as the chat switched reached the agents %d times, want once", got)
	}
}

func TestWordsSentAfterAPickedHarnessTookTheChatAreAnsweredByItWhenTheHarnessLeftEndsItsAgentLate(t *testing.T) {
	w := newWorld(t, fakeagent.Agy, fakeagent.Codex)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Agy, "find the flaky test")
	w.AwaitACPRead(acpPrompt)
	idleRows(t, app, session, 0)

	ended, handled := w.PauseAt(pausepoint.ChatAgentEnded), w.PassesOf(pausepoint.ChatAgentEndHandled)
	requireTalked(t, "a pick of Codex's Astra", pickHarnessModel(t, app, session, "model-1", fakeagent.Codex, "gpt-6.2-astra"))
	ended.Await()
	switchTo(t, app, session, "model-2", fakeagent.Codex, "gpt-6.2-astra")

	owed := w.PauseAt(pausepoint.ACPPromptOwed)
	sending := sendToChat(t, app, session, "words-1", "model")
	owed.Await()
	ended.Release()
	<-handled
	listed, err := w.Client().Query("")
	if err != nil {
		t.Fatal(err)
	}
	for _, s := range listed {
		if string(s.ID) == session && s.State != protocol.SessionStateWorking {
			t.Fatalf("while Codex holds the words the chat is %s, want working: Claude, whose agent ended after Codex took the chat, still speaks for it", s.State)
		}
	}
	owed.Release()

	rows := rowTexts(turnRows(t, app, session, sending))
	if len(rows) < 2 || rows[len(rows)-2] != "user: model" || rows[len(rows)-1] != "assistant: on gpt-6.2-astra at low" {
		t.Fatalf("the chat's rows are %q, want the words sent after the switch answered by Codex's Astra", rows)
	}
}

func TestAPickOfAnotherHarnessDuringAReplyShowsAtOnceAndSwitchesWhenTheReplyEnds(t *testing.T) {
	w := newWorld(t, fakeagent.Pi, fakeagent.Codex)
	w.SignInToACP(fakeagent.PiACPAgentName)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Pi, "")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	held, release := acpChatFake(fakeagent.Pi).held(t)
	working := sendToChat(t, app, session, "words-1", held)
	w.AwaitACPRead(acpPrompt)
	testworld.AwaitSessionSince(app, working, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })

	requireTalked(t, "a pick of Codex's Astra while Pi replies", pickHarnessModel(t, app, session, "model-1", fakeagent.Codex, "gpt-6.2-astra"))
	if got := chatModelShown(t, app, session, "screen-1"); got.Harness != string(fakeagent.Codex) || protocol.Deref(got.Model) != "gpt-6.2-astra" {
		t.Fatalf("while Pi replies the chat shows %+v, want the pick of Codex's Astra at once", got)
	}
	effortAlone := protocol.ChatModelMessage{Cmd: protocol.CmdChatModel, RequestID: "model-2", SessionID: protocol.SessionID(session), Harness: protocol.Ptr(string(fakeagent.Codex)), Effort: protocol.Ptr("low")}
	requireTalked(t, "an effort alone while the switch waits", talkToChat(app, "model-2", effortAlone))
	if got := chatModelShown(t, app, session, "screen-2"); got.Harness != string(fakeagent.Codex) || protocol.Deref(got.Model) != "gpt-6.2-astra" || protocol.Deref(got.Effort) != "low" {
		t.Fatalf("after an effort alone the chat shows %+v, want Codex's Astra kept at low", got)
	}
	sendToChat(t, app, session, "words-2", "model")
	if got := testworld.AwaitSession(app, session, func(protocol.Session) bool { return true }).Agent; got != string(fakeagent.Pi) {
		t.Fatalf("the chat runs on %s while Pi's reply runs, want Pi until it ends", got)
	}

	switching := len(app.Log())
	release()
	testworld.AwaitSessionSince(app, switching, session, func(s protocol.Session) bool { return s.Agent == string(fakeagent.Codex) })
	requireTold(t, "Codex", w.AwaitACPRead(acpPrompt).Text, []string{"<user>\n" + held + "\n</user>"}, nil, "model")
	rows := rowTexts(turnRows(t, app, session, switching))
	if last := rows[len(rows)-1]; last != "assistant: on gpt-6.2-astra at low" {
		t.Fatalf("the chat's rows are %q, want the words sent during Pi's reply answered by Codex's Astra", rows)
	}
}

func TestATerminalSessionRefusesAModelOfAnotherHarness(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	if r := pickHarnessModel(t, app, session, "model-1", fakeagent.Codex, "gpt-6.2-astra"); r.Success {
		t.Fatalf("a pick of Codex's model in a terminal Claude Code session answered %+v, want it refused", r)
	}
	if got := testworld.AwaitSession(app, session, func(protocol.Session) bool { return true }).Agent; got != string(fakeagent.Claude) {
		t.Fatalf("the terminal session runs on %s after the refused pick, want Claude Code still", got)
	}
}

func TestAChatSwitchedToPiAndBackToItTakesAttnsMapWithEachPiAgentAndNeverInAPrompt(t *testing.T) {
	w := newWorld(t, fakeagent.Agy, fakeagent.Pi)
	w.SignInToACP(fakeagent.PiACPAgentName)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Agy, "")
	w.AwaitACPRead(acpNew)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	switchTo(t, app, session, "model-1", fakeagent.Pi, "")
	turnRows(t, app, session, sendToChat(t, app, session, "words-1", "presence"))
	onPi := w.AwaitACPRead(acpNew)
	attnServerOf(t, onPi)
	first := w.AwaitACPRead(acpPrompt).Text

	switchTo(t, app, session, "model-2", fakeagent.Agy, "gemini-4-carbon")
	switchTo(t, app, session, "model-3", fakeagent.Pi, "")
	rows := turnRows(t, app, session, sendToChat(t, app, session, "words-2", "presence"))
	back := w.AwaitACPRead("session/load")
	attnServerOf(t, back)
	second := w.AwaitACPRead(acpPrompt).Text

	if back.Session != onPi.Session || back.Instructions != onPi.Instructions || !strings.Contains(back.Instructions, "seed_show") {
		t.Fatalf("back on Pi the chat loaded session %q with %q, want %q with the map it had, %q", back.Session, back.Instructions, onPi.Session, onPi.Instructions)
	}
	for _, prompt := range []string{first, second} {
		if strings.Contains(prompt, "seed_show") || !strings.HasSuffix(prompt, "presence") {
			t.Fatalf("Pi's prompt is %q, want the words without attn's map", prompt)
		}
	}
	if answer := rows[len(rows)-1].Text; !strings.Contains(answer, session) {
		t.Fatalf("back on Pi the chat's presence call answered %q, want it to name the chat's session %s", answer, session)
	}
}

func TestAChatSwitchedAwayAndBackCostsTheSumOfItsRuns(t *testing.T) {
	w := newWorld(t, fakeagent.Pi, fakeagent.Codex)
	w.SignInToACP(fakeagent.PiACPAgentName)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Pi, "first")
	idleRows(t, app, session, 0)
	awaitUsageTokens(app, session, fakeagent.ACPTurnTokens)

	switchTo(t, app, session, "model-1", fakeagent.Codex, "gpt-6.2-astra")
	turnRows(t, app, session, sendToChat(t, app, session, "words-1", "second"))
	awaitUsageTokens(app, session, 2*fakeagent.ACPTurnTokens)
	switchTo(t, app, session, "model-2", fakeagent.Pi, "openai/gpt-6.2-sol")
	turnRows(t, app, session, sendToChat(t, app, session, "words-2", "third"))
	usage := awaitUsageTokens(app, session, 3*fakeagent.ACPTurnTokens)
	if want := 3 * fakeagent.ACPTurnCost; usage.CostUsd == nil || math.Abs(*usage.CostUsd-want) > 1e-12 {
		t.Fatalf("after three runs on two harnesses the chat's usage = %+v, want it to cost %v, the sum of its runs", usage, want)
	}
}

func TestADelayedDuplicateChatSwitchDoesNotWedgeAfterAnotherSwitchOrRevertALaterModelPick(t *testing.T) {
	t.Run("after-another-switch", func(t *testing.T) {
		w := newWorld(t, fakeagent.Agy, fakeagent.Codex, fakeagent.Pi)
		w.SignInToACP(fakeagent.PiACPAgentName)
		app := w.App()
		session := acpChat(t, w, app, fakeagent.Agy, "first")
		w.AwaitACPRead(acpPrompt)
		idleRows(t, app, session, 0)

		stale := w.PauseAt(pausepoint.ChatSwitchLeft)
		done := w.PauseEvery(pausepoint.ChatSwitchDone)
		requireTalked(t, "first pick of Codex's Astra", pickHarnessModel(t, app, session, "model-1", fakeagent.Codex, "gpt-6.2-astra"))
		stale.Await()

		switchTo(t, app, session, "model-2", fakeagent.Codex, "gpt-6.2-astra")
		done.Await()
		done.Release()
		switchTo(t, app, session, "model-3", fakeagent.Pi, "")
		done.Await()
		done.Release()

		stale.Release()
		done.Await()
		done.Release()

		if got := listedState(t, w, session).Agent; got != string(fakeagent.Pi) {
			t.Fatalf("after stale duplicate switch the session runs on %s, want Pi", got)
		}
		if got := chatModelShown(t, app, session, "screen-1"); got.Harness != string(fakeagent.Pi) {
			t.Fatalf("after stale duplicate switch the chat shows %+v, want Pi with no stale Codex notice", got)
		}
		sending := sendToChat(t, app, session, "words-1", "still working")
		if rows := rowTexts(turnRows(t, app, session, sending)); rows[len(rows)-1] != "assistant: you said: still working" {
			t.Fatalf("after stale duplicate switch the chat's rows are %q, want Pi answering", rows)
		}
	})

	t.Run("after-a-later-model-pick", func(t *testing.T) {
		w := newWorld(t, fakeagent.Agy, fakeagent.Codex)
		app := w.App()
		session := acpChat(t, w, app, fakeagent.Agy, "first")
		w.AwaitACPRead(acpPrompt)
		idleRows(t, app, session, 0)

		stale := w.PauseAt(pausepoint.ChatSwitchLeft)
		done := w.PauseEvery(pausepoint.ChatSwitchDone)
		requireTalked(t, "first pick of Codex's Astra", pickHarnessModel(t, app, session, "model-1", fakeagent.Codex, "gpt-6.2-astra"))
		stale.Await()

		switchTo(t, app, session, "model-2", fakeagent.Codex, "gpt-6.2-astra")
		done.Await()
		done.Release()
		requireTalked(t, "a later pick of Codex's Sol", pickHarnessModel(t, app, session, "model-3", fakeagent.Codex, "gpt-6.2-sol"))
		if got := chatModelShown(t, app, session, "screen-1"); got.Harness != string(fakeagent.Codex) || protocol.Deref(got.Model) != "gpt-6.2-sol" {
			t.Fatalf("before stale switch finishes the chat shows %+v, want Codex's Sol", got)
		}

		stale.Release()
		done.Await()
		done.Release()

		if got := chatModelShown(t, app, session, "screen-2"); got.Harness != string(fakeagent.Codex) || protocol.Deref(got.Model) != "gpt-6.2-sol" {
			t.Fatalf("after stale duplicate switch the chat shows %+v, want Codex's Sol kept", got)
		}
		sending := sendToChat(t, app, session, "words-1", "model")
		if rows := rowTexts(turnRows(t, app, session, sending)); rows[len(rows)-1] != "assistant: on gpt-6.2-sol at low" {
			t.Fatalf("after stale duplicate switch the chat's rows are %q, want Codex answering on gpt-6.2-sol", rows)
		}
	})
}

func TestCancellingAPendingHarnessSwitchWithAnEmptyModelKeepsTheCurrentHarnessModel(t *testing.T) {
	w := newWorld(t, fakeagent.Pi, fakeagent.Codex)
	w.SignInToACP(fakeagent.PiACPAgentName)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Pi, "first")
	w.AwaitACPRead(acpPrompt)
	idleRows(t, app, session, 0)

	requireTalked(t, "pick Pi's Sol", pickHarnessModel(t, app, session, "model-0", fakeagent.Pi, "openai/gpt-6.2-sol"))
	turnRows(t, app, session, sendToChat(t, app, session, "words-0", "model"))

	held, release := acpChatFake(fakeagent.Pi).held(t)
	working := sendToChat(t, app, session, "words-1", held)
	w.AwaitACPRead(acpPrompt)
	replying := testworld.AwaitSessionSince(app, working, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })

	requireTalked(t, "pick Codex while Pi replies", pickHarnessModel(t, app, session, "model-1", fakeagent.Codex, "gpt-6.2-astra"))
	cancel := protocol.ChatModelMessage{Cmd: protocol.CmdChatModel, RequestID: "model-2", SessionID: protocol.SessionID(session), Harness: protocol.Ptr(string(fakeagent.Pi)), Effort: protocol.Ptr("high")}
	requireTalked(t, "cancel switch with empty model and high effort", talkToChat(app, "model-2", cancel))
	if got := chatModelShown(t, app, session, "screen-1"); got.Harness != string(fakeagent.Pi) || protocol.Deref(got.Model) != "openai/gpt-6.2-sol" || protocol.Deref(got.Effort) != "high" {
		t.Fatalf("after cancelling the switch the chat shows %+v, want Pi's Sol at high", got)
	}

	release()
	testworld.AwaitStateAfter(app, replying, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if got := listedState(t, w, session).Agent; got != string(fakeagent.Pi) {
		t.Fatalf("after the held reply ended the chat runs on %s, want Pi", got)
	}
	sending := sendToChat(t, app, session, "words-2", "model")
	if rows := rowTexts(turnRows(t, app, session, sending)); rows[len(rows)-1] != "assistant: on openai/gpt-6.2-sol at high" {
		t.Fatalf("after cancelling the switch the chat's rows are %q, want Pi answering on openai/gpt-6.2-sol at high", rows)
	}
}

func TestAChatSwitchWaitingOnInputPlacementDoesNotStallAnotherSessionsMonitor(t *testing.T) {
	w := newWorld(t, fakeagent.Agy, fakeagent.Codex)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Agy, "first")
	w.AwaitACPRead(acpPrompt)
	idleRows(t, app, session, 0)

	delivering := w.PauseAt(pausepoint.SessionInputDelivering)
	awaitsInput := w.PauseAt(pausepoint.ChatSwitchAwaitsInput)
	sending := len(app.Log())
	app.Send(protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "model"})
	delivering.Await()
	requireTalked(t, "pick Codex while words are being delivered", pickHarnessModel(t, app, session, "model-1", fakeagent.Codex, "gpt-6.2-astra"))
	awaitsInput.Await()
	awaitsInput.Release()

	other := acpChat(t, w, app, fakeagent.Agy, "")
	testworld.AwaitSession(app, other, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	closeSession(t, w.Client(), other, "done")
	awaitClosed(app, other)

	delivering.Release()
	requireTalked(t, "the words sent during the switch", testworld.Await(app, protocol.EventChatResult, func(r protocol.ChatResultMessage) bool { return r.RequestID == "words-1" }))
	if rows := rowTexts(turnRows(t, app, session, sending)); rows[len(rows)-1] != "assistant: on gpt-6.2-astra at low" {
		t.Fatalf("the switched chat's rows are %q, want Codex answering on gpt-6.2-astra", rows)
	}
}

func TestACPChatProjectsSlashCommandsAndClearsThemOnHarnessSwitch(t *testing.T) {
	w := newWorld(t, fakeagent.Pi, fakeagent.Codex)
	w.SignInToACP(fakeagent.PiACPAgentName)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Pi, "hello")
	screen := watchChat(t, app, session, "screen-cmds", nil)
	got := screen.awaitState(func(st protocol.ChatState) bool {
		return slices.ContainsFunc(st.Commands, func(c protocol.ChatSlashCommand) bool {
			return c.Name == "autocompact"
		})
	})
	if !slices.ContainsFunc(got.Commands, func(c protocol.ChatSlashCommand) bool {
		return c.Name == "autocompact" && protocol.Deref(c.Kind) == protocol.ChatSlashCommandKindCommand && protocol.Deref(c.Hint) != ""
	}) {
		t.Fatalf("Pi ACP commands = %+v, want autocompact as Pi's own command, with hint", got.Commands)
	}
	var compactCount int
	for _, c := range got.Commands {
		if c.Name == "compact" {
			compactCount++
			if protocol.Deref(c.Hint) != "" {
				t.Fatalf("compact command on Pi = %+v, want attn builtin without harness hint", c)
			}
		}
	}
	if compactCount != 1 {
		t.Fatalf("Pi ACP commands contain %d compact entries, want 1: %+v", compactCount, got.Commands)
	}
	idleRows(t, app, session, 0)

	switchTo(t, app, session, "model-codex", fakeagent.Codex, "gpt-6.2-astra")
	cleared := screen.awaitState(func(st protocol.ChatState) bool {
		return st.Model != nil && st.Model.Harness == string(fakeagent.Codex) &&
			!slices.ContainsFunc(st.Commands, func(c protocol.ChatSlashCommand) bool {
				return c.Name == "autocompact"
			})
	})
	var names []string
	for _, c := range cleared.Commands {
		names = append(names, c.Name)
	}
	want := []string{"compact", "effort", "model"}
	if !slices.Equal(names, want) {
		t.Fatalf("commands after switch to Codex = %+v, want builtins %v", names, want)
	}
}
