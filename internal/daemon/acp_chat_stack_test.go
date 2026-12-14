package daemon_test

import (
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/acp"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func acpChatStack(t *testing.T, h fakeagent.Harness) (*testworld.Stack, *testworld.Peer, string) {
	t.Helper()
	s := testworld.NewStack(t, testworld.WithAgents(h))
	s.Start()
	app := s.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	session := s.Spawn(app, h, s.Path("shop"), inChat)
	testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	return s, app, session
}

func TestAChatsTurnRunsOnThroughADaemonKilledInItAndEachRowShowsOnce(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Claude)
	held, release := acpChatFake(fakeagent.Claude).held(t)
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: held}))
	s.AwaitACPRead(acpPrompt)
	watchChat(t, app, session, "screen-1", nil).awaitRow(func(r chatRow) bool { return r.Tag == "call" })

	s.Signal(syscall.SIGKILL)
	s.AwaitCrash()
	release()
	s.Start()
	app = s.App()

	testworld.AwaitSessionFromConnect(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
	if got, want := strings.Join(rowTexts(rows), " | "), "user: "+held+" | assistant: before the gate | call:  | assistant: after the gate"; got != want {
		t.Fatalf("after the restart the chat's rows are %q, want %q", got, want)
	}
	ids := map[string]bool{}
	for _, r := range rows {
		if ids[r.ID] {
			t.Fatalf("row %s shows twice in %q", r.ID, rowTexts(rows))
		}
		ids[r.ID] = true
	}
}

func TestAChatWhoseHarnessHostDiedShowsItsTurnCutShortAndTakesTheNextInputInTheSameSession(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Claude)
	held, _ := acpChatFake(fakeagent.Claude).held(t)
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: held}))
	s.AwaitACPRead(acpPrompt)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" })

	s.FireTimers(acp.RetryTimer)
	killing := len(app.Log())
	s.KillHarnessHosts()
	end := screen.awaitRow(func(r chatRow) bool { return r.Tag == "end" })
	if end.Outcome != "cut_short" {
		t.Fatalf("the turn the harness host's death cut ends as %q, want cut_short", end.Outcome)
	}
	testworld.AwaitSessionSince(app, killing, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	if folders, _ := filepath.Glob(filepath.Join(s.Dir, "harness-hosts", "*", "agents", "*")); len(folders) != 0 {
		t.Fatalf("the dead agent's folders %v outlive its cut turn", folders)
	}

	sending := len(app.Log())
	requireTalked(t, "the next send", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: protocol.SessionID(session), Text: "are you back?"}))
	resumed := s.AwaitACPRead("session/resume")
	attnServerOf(t, resumed)
	if !strings.Contains(resumed.Instructions, "attn_record") {
		t.Fatalf("session/resume appended the instructions %q, want attn's launch instructions again, since a new agent process keeps none", resumed.Instructions)
	}
	if got := s.AwaitACPRead(acpPrompt).Text; got != "are you back?" {
		t.Fatalf("the new agent took %q, want the next input and not the cut turn's again", got)
	}
	rows := idleRows(t, app, session, sending)
	if last := rows[len(rows)-1]; last.Tag != "assistant" || last.Text != "you said: are you back?" {
		t.Fatalf("the chat ends with %+v, want the answer to the next input", last)
	}
	if read := s.Attn("session", "transcript", session); read.Code != 0 || !strings.Contains(read.Stdout, "you said: are you back?") {
		t.Fatalf("the transcript past the call the dead agent never returned (exit %d) reads:\n%s%s\nwant the next input's answer", read.Code, read.Stdout, read.Stderr)
	}
}

func TestAChatClosedWhileChatAgentsAreOffStillStopsItsAgent(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Claude)
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "hello"}))
	s.AwaitACPRead(acpPrompt)
	setSetting(t, app, "chat_agents_enabled", "false")

	s.Signal(syscall.SIGKILL)
	s.AwaitCrash()
	s.Start()
	app = s.App()
	if closed := closeFromApp(app, session); !closed.Accepted {
		t.Fatalf("closing the chat: %s", protocol.Deref(closed.Error))
	}
	s.AwaitACPRead(fakeagent.ACPStopped)
}

func TestWorkTheAgentStartedByItselfRunsOnThroughADaemonKilledInIt(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Claude)
	later := filepath.Join(t.TempDir(), "later")
	if err := syscall.Mkfifo(later, 0o600); err != nil {
		t.Fatal(err)
	}
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "later " + later}))
	watchChat(t, app, session, "screen-1", nil).awaitRow(func(r chatRow) bool { return r.Tag == "call" })

	s.Signal(syscall.SIGKILL)
	s.AwaitCrash()
	release, err := os.OpenFile(later, os.O_WRONLY, 0)
	if err != nil {
		t.Fatal(err)
	}
	release.Close()
	s.Start()
	app = s.App()

	testworld.AwaitSessionFromConnect(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
	if got, want := strings.Join(rowTexts(rows), " | "), "user: later "+later+" | assistant: i will finish later | call:  | assistant: finished on my own"; got != want {
		t.Fatalf("after the restart the chat's rows are %q, want the agent's own work whole", got)
	}
	if call := rows[2]; call.Status != "done" {
		t.Fatalf("the agent's own call reads %+v after the restart, want it done", call)
	}
}

func TestAChatsAgentReachesItsInstancesDaemonFromItsShellAndItsCommitCarriesTheChatsSession(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	s.Start()
	app := s.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	repo := s.Path("shop")
	runGit(t, s.Dir, "init", "-q", "-b", "main", repo)
	for _, c := range [][]string{{"user.name", "attn"}, {"user.email", "attn@example.test"}, {"commit.gpgsign", "false"}} {
		runGit(t, repo, "config", c[0], c[1])
	}
	hook, err := os.ReadFile(filepath.Join("..", "..", ".githooks", "prepare-commit-msg"))
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(repo, ".git", "hooks", "prepare-commit-msg"), hook, 0o755); err != nil {
		t.Fatal(err)
	}
	session := s.Spawn(app, fakeagent.Claude, repo, inChat)
	testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })

	screen := watchChat(t, app, session, "screen-1", nil)
	requireTalked(t, "presence", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "run attn presence --session-id"}))
	if got := screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" }).Text; got != session {
		t.Fatalf("attn presence --session-id in the chat's agent's shell printed %q, want the chat's session %s", got, session)
	}
	requireTalked(t, "a commit", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: protocol.SessionID(session), Text: "run git commit -q --allow-empty -m probe && git log -1 --format=%B"}))
	if got := screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && strings.Contains(r.Text, "probe") }).Text; !strings.Contains(got, "Attn-Session: "+session) {
		t.Fatalf("the commit the chat's agent made reads %q, want the trailer Attn-Session: %s", got, session)
	}
}

func talkUntilIdle(t *testing.T, app *testworld.Peer, session, request, words string) []chatRow {
	t.Helper()
	sending := len(app.Log())
	requireTalked(t, request, talkToChat(app, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: words}))
	testworld.AwaitSessionSince(app, sending, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateWorking })
	return idleRows(t, app, session, sending)
}

func requireEachRowOnce(t *testing.T, rows []chatRow) {
	t.Helper()
	ids := map[string]bool{}
	for _, r := range rows {
		if ids[r.ID] {
			t.Fatalf("row %s shows twice in %q", r.ID, rowTexts(rows))
		}
		ids[r.ID] = true
	}
}

func idleTimeOver(s *testworld.Stack) {
	s.AwaitArmed(acp.IdleTimer)
	s.FirePending(acp.IdleTimer)
	s.AwaitACPRead(fakeagent.ACPStopped)
}

func TestAnIdleChatsAgentStopsAndItsNextInputResumesItsSessionInANewAgentWithEachRowOnce(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Claude)
	created := s.AwaitACPRead("session/new").Session
	talkUntilIdle(t, app, session, "words-1", "hello")

	idleTimeOver(s)

	rows := talkUntilIdle(t, app, session, "words-2", "are you back?")
	if got := s.AwaitACPRead("session/resume").Session; got != created {
		t.Fatalf("the new agent resumed session %q, want the chat's %q", got, created)
	}
	if got, want := strings.Join(rowTexts(rows), " | "), "user: hello | assistant: you said: hello | user: are you back? | assistant: you said: are you back?"; got != want {
		t.Fatalf("after the resume the chat's rows are %q, want %q", got, want)
	}
	requireEachRowOnce(t, rows)
}

func TestAChatWhoseAgentLeftACommandRunningKeepsItsAgentPastItsIdleTimeAndADaemonRestart(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Claude)
	talkUntilIdle(t, app, session, "words-1", "background")
	defer s.FireTimers(acp.IdleTimer)()

	s.Signal(syscall.SIGKILL)
	s.AwaitCrash()
	s.Start()
	app = s.App()
	testworld.AwaitSessionFromConnect(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	talkUntilIdle(t, app, session, "words-2", "next")
	rows := talkUntilIdle(t, app, session, "words-3", "last")
	if resumed := s.ACPReadCount("session/resume"); resumed != 0 {
		t.Fatalf("the chat resumed %d times, want its agent kept while the command it left running may still run", resumed)
	}
	if last := rows[len(rows)-1]; last.Text != "you said: last" {
		t.Fatalf("the chat ends with %+v, want the answer to the last input", last)
	}
}

func TestAChatWhoseAgentMarksNoCommandItLeavesRunningKeepsItsAgentPastItsIdleTime(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Codex)
	talkUntilIdle(t, app, session, "words-1", "hello")
	defer s.FireTimers(acp.IdleTimer)()

	talkUntilIdle(t, app, session, "words-2", "next")
	rows := talkUntilIdle(t, app, session, "words-3", "last")
	if resumed := s.ACPReadCount("session/resume"); resumed != 0 {
		t.Fatalf("the chat resumed %d times, want its agent kept, as a command it left running would go unseen", resumed)
	}
	if last := rows[len(rows)-1]; last.Text != "you said: last" {
		t.Fatalf("the chat ends with %+v, want the answer to the last input", last)
	}
}

func TestAChatsAgentRunsPastItsIdleTimeWhileATurnOrWorkItStartedByItselfRuns(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Claude)
	gate := filepath.Join(t.TempDir(), "gate")
	later := filepath.Join(t.TempDir(), "later")
	for _, fifo := range []string{gate, later} {
		if err := syscall.Mkfifo(fifo, 0o600); err != nil {
			t.Fatal(err)
		}
	}
	release := func(fifo string) {
		go func() {
			if f, err := os.OpenFile(fifo, os.O_WRONLY, 0); err == nil {
				f.Close()
			}
		}()
	}

	requireTalked(t, "a send held at a gate", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "gate " + gate}))
	screen := watchChat(t, app, session, "screen-1", nil)
	held := screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" })
	s.FirePending(acp.IdleTimer)
	release(gate)
	screen.awaitRow(func(r chatRow) bool { return r.Text == "after the gate" })

	requireTalked(t, "a send that leaves work for later", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: protocol.SessionID(session), Text: "later " + later}))
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" && r.ID != held.ID })
	s.FirePending(acp.IdleTimer)
	working := len(app.Log())
	release(later)
	idleRows(t, app, session, working)

	rows := talkUntilIdle(t, app, session, "words-3", "next")
	if resumed := s.ACPReadCount("session/resume"); resumed != 0 {
		t.Fatalf("the chat resumed %d times, want the agent kept while its turn or its own work ran", resumed)
	}
	if got, want := strings.Join(rowTexts(rows), " | "), "user: gate "+gate+" | assistant: before the gate | call:  | assistant: after the gate | user: later "+later+" | assistant: i will finish later | call:  | assistant: finished on my own | user: next | assistant: you said: next"; got != want {
		t.Fatalf("the chat's rows are %q, want each turn and the agent's own work run to their end", got)
	}
}

func TestAChatWhoseAgentCannotStartShowsTheWordsFailedAndContinueSendsThemAgain(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Claude)
	idleTimeOver(s)
	gone := filepath.Join(t.TempDir(), "claude-agent-acp")
	if err := os.WriteFile(gone, []byte("#!/bin/sh\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	setSetting(t, app, "claude_chat_executable", gone)
	if err := os.Remove(gone); err != nil {
		t.Fatal(err)
	}

	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "hello"}))
	screen := watchChat(t, app, session, "screen-1", nil)
	end := screen.awaitRow(func(r chatRow) bool { return r.Tag == "end" })
	if end.Outcome != "failed" || !strings.Contains(end.Message, "could not start the agent") {
		t.Fatalf("the words an agent that could not start never took end as %+v, want a failed run that says why", end)
	}
	rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
	if got, want := strings.Join(rowTexts(rows), " | "), "user: hello | end: "; got != want {
		t.Fatalf("the chat's rows are %q, want %q", got, want)
	}

	setSetting(t, app, "claude_chat_executable", "")
	requireTalked(t, "continue", talkToChat(app, "continue-1", protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: "continue-1", SessionID: protocol.SessionID(session)}))
	s.AwaitACPRead("session/resume")
	if got := s.AwaitACPRead(acpPrompt).Text; got != "hello" {
		t.Fatalf("continue sent %q, want the words the failed start never sent", got)
	}
}

func TestAChatWhoseAgentLostItsSessionSaysItStartsOverAndAnswersInANewOne(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Claude)
	created := s.AwaitACPRead("session/new").Session
	talkUntilIdle(t, app, session, "words-1", "forget")
	idleTimeOver(s)

	rows := talkUntilIdle(t, app, session, "words-2", "hello again")
	for _, method := range []string{"session/resume", "session/load"} {
		if got := s.AwaitACPRead(method).Session; got != created {
			t.Fatalf("the new agent asked %s for %q, want the chat's %q", method, got, created)
		}
	}
	if fresh := s.AwaitACPRead("session/new").Session; fresh == created {
		t.Fatalf("the new agent took session %q again after it refused to resume it", fresh)
	}
	if got, want := strings.Join(rowTexts(rows), " | "), "user: forget | assistant: forgotten | notice: the agent could not resume its session, so it starts over without what came before | user: hello again | assistant: you said: hello again"; got != want {
		t.Fatalf("the chat's rows are %q, want %q", got, want)
	}
	if notice := rows[2]; notice.Event != "reset" {
		t.Fatalf("the notice that the agent starts over is %+v, want a reset", notice)
	}
}

func TestWhatAStoppedRunSendsWhileTheDaemonIsDownLandsOnceAndTheChatTakesTheNextInput(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Claude)
	late := filepath.Join(t.TempDir(), "late")
	if err := syscall.Mkfifo(late, 0o600); err != nil {
		t.Fatal(err)
	}
	sent := protocol.SessionID(session)
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: sent, Text: "subagent " + late}))
	s.AwaitACPRead(acpPrompt)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" })
	requireTalked(t, "stop", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: sent}))
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "end" })

	s.Signal(syscall.SIGKILL)
	s.AwaitCrash()
	release, err := os.OpenFile(late, os.O_WRONLY, 0)
	if err != nil {
		t.Fatal(err)
	}
	release.Close()
	s.Start()
	app = s.App()
	restarted := watchChat(t, app, session, "screen-2", nil)
	restarted.awaitRow(func(r chatRow) bool { return r.Tag == "call" && r.Status == "failed" })

	requireTalked(t, "the next send", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: sent, Text: "are you there?"}))
	if got := s.AwaitACPRead(acpPrompt).Text; got != "are you there?" {
		t.Fatalf("after the restart the agent took %q, want the next input", got)
	}
	restarted.awaitRow(func(r chatRow) bool { return r.Text == "you said: are you there?" })
	rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: sent}).Rows
	if len(rows) < 4 || rows[3].Event != "interrupted" {
		t.Fatalf("after the restart the chat's rows are %q, want the stop's notice fourth", rowTexts(rows))
	}
	if got, want := strings.Join(rowTexts(rows), " | "), "user: subagent "+late+" | assistant: starting a subagent | call:  | notice: "+rows[3].Text+" | end:  | user: are you there? | assistant: you said: are you there?"; got != want {
		t.Fatalf("after the restart the chat's rows are %q, want %q", got, want)
	}
}

func TestAnOpenCodeChatGivesAttnsInstructionsToTheFirstPromptOfEachSessionThroughADaemonRestartAndAStartOver(t *testing.T) {
	t.Parallel()
	s, _, session := acpChatStack(t, fakeagent.OpenCode)
	created := s.AwaitACPRead("session/new").Session
	s.Signal(syscall.SIGKILL)
	s.AwaitCrash()
	s.Start()
	app := s.App()
	testworld.AwaitSessionFromConnect(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })

	talkUntilIdle(t, app, session, "words-1", "forget")
	if first := s.AwaitACPRead(acpPrompt).Text; !strings.Contains(first, "attn_record") || !strings.HasSuffix(first, "forget") {
		t.Fatalf("the first prompt after a daemon restart is %q, want attn's launch instructions in front of the words", first)
	}
	held, _ := acpChatFake(fakeagent.OpenCode).held(t)
	requireTalked(t, "a held send", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: protocol.SessionID(session), Text: held}))
	if next := s.AwaitACPRead(acpPrompt).Text; next != held {
		t.Fatalf("the second prompt of the session is %q, want the words alone", next)
	}
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" })
	s.FireTimers(acp.RetryTimer)
	killing := len(app.Log())
	s.KillHarnessHosts()
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "end" })
	testworld.AwaitSessionSince(app, killing, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })

	rows := talkUntilIdle(t, app, session, "words-3", "are you there?")
	if fresh := s.AwaitACPRead("session/new").Session; fresh == created {
		t.Fatalf("the new agent took session %q again after it refused to resume it", fresh)
	}
	if next := s.AwaitACPRead(acpPrompt).Text; !strings.Contains(next, "attn_record") || !strings.HasSuffix(next, "are you there?") {
		t.Fatalf("the first prompt of the session the chat started over in is %q, want attn's launch instructions in front of the words", next)
	}
	if last := rows[len(rows)-1]; last.Text != "you said: are you there?" {
		t.Fatalf("the chat ends with %+v, want the answer in the new session", last)
	}
}

func TestAChatKeepsItsModelWhenItsAgentStartsAgainAfterItsHarnessHostDied(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Claude)
	requireTalked(t, "pick haiku", pickModel(t, app, session, "model-1", "haiku", ""))
	held, _ := acpChatFake(fakeagent.Claude).held(t)
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: held}))
	s.AwaitACPRead(acpSetConfig)
	s.AwaitACPRead(acpPrompt)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" })

	s.FireTimers(acp.RetryTimer)
	killing := len(app.Log())
	s.KillHarnessHosts()
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "end" })
	testworld.AwaitSessionSince(app, killing, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	sending := len(app.Log())
	requireTalked(t, "the next send", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: protocol.SessionID(session), Text: "model"}))
	s.AwaitACPRead("session/resume")
	if got := s.AwaitACPRead(acpSetConfig).Text; got != "model=haiku" {
		t.Fatalf("the new agent was set %q, want the chat's model before its turn", got)
	}
	s.AwaitACPRead(acpPrompt)
	rows := idleRows(t, app, session, sending)
	if last := rows[len(rows)-1]; last.Text != "on haiku at default" {
		t.Fatalf("the chat ends with %+v, want its turn on haiku", last)
	}
}

func TestContinueTellsTheAgentHowItsLastTurnEndedWhenItsProcessDiedItFailedOrThePersonStoppedIt(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Claude)
	sent := protocol.SessionID(session)
	continued := func(request string) string {
		t.Helper()
		continuing := len(app.Log())
		requireTalked(t, request, talkToChat(app, request, protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: request, SessionID: sent}))
		text := s.AwaitACPRead(acpPrompt).Text
		testworld.AwaitSessionSince(app, continuing, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateWorking })
		idleRows(t, app, session, continuing)
		return text
	}
	fake := acpChatFake(fakeagent.Claude)

	cut, _ := fake.held(t)
	requireTalked(t, "a send the host's death cuts short", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: sent, Text: cut}))
	s.AwaitACPRead(acpPrompt)
	screen := watchChat(t, app, session, "screen-1", nil)
	cutCall := screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" })
	s.FireTimers(acp.RetryTimer)
	killing := len(app.Log())
	s.KillHarnessHosts()
	testworld.AwaitSessionSince(app, killing, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	afterDeath := continued("continue-1")

	talkUntilIdle(t, app, session, "words-2", "refuse")
	s.AwaitACPRead(acpPrompt)
	afterFailure := continued("continue-2")

	stopped, _ := fake.held(t)
	requireTalked(t, "a send the person stops", talkToChat(app, "words-3", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-3", SessionID: sent, Text: stopped}))
	s.AwaitACPRead(acpPrompt)
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" && r.ID != cutCall.ID })
	stopping := len(app.Log())
	requireTalked(t, "stop", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: sent}))
	s.AwaitACPRead(acpCancel)
	testworld.AwaitSessionSince(app, stopping, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	afterStop := continued("continue-3")

	for _, c := range []struct{ after, got, want string }{
		{"its process died", afterDeath, "Your last turn was cut short: your process ended before it finished. These calls had started and not returned:\n- execute wait " + strings.TrimPrefix(cut, "gate ") + "\n\nCarry on from where you stopped."},
		{"it failed", afterFailure, "Your last turn failed: the agent stopped its run: refusal.\nCarry on from where you stopped."},
		{"the person stopped it", afterStop, "The user stopped your last turn. These calls had started and not returned:\n- execute wait " + strings.TrimPrefix(stopped, "gate ") + "\n\nCarry on from where you stopped."},
	} {
		if c.got != c.want {
			t.Errorf("continue after %s sent %q, want %q", c.after, c.got, c.want)
		}
	}
}

func TestAnIdleChatWhoseHarnessHostDiesAsItsNextWordsArriveEndsThemUnreadAndContinueSendsThem(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	owed := s.PauseEvery(pausepoint.ACPPromptOwed)
	s.Start()
	app := s.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	session := s.Spawn(app, fakeagent.Claude, s.Path("shop"), inChat)
	testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	sent := protocol.SessionID(session)
	s.FireTimers(acp.RetryTimer)

	sending := len(app.Log())
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: sent, Text: "hello"}))
	owed.Await()
	owed.Release()
	s.AwaitACPRead(acpPrompt)
	idleRows(t, app, session, sending)

	sending = len(app.Log())
	requireTalked(t, "a send as the host dies", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: sent, Text: "are you there?"}))
	owed.Await()
	s.KillHarnessHosts()
	owed.Release()
	rows := idleRows(t, app, session, sending)
	if got, want := strings.Join(rowTexts(rows), " | "), "user: hello | assistant: you said: hello | user: are you there? | end: "; got != want {
		t.Fatalf("after the host died under the next words the chat's rows are %q, want %q", got, want)
	}
	if end := rows[len(rows)-1]; end.Outcome != "failed" || !strings.Contains(end.Message, "before it read") {
		t.Fatalf("the words the dead agent never read end as %+v, want a failed run that says the agent never read them", end)
	}

	continuing := len(app.Log())
	requireTalked(t, "continue", talkToChat(app, "continue-1", protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: "continue-1", SessionID: sent}))
	s.AwaitACPRead("session/resume")
	owed.Await()
	owed.Release()
	if got := s.AwaitACPRead(acpPrompt).Text; got != "are you there?" {
		t.Fatalf("continue sent %q, want the words the dead agent never read", got)
	}
	rows = idleRows(t, app, session, continuing)
	if last := rows[len(rows)-1]; last.Text != "you said: are you there?" {
		t.Fatalf("the chat ends with %+v, want the answer to the words continue sent", last)
	}
	requireEachRowOnce(t, rows)
}

func TestAnOpenCodeChatRestartedInItsFirstTurnSendsTheWordsQueuedBehindItWithoutAttnsInstructions(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.OpenCode)
	held, release := acpChatFake(fakeagent.OpenCode).held(t)
	requireTalked(t, "a held send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: held}))
	if first := s.AwaitACPRead(acpPrompt).Text; !strings.Contains(first, "attn_record") {
		t.Fatalf("OpenCode's first prompt is %q, want attn's launch instructions in front of the words", first)
	}

	s.Signal(syscall.SIGKILL)
	s.AwaitCrash()
	s.Start()
	app = s.App()
	testworld.AwaitSessionFromConnect(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateWorking })
	requireTalked(t, "a send queued behind the first", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: protocol.SessionID(session), Text: "again"}))
	release()
	if next := s.AwaitACPRead(acpPrompt).Text; next != "again" {
		t.Fatalf("after a daemon restart in the session's first turn, OpenCode's next prompt is %q, want the words alone", next)
	}
}
