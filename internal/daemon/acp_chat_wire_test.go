package daemon_test

import (
	"encoding/json"
	"maps"
	"math"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func acpChat(t *testing.T, w *world, app *testworld.Peer, h fakeagent.Harness, prompt string) string {
	t.Helper()
	setSetting(t, app, "chat_agents_enabled", "true")
	return w.Spawn(app, h, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		inChat(m)
		if prompt != "" {
			m.InitialPrompt = protocol.Ptr(prompt)
		}
	})
}

func inChat(m *protocol.SpawnSessionMessage) { m.Kind = protocol.Ptr(protocol.SessionKindChat) }

func idleRows(t *testing.T, app *testworld.Peer, session string, mark int) []chatRow {
	t.Helper()
	testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	return readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
}

// turnRows are the chat's rows once a turn that worked after mark went idle.
func turnRows(t *testing.T, app *testworld.Peer, session string, mark int) []chatRow {
	t.Helper()
	turnEnded(app, session, mark)
	return readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
}

func turnEnded(app *testworld.Peer, session string, mark int) protocol.Session {
	app.T.Helper()
	working := testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	return testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
}

func rowTexts(rows []chatRow) []string {
	var texts []string
	for _, r := range rows {
		texts = append(texts, r.Tag+": "+r.Text)
	}
	return texts
}

func TestAChatOverACPAnswersItsFirstPromptAndTheWordsSentToItInItsTimeline(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Claude, "find the flaky test")
	if pane := app.Pane(session); pane.Kind != protocol.LayoutPaneKindChat || pane.RuntimeID != "" {
		t.Fatalf("the session shows in pane %+v, want a chat pane with no terminal", pane)
	}
	rows := idleRows(t, app, session, 0)
	if got, want := strings.Join(rowTexts(rows), " | "), "user: find the flaky test | assistant: you said: find the flaky test"; got != want {
		t.Fatalf("the chat's rows are %q, want %q", got, want)
	}

	sending := len(app.Log())
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "and the tax test?"}))
	rows = turnRows(t, app, session, sending)
	if got := rowTexts(rows); len(got) != 4 || got[3] != "assistant: you said: and the tax test?" {
		t.Fatalf("after a send the chat's rows are %q, want the answer to it last", got)
	}

	asking := len(app.Log())
	requireTalked(t, "a send that asks", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: protocol.SessionID(session), Text: "ask"}))
	rows = turnRows(t, app, session, asking)
	if got := rowTexts(rows); got[len(got)-1] != "assistant: allowed once" {
		t.Fatalf("after the agent asked, the chat's rows are %q, want it allowed once, which leaves no rule behind", got)
	}
}

func TestAChatWhoseAgentAnswersBeforeItsLaunchIsActivatedGoesIdleWithTheAnswer(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	activating := w.PauseAt(pausepoint.AgentLaunchActivating)
	answered := w.PauseAt(pausepoint.ChatRunEndReported)
	session := sendSpawn(t, app, fakeagent.Claude, w.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) {
		m.InitialPrompt = protocol.Ptr("find the flaky test")
	})
	activating.Await()
	answered.Await()
	answered.Release()
	activating.Release()
	if result := awaitSpawnResult(app, session); !result.Success {
		t.Fatalf("spawn the chat: %s", protocol.Deref(result.Error))
	}

	rows := idleRows(t, app, session, 0)
	if got, want := strings.Join(rowTexts(rows), " | "), "user: find the flaky test | assistant: you said: find the flaky test"; got != want {
		t.Fatalf("the chat's rows are %q, want %q", got, want)
	}
}

func TestAChatOpenThroughADaemonRestartKeepsItsStatePastThePluginDriverSilenceGrace(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Claude, "find the flaky test")
	idleRows(t, app, session, 0)

	w.restart()
	app = w.App()
	testworld.AwaitSessionFromConnect(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	w.advance(3 * time.Minute)
	if got := listedState(t, w, session).State; got != protocol.SessionStateIdle {
		t.Fatalf("three minutes after a daemon restart the chat is %s, want it still idle", got)
	}
}

func TestAChatWhoseDirectoryIsGoneReloadsAndKeepsAnswering(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Claude, "find the flaky test")
	idleRows(t, app, session, 0)
	if err := os.RemoveAll(w.Path("shop")); err != nil {
		t.Fatal(err)
	}

	reloaded := testworld.Request(app, protocol.ReloadSessionMessage{Cmd: protocol.CmdReloadSession, ID: protocol.SessionID(session), Cols: 80, Rows: 24}, protocol.EventReloadSessionResult, func(r protocol.ReloadSessionResultMessage) bool { return string(r.ID) == session })
	if !reloaded.Success {
		t.Fatalf("reloading the chat whose directory is gone failed: %s", protocol.Deref(reloaded.Error))
	}
	sending := len(app.Log())
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "and the tax test?"}))
	if rows := rowTexts(turnRows(t, app, session, sending)); rows[len(rows)-1] != "assistant: you said: and the tax test?" {
		t.Fatalf("after the reload the chat's rows are %q, want it answering", rows)
	}
}

func TestWorkTheAgentStartsByItselfShowsInItsChatAndWordsSentMeanwhileWaitForItToEnd(t *testing.T) {
	for _, script := range []string{"later", "scheduled"} {
		t.Run(script, func(t *testing.T) {
			w := newWorld(t, fakeagent.Claude)
			app := w.App()
			later := filepath.Join(t.TempDir(), "later")
			if err := syscall.Mkfifo(later, 0o600); err != nil {
				t.Fatal(err)
			}
			first := script + " " + later
			session := acpChat(t, w, app, fakeagent.Claude, first)
			watchChat(t, app, session, "screen-1", nil).awaitRow(func(r chatRow) bool { return r.Tag == "call" })

			sending := len(app.Log())
			requireTalked(t, "a send while the agent works by itself", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "next"}))
			release, err := os.OpenFile(later, os.O_WRONLY, 0)
			if err != nil {
				t.Fatal(err)
			}
			release.Close()
			if got := w.AwaitACPRead(acpPrompt).Text; got != first {
				t.Fatalf("the agent's first prompt is %q", got)
			}
			if got := w.AwaitACPRead(acpPrompt).Text; got != "next" {
				t.Fatalf("the agent's second prompt is %q, want the words sent while it worked", got)
			}
			testworld.AwaitSessionSince(app, sending, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
			rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
			if got, want := strings.Join(rowTexts(rows), " | "), "user: "+first+" | assistant: i will finish later | call:  | assistant: finished on my own | user: next | assistant: you said: next"; got != want {
				t.Fatalf("the chat's rows are %q, want the agent's own work before the words that waited for it", got)
			}
		})
	}
}

func TestWhatAStoppedRunSendsAfterItsStopLandsOnceAndTheChatTakesTheNextInput(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	late := filepath.Join(t.TempDir(), "late")
	if err := syscall.Mkfifo(late, 0o600); err != nil {
		t.Fatal(err)
	}
	session := acpChat(t, w, app, fakeagent.Claude, "")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	sent := protocol.SessionID(session)
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: sent, Text: "subagent " + late}))
	w.AwaitACPRead(acpPrompt)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" })

	requireTalked(t, "stop", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: sent}))
	if end := screen.awaitRow(func(r chatRow) bool { return r.Tag == "end" }); end.Outcome != "interrupted" {
		t.Fatalf("the stopped run ends as %q, want interrupted", end.Outcome)
	}
	release, err := os.OpenFile(late, os.O_WRONLY, 0)
	if err != nil {
		t.Fatal(err)
	}
	release.Close()
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" && r.Status == "failed" })

	requireTalked(t, "the next send", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: sent, Text: "are you there?"}))
	if got := w.AwaitACPRead(acpPrompt).Text; got != "are you there?" {
		t.Fatalf("after the stopped run's late updates the agent took %q, want the next input", got)
	}
	screen.awaitRow(func(r chatRow) bool { return r.Text == "you said: are you there?" })
	rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: sent}).Rows
	if len(rows) < 4 || rows[3].Event != "interrupted" {
		t.Fatalf("the chat's rows are %q, want the stop's notice fourth", rowTexts(rows))
	}
	if got, want := strings.Join(rowTexts(rows), " | "), "user: subagent "+late+" | assistant: starting a subagent | call:  | notice: "+rows[3].Text+" | end:  | user: are you there? | assistant: you said: are you there?"; got != want {
		t.Fatalf("the chat's rows are %q, want %q: each entry once and no words of the stopped work", got, want)
	}
}

func TestWordsAnAgentSendsWithNoPromptOpenNeitherShowNorHoldTheChatWhenItStartsNoWorkOfItsOwn(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	late := filepath.Join(t.TempDir(), "late")
	if err := syscall.Mkfifo(late, 0o600); err != nil {
		t.Fatal(err)
	}
	session := acpChat(t, w, app, fakeagent.Codex, "")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	sent := protocol.SessionID(session)
	answering := len(app.Log())
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: sent, Text: "warn " + late}))
	w.AwaitACPRead(acpPrompt)
	turnEnded(app, session, answering)
	screen := watchChat(t, app, session, "screen-1", nil)
	release, err := os.OpenFile(late, os.O_WRONLY, 0)
	if err != nil {
		t.Fatal(err)
	}
	release.Close()
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" && r.Status == "done" })

	requireTalked(t, "the next send", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: sent, Text: "are you there?"}))
	if got := w.AwaitACPRead(acpPrompt).Text; got != "are you there?" {
		t.Fatalf("after the agent's words with no prompt open it took %q, want the next input", got)
	}
	screen.awaitRow(func(r chatRow) bool { return r.Text == "you said: are you there?" })
	rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: sent}).Rows
	if got, want := strings.Join(rowTexts(rows), " | "), "user: warn "+late+" | call:  | user: are you there? | assistant: you said: are you there?"; got != want {
		t.Fatalf("the chat's rows are %q, want %q: no row for %q", got, want, fakeagent.ACPModelWarning)
	}
}

func TestAStopEndsWorkTheAgentStartedByItselfAndTheChatTakesWordsAgain(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	later := filepath.Join(t.TempDir(), "later")
	if err := syscall.Mkfifo(later, 0o600); err != nil {
		t.Fatal(err)
	}
	session := acpChat(t, w, app, fakeagent.Claude, "later "+later)
	watchChat(t, app, session, "screen-1", nil).awaitRow(func(r chatRow) bool { return r.Tag == "call" })

	stopping := len(app.Log())
	requireTalked(t, "a stop", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: protocol.SessionID(session)}))
	w.AwaitACPRead(acpCancel)
	rows := idleRows(t, app, session, stopping)
	if last := rows[len(rows)-1]; last.Tag != "end" || last.Outcome != "interrupted" {
		t.Fatalf("after the stop the chat's rows are %q ending with %+v, want the agent's own work interrupted", rowTexts(rows), last)
	}

	sending := len(app.Log())
	requireTalked(t, "a send after the stop", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "next"}))
	w.AwaitACPRead(acpPrompt)
	if got := w.AwaitACPRead(acpPrompt).Text; got != "next" {
		t.Fatalf("after the stop the agent took %q, want the words sent next", got)
	}
	if rows := turnRows(t, app, session, sending); rows[len(rows)-1].Text != "you said: next" {
		t.Fatalf("after the stop the chat's rows are %q, want the answer to the words sent next", rowTexts(rows))
	}
}

func TestAClosedChatOverACPOffersNoReopenBecauseItsLogLeftWithIt(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	session := acpChat(t, w, app, fakeagent.Claude, "find the flaky test")
	idleRows(t, app, session, 0)
	closeSession(t, cli, session, "done")
	awaitClosed(app, session)

	verdict := reopenVerdict(t, cli, session)
	if verdict.Reopenable || len(verdict.Actions) != 0 || !strings.Contains(protocol.Deref(verdict.Reason), "log goes when the chat closes") {
		t.Fatalf("the verdict on a closed chat = %+v (%q), want no reopen because its log went", verdict, protocol.Deref(verdict.Reason))
	}
}

func TestACodexChatShowsTheRunCodexFailedAndWhy(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Codex, fakeagent.RecordedPrompt)
	rows := idleRows(t, app, session, 0)
	if len(rows) != 2 || rows[0].Text != fakeagent.RecordedPrompt || rows[1].Tag != "end" || rows[1].Outcome != "failed" || !strings.Contains(rows[1].Message, "Authentication required") || rows[1].Reason != "signed_out" {
		t.Fatalf("the chat's rows are %+v, want the words and then a failed run, signed out, that says Codex wants a sign-in", rows)
	}
}

func transcriptTexts(events []protocol.SessionTranscriptEvent) []string {
	var texts []string
	for _, e := range events {
		texts = append(texts, e.Kind+": "+protocol.Deref(e.ToolName)+protocol.Deref(e.Text))
	}
	return texts
}

func TestAChatOverACPReadsAsATranscriptPageByPageAndPeeksAtItsLastReply(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	session := acpChat(t, w, app, fakeagent.Claude, "deploy with token=do-not-leak")
	idleRows(t, app, session, 0)

	read, err := cli.SessionTranscript(session, "")
	if err != nil {
		t.Fatalf("read the chat's transcript: %v", err)
	}
	want := []string{"user: deploy with token=[REDACTED]", "assistant: you said: deploy with token=[REDACTED]"}
	if got := transcriptTexts(read.Events); !slices.Equal(got, want) || !read.AtEnd || read.NextCursor == "" {
		t.Fatalf("the chat's transcript = %q (at end %v, cursor %q), want %q with a cursor", got, read.AtEnd, read.NextCursor, want)
	}

	sending := len(app.Log())
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "call 1"}))
	turnEnded(app, session, sending)
	next, err := cli.SessionTranscript(session, read.NextCursor)
	if err != nil {
		t.Fatalf("read the chat's transcript on from its cursor: %v", err)
	}
	want = []string{"user: call 1", `tool_call: read{"path":"f0"}`, "tool_result: read", "assistant: made 1 calls"}
	if got := transcriptTexts(next.Events); !slices.Equal(got, want) || !next.AtEnd {
		t.Fatalf("the chat's transcript after its cursor = %q (at end %v), want only the second run, %q", got, next.AtEnd, want)
	}

	peek, err := cli.AgentPeek(session)
	if err != nil || protocol.Deref(peek.LastAssistantMessage) != "made 1 calls" {
		t.Fatalf("peek at the chat = %q, %v, want its last reply", protocol.Deref(peek.LastAssistantMessage), err)
	}
	messageWindowShowing(app, session, "made 1 calls")

	held, release := acpChatFake(fakeagent.Claude).held(t)
	sending = len(app.Log())
	requireTalked(t, "a held send", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: protocol.SessionID(session), Text: held}))
	w.AwaitACPRead(acpPrompt)
	watchChat(t, app, session, "screen-1", nil).awaitRow(func(r chatRow) bool { return r.Tag == "call" && r.Kind == "execute" })
	during, err := cli.SessionTranscript(session, next.NextCursor)
	if err != nil {
		t.Fatalf("read the chat's transcript during a run: %v", err)
	}
	want = []string{"user: " + held, "assistant: before the gate", "tool_call: execute{\"command\":\"wait " + strings.TrimPrefix(held, "gate ") + "\"}"}
	if got := transcriptTexts(during.Events); !slices.Equal(got, want) || !during.AtEnd {
		t.Fatalf("the transcript of a run whose call has not returned = %q (at end %v), want %q and nothing of the call's result yet", got, during.AtEnd, want)
	}
	release()
	turnEnded(app, session, sending)
	after, err := cli.SessionTranscript(session, during.NextCursor)
	if err != nil {
		t.Fatalf("read the chat's transcript after the run: %v", err)
	}
	want = []string{"tool_result: executeopened", "assistant: after the gate"}
	if got := transcriptTexts(after.Events); !slices.Equal(got, want) {
		t.Fatalf("the transcript from the cursor read during the run = %q, want only what came since, %q", got, want)
	}
}

func TestAChatOverACPCostsWhatEachRunAddedToTheCostItsAgentReports(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Claude, "first")
	idleRows(t, app, session, 0)
	usage := awaitUsageTokens(app, session, fakeagent.ACPTurnTokens)
	if usage.CostUsd == nil || math.Abs(*usage.CostUsd-fakeagent.ACPTurnCost) > 1e-12 {
		t.Fatalf("after one run the chat's usage = %+v, want it to cost %v", usage, fakeagent.ACPTurnCost)
	}

	sending := len(app.Log())
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "second"}))
	turnEnded(app, session, sending)
	usage = awaitUsageTokens(app, session, 2*fakeagent.ACPTurnTokens)
	if want := 2 * fakeagent.ACPTurnCost; usage.CostUsd == nil || math.Abs(*usage.CostUsd-want) > 1e-12 {
		t.Fatalf("after two runs the chat's usage = %+v, want it to cost %v: the agent reports the conversation's cost so far", usage, want)
	}
}

func recentCount(app *testworld.Peer, path string) int {
	app.T.Helper()
	for _, file := range recentFiles(app, 0) {
		if file.Path == path {
			return file.Count
		}
	}
	return 0
}

func TestAChatOverACPRecordsTheMarkdownFileItsCallEditedAndThePullRequestItsCommandOpened(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	plan := markdownFile(t, w, "plan.md")
	session := acpChat(t, w, app, fakeagent.Claude, "edit "+plan)
	idleRows(t, app, session, 0)
	if got := recentCount(app, plan); got != 1 {
		t.Fatalf("plan.md, written by the chat's call, counts %d, want 1", got)
	}

	sending := len(app.Log())
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "pr " + shopPull(7)}))
	now := turnEnded(app, session, sending)
	if got := pullNumbers(now); !slices.Equal(got, []int{7}) {
		t.Fatalf("the chat's pull requests are %v, want 7, opened by its command", got)
	}
}

// chatFake is a chat harness's fake as the chat tests drive it, so one test holds for every kind of chat.
type chatFake struct {
	name         string
	harness      fakeagent.Harness
	idle         func(t *testing.T, w *world, app *testworld.Peer) string
	held         func(t *testing.T) (words string, release func())
	prompted     func(t *testing.T, w *world, session string) string
	taken        func(w *world, session string) int
	steered      func(t *testing.T, w *world, session, words string, release func())
	stopped      func(t *testing.T, w *world, session string)
	continued    func(t *testing.T, w *world, session string)
	activity     func(t *testing.T, w *world, sender *testworld.Peer, session string)
	activityRows int
}

func chatFakes() []chatFake {
	return []chatFake{acpChatFake(fakeagent.Claude), acpChatFake(fakeagent.Codex)}
}

func acpChatFake(h fakeagent.Harness) chatFake {
	sends := 0
	return chatFake{
		name:    string(h),
		harness: h,
		idle: func(t *testing.T, w *world, app *testworld.Peer) string {
			session := acpChat(t, w, app, h, "")
			testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
			return session
		},
		held: func(t *testing.T) (string, func()) {
			gate := filepath.Join(t.TempDir(), "gate")
			if err := syscall.Mkfifo(gate, 0o600); err != nil {
				t.Fatal(err)
			}
			return "gate " + gate, func() {
				f, err := os.OpenFile(gate, os.O_WRONLY, 0)
				if err != nil {
					t.Fatal(err)
				}
				f.Close()
			}
		},
		prompted: func(_ *testing.T, w *world, _ string) string { return w.AwaitACPRead(acpPrompt).Text },
		taken:    func(w *world, _ string) int { return w.ACPReadCount(acpPrompt) },
		steered: func(t *testing.T, w *world, _, words string, release func()) {
			release()
			if got := w.AwaitACPRead(acpPrompt).Text; got != words {
				t.Fatalf("when its run ended the chat took %q next, want the words sent while it worked", got)
			}
		},
		stopped:   func(_ *testing.T, w *world, _ string) { w.AwaitACPRead(acpCancel) },
		continued: func(_ *testing.T, w *world, _ string) { w.AwaitACPRead(acpPrompt) },
		activity: func(t *testing.T, w *world, sender *testworld.Peer, session string) {
			sends++
			request := "activity-" + strconv.Itoa(sends)
			mark := len(sender.Log())
			requireTalked(t, "a send", talkToChat(sender, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: "call 1"}))
			w.AwaitACPRead(acpPrompt)
			turnEnded(sender, session, mark)
		},
		activityRows: 3,
	}
}

const (
	acpPrompt = "session/prompt"
	acpCancel = "session/cancel"
)

const acpSetConfig = "session/set_config_option"

func pickModel(t *testing.T, app *testworld.Peer, session, request, model, effort string) protocol.ChatResultMessage {
	t.Helper()
	return talkToChat(app, request, protocol.ChatModelMessage{Cmd: protocol.CmdChatModel, RequestID: request, SessionID: protocol.SessionID(session), Model: model, Effort: protocol.Ptr(effort)})
}

// chatModelShown is the model a chat's state names to a screen that opens it now.
func chatModelShown(t *testing.T, app *testworld.Peer, session, screen string) protocol.ChatModelSelection {
	t.Helper()
	app.Send(protocol.ChatWatchMessage{Cmd: protocol.CmdChatWatch, SessionID: protocol.SessionID(session), Courier: screen})
	frame := testworld.Await(app, testworld.EventCourierFrame, func(e protocol.CourierFrame) bool { return e.Courier == screen })
	var inflater courier.Inflater
	load, err := inflater.Inflate(frame.Load, frame.Fresh)
	if err != nil {
		t.Fatal(err)
	}
	var items []struct {
		Timeline struct {
			State protocol.ChatState `json:"state"`
		} `json:"timeline"`
	}
	if err := json.Unmarshal(load, &items); err != nil || len(items) == 0 || items[0].Timeline.State.Model == nil {
		t.Fatalf("the chat's first load names no model: %v: %s", err, load)
	}
	return *items[0].Timeline.State.Model
}

func TestAChatOnTheEffortItsAgentLeavesToItselfShowsNoEffort(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Claude, "")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	chatTurn(t, app, session, "words-1", "model")
	if got := chatModelShown(t, app, session, "screen-1"); protocol.Deref(got.Model) != "default" || got.Effort != nil {
		t.Fatalf("the chat shows %+v, want the agent's own model and no effort, since its effort \"default\" names none", got)
	}
}

func TestAModelPickedBeforeAChatsFirstTurnRunsIt(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Claude, "")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	requireTalked(t, "pick haiku at high", pickModel(t, app, session, "model-1", "haiku", "high"))
	sending := len(app.Log())
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "model"}))
	for _, want := range []string{"model=haiku", "effort=high"} {
		if got := w.AwaitACPRead(acpSetConfig).Text; got != want {
			t.Fatalf("the agent was set %q, want %q before the turn", got, want)
		}
	}
	if got := w.AwaitACPRead(acpPrompt).Text; got != "model" {
		t.Fatalf("the agent's first prompt is %q", got)
	}
	rows := rowTexts(turnRows(t, app, session, sending))
	if len(rows) != 3 || !strings.HasPrefix(rows[0], "notice: ") || !strings.HasSuffix(rows[0], " switched the model") || rows[2] != "assistant: on haiku at high" {
		t.Fatalf("the chat's rows are %q, want the pick, then the turn on haiku at high", rows)
	}
	if got := chatModelShown(t, app, session, "screen-1"); got.Harness != "claude" || protocol.Deref(got.Model) != "haiku" || protocol.Deref(got.Effort) != "high" {
		t.Fatalf("the chat shows %+v, want claude haiku at high", got)
	}

	if r := pickModel(t, app, session, "model-2", "sonnet", ""); r.Success {
		t.Fatalf("a model the agent does not offer was picked: %+v", r)
	}
}

func TestAChatHarnessListsTheModelsAndEffortsItsAgentOffersANewChatWithItsStandInsAsWhatTheyRun(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	found := testworld.Request(app, protocol.HarnessModelsMessage{Cmd: protocol.CmdHarnessModels, Harness: string(fakeagent.Claude), Kind: protocol.SessionKindChat, RequestID: "models"},
		protocol.EventHarnessModelsResult, func(r protocol.HarnessModelsResultMessage) bool { return r.RequestID == "models" })
	if !found.Success {
		t.Fatalf("listing the chat harness's models: %s", protocol.Deref(found.Error))
	}
	var ids, defaults []string
	aliases := map[string]string{}
	for _, m := range found.Models {
		ids = append(ids, m.ID)
		if protocol.Deref(m.Default) {
			defaults = append(defaults, m.ID)
		}
		if m.AliasOf != nil {
			aliases[m.ID] = *m.AliasOf
		}
		if m.Provider != "claude" || protocol.Deref(m.Family) != m.ID || !slices.Equal(m.EffortLevels, []string{"low", "medium", "high"}) || m.EffortSupport != protocol.ModelCapabilitySupportSupported || m.DefaultEffort != nil {
			t.Fatalf("model %+v, want it on provider claude, its family its id, the agent's efforts without its stand-in, and no default effort, since the agent's \"default\" names none", m)
		}
	}
	if !slices.Equal(ids, fakeagent.FakeACPModels) {
		t.Fatalf("the harness lists %q, want the agent's %q", ids, fakeagent.FakeACPModels)
	}
	if want := map[string]string{"default": fakeagent.FakeACPDefaultRuns}; !maps.Equal(aliases, want) {
		t.Fatalf("the harness's aliases are %v, want %v: the agent's \"Default (recommended)\" runs the model its description names", aliases, want)
	}
	if !slices.Equal(defaults, []string{fakeagent.FakeACPDefaultRuns}) {
		t.Fatalf("the harness marks %q as its default, want the model a new session of the agent runs, %q", defaults, fakeagent.FakeACPDefaultRuns)
	}
}

func TestAChatDelegatedWithOrWithoutAModelRunsItsBriefOnThatModelOrTheAgentsDefaultAtMediumEffort(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "chat_agents_enabled", "true")
	cwd := w.Path("shop")
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	for _, row := range []struct {
		name, model string
		set         []string
		shown       string
	}{
		{name: "on-haiku", model: "haiku", set: []string{"model=haiku", "effort=medium"}, shown: "haiku"},
		{name: "on-the-default", set: []string{"effort=medium"}, shown: "default"},
	} {
		t.Run(row.name, func(t *testing.T) {
			mark := len(app.Log())
			request := brief(cwd, "model")
			request.Agent = protocol.Ptr(string(fakeagent.Claude))
			request.Kind = protocol.Ptr(protocol.SessionKindChat)
			request.Label = protocol.Ptr(row.name)
			if row.model != "" {
				request.Model = protocol.Ptr(row.model)
			}
			result, err := cli.Delegate(request)
			if err != nil {
				t.Fatal(err)
			}
			for _, want := range row.set {
				if got := w.AwaitACPRead(acpSetConfig).Text; got != want {
					t.Fatalf("the agent was set %q, want %q before the brief", got, want)
				}
			}
			if got := w.AwaitACPRead(acpPrompt).Text; !strings.Contains(got, row.name) {
				t.Fatalf("the agent's first prompt is %q, want the delegation's brief", got)
			}
			turnEnded(app, string(result.SessionID), mark)
			if got := chatModelShown(t, app, string(result.SessionID), "screen-"+row.name); protocol.Deref(got.Model) != row.shown || protocol.Deref(got.Effort) != "medium" {
				t.Fatalf("the delegated chat shows %+v, want %s at medium", got, row.shown)
			}
		})
	}
}

func TestAChatReloadedAfterAPickKeepsThePickOverTheModelItLaunchedOn(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	setSetting(t, app, "new_chat_model", "haiku")
	session := w.Spawn(app, "", w.Path("shop"), inChat)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	requireTalked(t, "pick opus", pickModel(t, app, session, "model-1", "opus", ""))

	reloaded := testworld.Request(app, protocol.ReloadSessionMessage{Cmd: protocol.CmdReloadSession, ID: protocol.SessionID(session), Cols: 80, Rows: 24}, protocol.EventReloadSessionResult, func(r protocol.ReloadSessionResultMessage) bool { return string(r.ID) == session })
	if !reloaded.Success {
		t.Fatalf("reloading the chat failed: %s", protocol.Deref(reloaded.Error))
	}
	sending := len(app.Log())
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "model"}))
	rows := rowTexts(turnRows(t, app, session, sending))
	if last := rows[len(rows)-1]; last != "assistant: on opus at default" {
		t.Fatalf("the reloaded chat's rows are %q, want its turn on the opus it was switched to", rows)
	}
}
