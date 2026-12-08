package daemon_test

import (
	"math"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func acpChat(t *testing.T, w *world, app *testworld.Peer, h fakeagent.Harness, prompt string) string {
	t.Helper()
	setSetting(t, app, "chat_agents_enabled", "true")
	return w.Spawn(app, h, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		if prompt != "" {
			m.InitialPrompt = protocol.Ptr(prompt)
		}
	})
}

func idleRows(t *testing.T, app *testworld.Peer, session string, mark int) []chatRow {
	t.Helper()
	testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	return readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
}

func rowTexts(rows []chatRow) []string {
	var texts []string
	for _, r := range rows {
		texts = append(texts, r.Tag+": "+r.Text)
	}
	return texts
}

func TestAChatOverACPAnswersItsFirstPromptAndTheWordsSentToItInItsTimeline(t *testing.T) {
	w := newWorld(t, fakeagent.ClaudeChat)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.ClaudeChat, "find the flaky test")
	if pane := app.Pane(session); pane.Kind != protocol.LayoutPaneKindChat || pane.RuntimeID != "" {
		t.Fatalf("the session shows in pane %+v, want a chat pane with no terminal", pane)
	}
	rows := idleRows(t, app, session, 0)
	if got, want := strings.Join(rowTexts(rows), " | "), "user: find the flaky test | assistant: you said: find the flaky test"; got != want {
		t.Fatalf("the chat's rows are %q, want %q", got, want)
	}

	sending := len(app.Log())
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "and the tax test?"}))
	testworld.AwaitSessionSince(app, sending, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	rows = idleRows(t, app, session, sending)
	if got := rowTexts(rows); len(got) != 4 || got[3] != "assistant: you said: and the tax test?" {
		t.Fatalf("after a send the chat's rows are %q, want the answer to it last", got)
	}

	asking := len(app.Log())
	requireTalked(t, "a send that asks", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: protocol.SessionID(session), Text: "ask"}))
	testworld.AwaitSessionSince(app, asking, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	rows = idleRows(t, app, session, asking)
	if got := rowTexts(rows); got[len(got)-1] != "assistant: allowed once" {
		t.Fatalf("after the agent asked, the chat's rows are %q, want it allowed once, which leaves no rule behind", got)
	}
}

func TestWorkTheAgentStartsByItselfShowsInItsChatAndWordsSentMeanwhileWaitForItToEnd(t *testing.T) {
	for _, script := range []string{"later", "scheduled"} {
		t.Run(script, func(t *testing.T) {
			w := newWorld(t, fakeagent.ClaudeChat)
			app := w.App()
			later := filepath.Join(t.TempDir(), "later")
			if err := syscall.Mkfifo(later, 0o600); err != nil {
				t.Fatal(err)
			}
			first := script + " " + later
			session := acpChat(t, w, app, fakeagent.ClaudeChat, first)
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
	w := newWorld(t, fakeagent.ClaudeChat)
	app := w.App()
	late := filepath.Join(t.TempDir(), "late")
	if err := syscall.Mkfifo(late, 0o600); err != nil {
		t.Fatal(err)
	}
	session := acpChat(t, w, app, fakeagent.ClaudeChat, "")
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
	w := newWorld(t, fakeagent.CodexChat)
	app := w.App()
	late := filepath.Join(t.TempDir(), "late")
	if err := syscall.Mkfifo(late, 0o600); err != nil {
		t.Fatal(err)
	}
	session := acpChat(t, w, app, fakeagent.CodexChat, "")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	sent := protocol.SessionID(session)
	answering := len(app.Log())
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: sent, Text: "warn " + late}))
	w.AwaitACPRead(acpPrompt)
	testworld.AwaitSessionSince(app, answering, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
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
	w := newWorld(t, fakeagent.ClaudeChat)
	app := w.App()
	later := filepath.Join(t.TempDir(), "later")
	if err := syscall.Mkfifo(later, 0o600); err != nil {
		t.Fatal(err)
	}
	session := acpChat(t, w, app, fakeagent.ClaudeChat, "later "+later)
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
	testworld.AwaitSessionSince(app, sending, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	if rows := idleRows(t, app, session, sending); rows[len(rows)-1].Text != "you said: next" {
		t.Fatalf("after the stop the chat's rows are %q, want the answer to the words sent next", rowTexts(rows))
	}
}

func TestAClosedChatOverACPOffersNoReopenBecauseItsLogLeftWithIt(t *testing.T) {
	w := newWorld(t, fakeagent.ClaudeChat)
	app, cli := w.App(), w.Client()
	session := acpChat(t, w, app, fakeagent.ClaudeChat, "find the flaky test")
	idleRows(t, app, session, 0)
	closeSession(t, cli, session, "done")
	awaitClosed(app, session)

	verdict := reopenVerdict(t, cli, session)
	if verdict.Reopenable || len(verdict.Actions) != 0 || !strings.Contains(protocol.Deref(verdict.Reason), "log goes when the chat closes") {
		t.Fatalf("the verdict on a closed chat = %+v, want no reopen because its log went", verdict)
	}
}

func TestACodexChatShowsTheRunCodexFailedAndWhy(t *testing.T) {
	w := newWorld(t, fakeagent.CodexChat)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.CodexChat, "signed-out")
	rows := idleRows(t, app, session, 0)
	if len(rows) != 2 || rows[0].Text != "signed-out" || rows[1].Tag != "end" || rows[1].Outcome != "failed" || !strings.Contains(rows[1].Message, "Authentication required") {
		t.Fatalf("the chat's rows are %+v, want the words and then a failed run that says Codex wants a sign-in", rows)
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
	w := newWorld(t, fakeagent.ClaudeChat)
	app, cli := w.App(), w.Client()
	session := acpChat(t, w, app, fakeagent.ClaudeChat, "deploy with token=do-not-leak")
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
	testworld.AwaitSessionSince(app, sending, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	idleRows(t, app, session, sending)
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

	held, release := acpChatFake(fakeagent.ClaudeChat).held(t)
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
	idleRows(t, app, session, sending)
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
	w := newWorld(t, fakeagent.ClaudeChat)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.ClaudeChat, "first")
	idleRows(t, app, session, 0)
	usage := awaitUsageTokens(app, session, fakeagent.ACPTurnTokens)
	if usage.CostUsd == nil || math.Abs(*usage.CostUsd-fakeagent.ACPTurnCost) > 1e-12 {
		t.Fatalf("after one run the chat's usage = %+v, want it to cost %v", usage, fakeagent.ACPTurnCost)
	}

	sending := len(app.Log())
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "second"}))
	testworld.AwaitSessionSince(app, sending, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	idleRows(t, app, session, sending)
	usage = awaitUsageTokens(app, session, 2*fakeagent.ACPTurnTokens)
	if want := 2 * fakeagent.ACPTurnCost; usage.CostUsd == nil || math.Abs(*usage.CostUsd-want) > 1e-12 {
		t.Fatalf("after two runs the chat's usage = %+v, want it to cost %v: the agent reports the conversation's cost so far", usage, want)
	}
}

func TestAChatOverACPRecordsTheMarkdownFileItsCallEditedAndThePullRequestItsCommandOpened(t *testing.T) {
	w := newWorld(t, fakeagent.ClaudeChat)
	app := w.App()
	plan := markdownFile(t, w, "plan.md")
	session := acpChat(t, w, app, fakeagent.ClaudeChat, "edit "+plan)
	idleRows(t, app, session, 0)
	if got := recentCount(app, plan); got != 1 {
		t.Fatalf("plan.md, written by the chat's call, counts %d, want 1", got)
	}

	sending := len(app.Log())
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "pr " + shopPull(7)}))
	testworld.AwaitSessionSince(app, sending, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	now := testworld.AwaitSessionSince(app, sending, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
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
	return []chatFake{sigmaChatFake(), acpChatFake(fakeagent.ClaudeChat), acpChatFake(fakeagent.CodexChat)}
}

func sigmaChatFake() chatFake {
	return chatFake{
		name:    "sigma",
		harness: fakeagent.Sigma,
		idle: func(t *testing.T, w *world, app *testworld.Peer) string {
			session, _, _ := chatSession(t, w, app)
			return session
		},
		held: func(*testing.T) (string, func()) { return "find the flaky checkout test", func() {} },
		prompted: func(t *testing.T, w *world, session string) string {
			got := w.AppServer(fakeagent.Sigma).Prompted(session)
			if got.AuthorID == "" || got.AuthorID == "attn" {
				t.Fatalf("the chat got %q from %q, want it from the user", got.Text, got.AuthorID)
			}
			return got.Text
		},
		taken: func(w *world, session string) int { return w.AppServer(fakeagent.Sigma).Submissions(session) },
		steered: func(t *testing.T, w *world, session, words string, _ func()) {
			if got := w.AppServer(fakeagent.Sigma).Prompted(session); got.Text != words || !got.Steer {
				t.Fatalf("words sent while the chat worked reached it as %+v, want them steering the run", got)
			}
		},
		stopped: func(_ *testing.T, w *world, session string) { w.AppServer(fakeagent.Sigma).AwaitInterrupted(session) },
		continued: func(t *testing.T, w *world, session string) {
			if got := w.AppServer(fakeagent.Sigma).Started(session).Continued; got != 1 {
				t.Fatalf("the chat was continued %d times, want once", got)
			}
		},
		activity: func(_ *testing.T, w *world, _ *testworld.Peer, session string) {
			w.AppServer(fakeagent.Sigma).ToolCall(session, bashCall("the same output each time"))
		},
		activityRows: 2,
	}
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
			testworld.AwaitSessionSince(sender, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
		},
		activityRows: 3,
	}
}

const (
	acpPrompt = "session/prompt"
	acpCancel = "session/cancel"
)
