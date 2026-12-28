package daemon_test

import (
	"encoding/json"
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
	turnChatsOn(t, app, h)
	return w.Spawn(app, h, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		inChat(m)
		if prompt != "" {
			m.InitialPrompt = protocol.Ptr(prompt)
		}
	})
}

func turnChatsOn(t *testing.T, app *testworld.Peer, h fakeagent.Harness) {
	t.Helper()
	setSetting(t, app, "chat_agents_enabled", "true")
	if h == fakeagent.Attnx {
		setSetting(t, app, "attnx_chat_enabled", "true")
		setSetting(t, app, "attnx.openai_key", "sk-attnx")
	}
}

const terraInAttnx = "openai/gpt-6.1-terra"

func inChat(m *protocol.SpawnSessionMessage) {
	m.Kind = protocol.Ptr(protocol.SessionKindChat)
	if m.Agent == string(fakeagent.Attnx) {
		m.Model = protocol.Ptr(terraInAttnx)
	}
}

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
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Codex, "find the flaky test")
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

	setPermissionMode(t, app, session, protocol.ChatPermissionModeAcceptEdits)
	asking := len(app.Log())
	screen := watchChat(t, app, session, "screen-"+session, nil)
	requireTalked(t, "a send that asks", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: protocol.SessionID(session), Text: "ask"}))
	allowTheWaitingCall(t, app, screen, session)
	rows = turnRows(t, app, session, asking)
	if got := rowTexts(rows); got[len(got)-1] != "assistant: allowed once" {
		t.Fatalf("after the agent asked, the chat's rows are %q, want it allowed once, which leaves no rule behind", got)
	}
}

func TestAChatWhoseAgentAnswersBeforeItsLaunchIsActivatedGoesIdleWithTheAnswer(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	activating := w.PauseAt(pausepoint.AgentLaunchActivating)
	answered := w.PauseAt(pausepoint.ChatRunEndReported)
	session := sendSpawn(t, app, fakeagent.Codex, w.Path("shop"), inChat, func(m *protocol.SpawnSessionMessage) {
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
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Codex, "find the flaky test")
	idleRows(t, app, session, 0)

	w.restart()
	app = w.App()
	testworld.AwaitSessionFromConnect(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	w.advance(3 * time.Minute)
	if got := listedState(t, w, session).State; got != protocol.SessionStateIdle {
		t.Fatalf("three minutes after a daemon restart the chat is %s, want it still idle", got)
	}
}

func reloadChat(t *testing.T, app *testworld.Peer, session string) {
	t.Helper()
	reloaded := testworld.Request(app, protocol.ReloadSessionMessage{Cmd: protocol.CmdReloadSession, ID: protocol.SessionID(session), Cols: 80, Rows: 24}, protocol.EventReloadSessionResult, func(r protocol.ReloadSessionResultMessage) bool { return string(r.ID) == session })
	if !reloaded.Success {
		t.Fatalf("reload the chat: %s", protocol.Deref(reloaded.Error))
	}
}

func TestAChatWhoseDirectoryIsGoneReloadsAndKeepsAnswering(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Codex, "find the flaky test")
	idleRows(t, app, session, 0)
	if err := os.RemoveAll(w.Path("shop")); err != nil {
		t.Fatal(err)
	}

	reloadChat(t, app, session)
	sending := len(app.Log())
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "and the tax test?"}))
	if rows := rowTexts(turnRows(t, app, session, sending)); rows[len(rows)-1] != "assistant: you said: and the tax test?" {
		t.Fatalf("after the reload the chat's rows are %q, want it answering", rows)
	}
}

func TestWhatAStoppedRunSendsAfterItsStopLandsOnceAndTheChatTakesTheNextInput(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	late := filepath.Join(t.TempDir(), "late")
	if err := syscall.Mkfifo(late, 0o600); err != nil {
		t.Fatal(err)
	}
	session := acpChat(t, w, app, fakeagent.Codex, "")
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

func TestAClosedChatOverACPOffersNoReopenBecauseItsLogLeftWithIt(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	session := acpChat(t, w, app, fakeagent.Codex, "find the flaky test")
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
	if len(rows) != 2 || rows[0].Text != fakeagent.RecordedPrompt || rows[1].Tag != "end" || rows[1].Outcome != "failed" || !strings.Contains(protocol.Deref(rows[1].failed().Details), "Authentication required") || rows[1].failed().Kind != protocol.ChatFailureKindSignedOut {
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
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	session := acpChat(t, w, app, fakeagent.Codex, "deploy with token=do-not-leak")
	idleRows(t, app, session, 0)

	read, err := cli.SessionTranscript(session, "")
	if err != nil {
		t.Fatalf("read the chat's transcript: %v", err)
	}
	want := []string{"assistant: you said: deploy with token=[REDACTED]", "user: deploy with token=[REDACTED]"}
	if got := transcriptTexts(read.Events); !slices.Equal(got, want) || !read.AtEnd || !protocol.Deref(read.AtStart) || read.NextCursor == "" {
		t.Fatalf("the chat's transcript = %q (at end %v, at start %v, cursor %q), want %q with a cursor", got, read.AtEnd, protocol.Deref(read.AtStart), read.NextCursor, want)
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

	held, release := acpChatFake(fakeagent.Codex).held(t)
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
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Codex, "first")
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
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	plan := markdownFile(t, w, "plan.md")
	session := acpChat(t, w, app, fakeagent.Codex, "edit "+plan)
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
	committing   string
	idle         func(t *testing.T, w *world, app *testworld.Peer) string
	held         func(t *testing.T) (words string, release func())
	prompted     func(t *testing.T, w *world, session string) string
	received     func(t *testing.T, w *world) (words string, images []string)
	taken        func(w *world, session string) int
	readsSteer   func(w *world) (words string)
	steered      func(t *testing.T, w *world, session, words string, release func()) (images []string)
	queued       func(t *testing.T, w *world, session, words string)
	stopped      func(t *testing.T, w *world, session string)
	continued    func(t *testing.T, w *world, session string)
	activity     func(t *testing.T, w *world, sender *testworld.Peer, session string)
	activityRows int
}

func chatFakes() []chatFake {
	return []chatFake{claudeChatFake(), acpChatFake(fakeagent.Codex), attnxChatFake()}
}

// claudeChatFake drives a Claude chat on the stand-in claude, which answers each user message as a headless task.
func claudeChatFake() chatFake {
	var current *fakeagent.HeadlessTask
	taken := 0
	take := func(w *world) *fakeagent.HeadlessTask {
		current = w.HeadlessTask()
		taken++
		return current
	}
	return chatFake{
		name:       string(fakeagent.Claude),
		harness:    fakeagent.Claude,
		committing: pausepoint.StreamJSONBatchCommitting,
		idle: func(t *testing.T, w *world, app *testworld.Peer) string {
			session := acpChat(t, w, app, fakeagent.Claude, "")
			testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
			return session
		},
		held: func(t *testing.T) (string, func()) {
			return "hold on", func() { current.Answer("held, then done") }
		},
		prompted: func(_ *testing.T, w *world, _ string) string { return take(w).Prompt },
		received: func(_ *testing.T, w *world) (string, []string) {
			task := take(w)
			return task.Prompt, task.Images
		},
		taken:      func(*world, string) int { return taken },
		readsSteer: func(w *world) string { return w.AwaitClaudeWaiting() },
		steered: func(t *testing.T, w *world, _, words string, release func()) []string {
			if got := w.AwaitClaudeWaiting(); got != words {
				t.Fatalf("Claude read %q while it worked, want the words that steer it", got)
			}
			release()
			got := take(w)
			if got.Prompt != words || got.Priority != "next" {
				t.Fatalf("Claude took %q at priority %q into its run, want the words sent while it worked, at next", got.Prompt, got.Priority)
			}
			got.Answer("steered")
			return got.Images
		},
		queued: func(t *testing.T, w *world, _, words string) {
			if got := take(w); got.Prompt != words || got.Priority != "" {
				t.Fatalf("after its run the chat took %q at priority %q, want the words that waited, as a prompt", got.Prompt, got.Priority)
			}
			current.Answer("done")
		},
		stopped:   func(*testing.T, *world, string) {},
		continued: func(_ *testing.T, w *world, _ string) { take(w) },
		activity: func(t *testing.T, w *world, sender *testworld.Peer, session string) {
			request := "activity-" + strconv.Itoa(taken+1)
			mark := len(sender.Log())
			requireTalked(t, "a send", talkToChat(sender, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: "say something"}))
			take(w).Answer("something")
			turnEnded(sender, session, mark)
		},
		activityRows: 2,
	}
}

func attnxChatFake() chatFake {
	return scriptedChatFake(fakeagent.Attnx, fakeagent.AttnxPrompt, fakeagent.AttnxSteer, fakeagent.AttnxStop)
}

func acpChatFake(h fakeagent.Harness) chatFake {
	return scriptedChatFake(h, acpPrompt, acpSteer, acpCancel)
}

// scriptedChatFake drives a chat on a stand-in that answers each message by its words, and names what it reads.
func scriptedChatFake(h fakeagent.Harness, prompt, steer, cancel string) chatFake {
	sends := 0
	return chatFake{
		name:       string(h),
		harness:    h,
		committing: pausepoint.ChatBatchCommitting,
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
		prompted: func(_ *testing.T, w *world, _ string) string { return w.AwaitACPRead(prompt).Text },
		received: func(_ *testing.T, w *world) (string, []string) {
			read := w.AwaitACPRead(prompt)
			return read.Text, read.Images
		},
		taken:      func(w *world, _ string) int { return w.ACPReadCount(prompt) },
		readsSteer: func(w *world) string { return w.AwaitACPRead(steer).Text },
		steered: func(t *testing.T, w *world, _, words string, release func()) []string {
			got := w.AwaitACPRead(steer)
			if got.Text != words {
				t.Fatalf("the working agent was steered with %q, want the words sent while it worked", got.Text)
			}
			release()
			return got.Images
		},
		queued: func(t *testing.T, w *world, _, words string) {
			if got := w.AwaitACPRead(prompt).Text; got != words {
				t.Fatalf("when its run ended the chat took %q next, want the words that waited", got)
			}
		},
		stopped:   func(_ *testing.T, w *world, _ string) { w.AwaitACPRead(cancel) },
		continued: func(_ *testing.T, w *world, _ string) { w.AwaitACPRead(prompt) },
		activity: func(t *testing.T, w *world, sender *testworld.Peer, session string) {
			sends++
			request := "activity-" + strconv.Itoa(sends)
			mark := len(sender.Log())
			requireTalked(t, "a send", talkToChat(sender, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: "call 1"}))
			w.AwaitACPRead(prompt)
			turnEnded(sender, session, mark)
		},
		activityRows: 3,
	}
}

const (
	acpPrompt = "session/prompt"
	acpCancel = "session/cancel"
	acpSteer  = "_session/steering"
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

func TestAModelPickedBeforeAChatsFirstTurnRunsIt(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session := claudeChatFake().idle(t, w, app)
	setSetting(t, app, "your_name", "Vic")

	requireTalked(t, "pick sonnet at high", pickModel(t, app, session, "model-1", "claude-sonnet-fake", "high"))
	if got := answerTo(t, app, session, "words-1", "model"); got != "on claude-sonnet-fake at high" {
		t.Fatalf("the chat's first turn answered %q, want it on sonnet at high", got)
	}
	rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
	if got := rowTexts(rows); len(got) < 1 || got[0] != "notice: Vic switched the model" {
		t.Fatalf("the chat's rows are %q, want the pick first, under the name in your_name", got)
	}
	if got := rows[0].Author.ID; got != person() {
		t.Fatalf("the pick's author is %q, want %q whatever your_name says, since a stop returns the words of its own author", got, person())
	}
	if got := chatModelShown(t, app, session, "screen-1"); got.Harness != "claude" || protocol.Deref(got.Model) != "claude-sonnet-fake" || protocol.Deref(got.Effort) != "high" {
		t.Fatalf("the chat shows %+v, want claude sonnet at high", got)
	}

	if r := pickModel(t, app, session, "model-2", "gpt-6.2-sol", ""); r.Success {
		t.Fatalf("a model Claude Code does not offer was picked: %+v", r)
	}
}

func TestAClaudeChatListsTheModelsAndEffortsItsClaudeOffersThroughDiscovery(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	found := harnessCatalog(app, string(fakeagent.Claude), protocol.SessionKindChat, true)
	if !found.Success {
		t.Fatalf("listing Claude's chat models: %s", protocol.Deref(found.Error))
	}
	var ids, efforts []string
	for _, m := range found.Models {
		ids = append(ids, m.ID)
		efforts = append(efforts, strings.Join(m.EffortLevels, ","))
	}
	var want, wantEfforts []string
	for _, m := range fakeagent.ClaudeExactModels() {
		want = append(want, m.ResolvedModel)
		wantEfforts = append(wantEfforts, strings.Join(m.SupportedEffortLevels, ","))
	}
	if !slices.Equal(ids, want) || !slices.Equal(efforts, wantEfforts) || w.ModelDiscoveries() == 0 {
		t.Fatalf("Claude's chat lists %q with efforts %q after %d discoveries, want the models its claude offers, %q with %q, found by discovery", ids, efforts, w.ModelDiscoveries(), want, wantEfforts)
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
	for _, row := range []struct{ name, model, runs string }{
		{name: "on-sonnet", model: "claude-sonnet-fake", runs: "claude-sonnet-fake"},
		{name: "on-the-default", runs: "claude-opus-fake"},
	} {
		t.Run(row.name, func(t *testing.T) {
			request := brief(cwd, "write it up")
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
			task := w.HeadlessTask()
			if !strings.Contains(task.Prompt, row.name) || task.Model != row.runs || task.Effort != "medium" {
				t.Fatalf("Claude's first turn ran %q on %q at %q, want the delegation's brief on %q at medium", task.Prompt, task.Model, task.Effort, row.runs)
			}
			task.Answer("on it")
			if got := chatModelShown(t, app, string(result.SessionID), "screen-"+row.name); protocol.Deref(got.Model) != row.runs || protocol.Deref(got.Effort) != "medium" {
				t.Fatalf("the delegated chat shows %+v, want %q at medium", got, row.runs)
			}
		})
	}
}

func TestAChatReloadedAfterAPickKeepsThePickOverTheModelItLaunchedOn(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	setSetting(t, app, "new_chat_model", "claude-sonnet-fake")
	session := w.Spawn(app, "", w.Path("shop"), inChat)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	requireTalked(t, "pick opus", pickModel(t, app, session, "model-1", "claude-opus-fake", ""))

	reloadChat(t, app, session)
	if got := answerTo(t, app, session, "words-1", "model"); got != "on claude-opus-fake at default" {
		t.Fatalf("the reloaded chat answered %q, want its turn on the opus it was switched to", got)
	}
}
