package daemon_test

import (
	"encoding/base64"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/testworld"
)

func acpChatStack(t *testing.T, h fakeagent.Harness) (*testworld.Stack, *testworld.Peer, string) {
	t.Helper()
	s := testworld.NewStack(t, testworld.WithAgents(h))
	s.Start()
	app := s.App()
	turnChatsOn(t, app, h)
	session := s.Spawn(app, h, s.Path("shop"), inChat)
	testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	return s, app, session
}

func TestAChatsTurnRunsOnThroughADaemonKilledInItAndEachRowShowsOnce(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Codex)
	held, release := acpChatFake(fakeagent.Codex).held(t)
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
	s, app, session := acpChatStack(t, fakeagent.Codex)
	held, _ := acpChatFake(fakeagent.Codex).held(t)
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: held}))
	s.AwaitACPRead(acpPrompt)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" })

	s.FireTimers(harness.ChatRetryTimer)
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
	rows := turnRows(t, app, session, sending)
	if last := rows[len(rows)-1]; last.Tag != "assistant" || last.Text != "you said: are you back?" {
		t.Fatalf("the chat ends with %+v, want the answer to the next input", last)
	}
	if read := s.Attn("session", "transcript", session); read.Code != 0 || !strings.Contains(read.Stdout, "you said: are you back?") {
		t.Fatalf("the transcript past the call the dead agent never returned (exit %d) reads:\n%s%s\nwant the next input's answer", read.Code, read.Stdout, read.Stderr)
	}
}

func TestAChatTakesInputAfterAnUpdateReplacedTheHostBuildThatItsDaemonStartedWith(t *testing.T) {
	t.Parallel()
	s, _, session := acpChatStack(t, fakeagent.Codex)
	s.Stop()
	s.KillTerminalHosts()
	shipped, updated, checked := testworld.SharedHostBinary(t), s.Path("updated-host"), s.Path("checked")
	if err := syscall.Mkfifo(checked, 0o600); err != nil {
		t.Fatal(err)
	}
	script := fmt.Sprintf("#!/bin/sh\n[ -e '%[1]s.open' ] || read -r _ <'%[1]s'\nexec '%[2]s' \"$@\"\n", checked, shipped)
	if err := fakeagent.WriteExecutable(updated, []byte(script), 0o755); err != nil {
		t.Fatal(err)
	}
	s.UseSharedHostBinary(updated)
	s.Vars = append(s.Vars, "ATTN_PTY_SKIP_STARTUP_PROBE=")
	collected := s.PassesOf(pausepoint.PtyHostArtifactsCollected)
	s.Start()
	app := s.App()
	held, _ := acpChatFake(fakeagent.Codex).held(t)
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: held}))
	s.AwaitACPRead(acpPrompt)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" })
	s.FireTimers(harness.ChatRetryTimer)
	killing := len(app.Log())
	s.KillHarnessHosts()
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "end" })
	testworld.AwaitSessionSince(app, killing, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })

	gate, err := os.OpenFile(checked, os.O_WRONLY, 0)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(checked+".open", nil, 0o600); err != nil {
		t.Fatal(err)
	}
	if err := gate.Close(); err != nil {
		t.Fatal(err)
	}
	<-collected
	if builds, _ := filepath.Glob(filepath.Join(s.Dir, "pty-hosts", "*", "artifacts", "*")); len(builds) != 1 {
		t.Fatalf("after the update attn holds the host builds %v, want only the new one", builds)
	}

	requireTalked(t, "a send after the update", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: protocol.SessionID(session), Text: "are you back?"}))
	if got := s.AwaitACPRead(acpPrompt).Text; got != "are you back?" {
		t.Fatalf("the new agent took %q, want the input sent after the update", got)
	}
}

func TestAChatClosedWhileChatAgentsAreOffStillStopsItsAgent(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Codex)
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

func TestAChatsAgentReachesItsInstancesDaemonFromItsShellAndItsCommitCarriesTheChatsSession(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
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
	if err := fakeagent.WriteExecutable(filepath.Join(repo, ".git", "hooks", "prepare-commit-msg"), hook, 0o755); err != nil {
		t.Fatal(err)
	}
	session := s.Spawn(app, fakeagent.Codex, repo, inChat)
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

func TestARunWhoseAttnxDiedGoesOnThroughADaemonKilledBeforeItStartedTheNextOne(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		name, words string
		shown       []string
		cannotStart bool
	}{
		{"an answer", "die", []string{"user: die", "assistant: went on"}, false},
		{"a compaction", "/compact", []string{"notice: Compacted on request · 272k → 20k tokens"}, false},
		{"an answer, once attnx can start again", "die", []string{"user: die", "assistant: went on"}, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Attnx))
			died := s.PauseAt(pausepoint.ChatAgentEnded)
			s.Start()
			app := s.App()
			turnChatsOn(t, app, fakeagent.Attnx)
			session := s.Spawn(app, fakeagent.Attnx, s.Path("shop"), inChat)
			testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
			before := len(talkUntilIdle(t, app, session, "words-1", "cut"))
			requireTalked(t, tc.words, talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: protocol.SessionID(session), Text: tc.words}))
			died.Await()
			if tc.cannotStart {
				setSetting(t, app, setting.AttnxOpenAIKey.Key, "")
			}
			s.Signal(syscall.SIGKILL)
			s.AwaitCrash()

			s.Start()
			s.ReleasePauses()
			app = s.App()
			if tc.cannotStart {
				setSetting(t, app, setting.AttnxOpenAIKey.Key, "sk-attnx")
			} else {
				testworld.AwaitSessionFromConnect(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
			}
			rows := talkUntilIdle(t, app, session, "words-3", "and now?")
			requireEachRowOnce(t, rows)
			shown := slices.DeleteFunc(rowTexts(rows[before:]), func(row string) bool { return strings.HasPrefix(row, "notice: Asking the model again") })
			if want := append(tc.shown, "user: and now?", "assistant: you said: and now?"); !slices.Equal(shown, want) {
				t.Fatalf("after the restart the chat goes on with %q, want %q", shown, want)
			}
		})
	}
}

func talkUntilIdle(t *testing.T, app *testworld.Peer, session, request, words string) []chatRow {
	t.Helper()
	sending := len(app.Log())
	requireTalked(t, request, talkToChat(app, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: words}))
	return turnRows(t, app, session, sending)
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

func TestAnIdleClaudeChatsCLIStopsAndItsNextInputResumesItsSessionInANewCLIWithEachRowOnce(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Claude)
	screen := watchChat(t, app, session, "screen-1", nil)
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "hello"}))
	first := s.HeadlessTask()
	first.Answer("hi")
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "hi" })

	s.AwaitArmed(harness.ChatIdleTimer)
	s.FirePending(harness.ChatIdleTimer)
	first.AwaitExited()

	requireTalked(t, "a send after the idle time", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: protocol.SessionID(session), Text: "are you back?"}))
	back := s.HeadlessTask()
	if !slices.ContainsFunc(back.Argv, func(arg string) bool { return strings.HasPrefix(arg, "--resume=fake-claude-") }) || back.Prompt != "are you back?" {
		t.Fatalf("the next words reached a claude started as %q with %q, want it resuming the chat's session", back.Argv, back.Prompt)
	}
	back.Answer("back")
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "back" })
	rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
	if got, want := strings.Join(rowTexts(rows), " | "), "user: hello | assistant: hi | user: are you back? | assistant: back"; got != want {
		t.Fatalf("after the resume the chat's rows are %q, want %q", got, want)
	}
	requireEachRowOnce(t, rows)
}

func TestAChatWhoseAgentLeftACommandRunningKeepsItsAgentPastItsIdleTimeAndADaemonRestart(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Codex)
	talkUntilIdle(t, app, session, "words-1", "background")
	defer s.FireTimers(harness.ChatIdleTimer)()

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

func TestAnAttnxChatKeepsItsCommandInTheBackgroundPastItsIdleTimeAndADaemonRestartAndHearsOfItsEnd(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Attnx)
	path, ends := gate(t, "ends")
	before := talkUntilIdle(t, app, session, "words-1", "hello")
	mark := len(app.Log())
	requireTalked(t, "a send", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: protocol.SessionID(session), Text: "leave " + path}))
	restsOnBackground(app, session, mark)
	defer s.FireTimers(harness.ChatIdleTimer)()

	s.Signal(syscall.SIGKILL)
	s.AwaitCrash()
	s.Start()
	app = s.App()
	testworld.AwaitSessionFromConnect(app, session, func(x protocol.Session) bool {
		return x.State == protocol.SessionStateWorking && protocol.Deref(x.StateReason) == "background_parked"
	})
	screen := watchChat(t, app, session, "screen-1", nil)
	running := screen.awaitBackground("wait " + path)
	if first := running[0]; first.Kind != protocol.ChatBackgroundKindCommand || protocol.Deref(first.Since) == 0 {
		t.Fatalf("the chat shows %+v, want a command and when it started", first)
	}
	if opened := s.ACPReadCount(fakeagent.AttnxOpen); opened != 1 {
		t.Fatalf("attn started attnx %d times while its command ran, want once", opened)
	}
	ends()
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "the command ended: done" })
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	screen.awaitBackground()
	rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
	requireEachRowOnce(t, rows)
	shown := rowTexts(rows[len(before):])
	if want := []string{"user: leave " + path, "call: ", "assistant: it runs in the background", "notice: wait " + path + " finished", "assistant: the command ended: done"}; !slices.Equal(shown, want) {
		t.Fatalf("the chat shows %q, want %q", shown, want)
	}
}

func TestAnAttnxChatWhoseHarnessHostDiedHearsThatItsCommandInTheBackgroundWasInterrupted(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Attnx)
	path, _ := gate(t, "never")
	mark := len(app.Log())
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "leave " + path}))
	restsOnBackground(app, session, mark)
	screen := watchChat(t, app, session, "screen-1", nil)

	s.FireTimers(harness.ChatRetryTimer)
	s.KillHarnessHosts()
	screen.awaitRow(func(r chatRow) bool { return r.Event == "background" && r.Text == "wait "+path+" was interrupted" })
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "the command ended: interrupted" })
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	screen.awaitBackground()
}

func TestAnAttnxChatWhoseCommandWasInterruptedAndThatCannotStartAgainSaysSoAndGoesOnOnceItCan(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Attnx)
	path, _ := gate(t, "never")
	mark := len(app.Log())
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "leave " + path}))
	restsOnBackground(app, session, mark)
	screen := watchChat(t, app, session, "screen-1", nil)
	setSetting(t, app, setting.AttnxOpenAIKey.Key, "")

	s.FireTimers(harness.ChatRetryTimer)
	s.KillHarnessHosts()
	screen.awaitRow(func(r chatRow) bool { return r.Event == "background" && r.Text == "wait "+path+" was interrupted" })
	screen.awaitBackground()
	screen.awaitState(statusIs(protocol.ChatStatusIdle))

	setSetting(t, app, setting.AttnxOpenAIKey.Key, "sk-attnx")
	sendToChat(t, app, session, "words-2", "and now?")
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "you said: and now?" })
	rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
	requireEachRowOnce(t, rows)
	if got := rowTexts(slices.DeleteFunc(rows, func(r chatRow) bool { return r.Event != "background" })); len(got) != 1 {
		t.Fatalf("the chat says %q, want once that the command was interrupted", got)
	}
}

func TestAChatWhoseAgentMarksNoCommandItLeavesRunningKeepsItsAgentPastItsIdleTime(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Codex)
	talkUntilIdle(t, app, session, "words-1", "hello")
	defer s.FireTimers(harness.ChatIdleTimer)()

	talkUntilIdle(t, app, session, "words-2", "next")
	rows := talkUntilIdle(t, app, session, "words-3", "last")
	if resumed := s.ACPReadCount("session/resume"); resumed != 0 {
		t.Fatalf("the chat resumed %d times, want its agent kept, as a command it left running would go unseen", resumed)
	}
	if last := rows[len(rows)-1]; last.Text != "you said: last" {
		t.Fatalf("the chat ends with %+v, want the answer to the last input", last)
	}
}

func TestAChatWhoseAgentCannotStartShowsTheWordsFailedAndContinueSendsThemAgain(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Claude)
	screen := watchChat(t, app, session, "screen-1", nil)
	requireTalked(t, "a send", talkToChat(app, "words-0", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-0", SessionID: protocol.SessionID(session), Text: "first"}))
	first := s.HeadlessTask()
	first.Answer("ok")
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "ok" })
	s.AwaitArmed(harness.ChatIdleTimer)
	s.FirePending(harness.ChatIdleTimer)
	first.AwaitExited()
	gone := filepath.Join(t.TempDir(), "claude")
	if err := fakeagent.WriteExecutable(gone, []byte("#!/bin/sh\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	setSetting(t, app, "claude_chat_executable", gone)
	if err := os.Remove(gone); err != nil {
		t.Fatal(err)
	}

	picture := testworld.NoisePNG(t, 1, 40, 30)
	pasted, err := pasteIntoChat(s.TrustedApp(), session, picture)
	if err != nil {
		t.Fatal(err)
	}
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "hello", Pictures: []string{pasted}}))
	end := screen.awaitRow(func(r chatRow) bool { return r.Tag == "end" && r.Outcome == "failed" })
	if !end.NotStarted || end.Harness != "claude" || !strings.Contains(protocol.Deref(end.failed().Details), gone) {
		t.Fatalf("the words an agent that could not start never took end as %+v, want a failed run that says why", end)
	}
	if read := s.Attn("session", "transcript", session); !strings.Contains(read.Stdout, "attn could not start the agent: ") {
		t.Fatalf("the transcript of a chat whose agent could not start (exit %d) reads:\n%s%s\nwant it to say so", read.Code, read.Stdout, read.Stderr)
	}

	setSetting(t, app, "claude_chat_executable", "")
	requireTalked(t, "continue", talkToChat(app, "continue-1", protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: "continue-1", SessionID: protocol.SessionID(session)}))
	again := s.HeadlessTask()
	if !strings.HasSuffix(again.Prompt, "hello") || !slices.ContainsFunc(again.Argv, func(arg string) bool { return strings.HasPrefix(arg, "--resume=fake-claude-") }) {
		t.Fatalf("continue sent %q to a claude started as %q, want the words the failed start never sent, on the chat's session", again.Prompt, again.Argv)
	}
	if !slices.Equal(again.Images, []string{base64.StdEncoding.EncodeToString(picture)}) {
		t.Fatalf("continue sent %d images, want the picture the failed start never sent", len(again.Images))
	}
	again.Answer("hello to you")
}

func TestWhatAStoppedRunSendsWhileTheDaemonIsDownLandsOnceAndTheChatTakesTheNextInput(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Codex)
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
	s.FireTimers(harness.ChatRetryTimer)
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

func TestAnOpenCodeChatThatCompactedGivesAttnsInstructionsToItsNextPromptAcrossADaemonRestart(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.OpenCode)
	talkUntilIdle(t, app, session, "words-1", "hello")
	s.AwaitACPRead(acpPrompt)
	talkUntilIdle(t, app, session, "words-2", "compact 412000 -")
	s.AwaitACPRead(acpPrompt)

	s.Signal(syscall.SIGKILL)
	s.AwaitCrash()
	s.Start()
	app = s.App()
	testworld.AwaitSessionFromConnect(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	talkUntilIdle(t, app, session, "words-3", "after")
	if next := s.AwaitACPRead(acpPrompt).Text; !strings.Contains(next, "attn_record") || !strings.HasSuffix(next, "after") {
		t.Fatalf("after a compaction and a daemon restart OpenCode's prompt is %q, want attn's instructions in front of the words", next)
	}
}

func TestAPiChatThatCompactedOnRequestKeepsAttnsInstructionsOutOfItsNextPromptAcrossADaemonRestart(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Pi))
	s.SignInToACP(fakeagent.PiACPAgentName)
	s.Start()
	app := s.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	session := s.Spawn(app, fakeagent.Pi, s.Path("shop"), inChat)
	testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })

	talkUntilIdle(t, app, session, "words-1", "hello")
	s.AwaitACPRead(acpPrompt)
	talkUntilIdle(t, app, session, "compact-1", "/compact")
	if compact := s.AwaitACPRead(acpPrompt); !slices.Equal(compact.Blocks, []string{"/compact"}) {
		t.Fatalf("Pi got %q for /compact, want only [\"/compact\"]", compact.Blocks)
	}

	s.Signal(syscall.SIGKILL)
	s.AwaitCrash()
	s.Start()
	app = s.App()
	testworld.AwaitSessionFromConnect(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	talkUntilIdle(t, app, session, "words-2", "after")
	if next := s.AwaitACPRead(acpPrompt).Text; next != "after" {
		t.Fatalf("after /compact and a daemon restart Pi's prompt is %q, want the words alone: its system prompt holds attn's instructions", next)
	}
}

func TestAChatKeepsItsModelWhenItsAgentStartsAgainAfterItsHarnessHostDied(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Codex)
	requireTalked(t, "pick luna", pickModel(t, app, session, "model-1", "gpt-6-luna", ""))
	held, _ := acpChatFake(fakeagent.Codex).held(t)
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: held}))
	s.AwaitACPRead(acpSetConfig)
	s.AwaitACPRead(acpPrompt)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" })

	s.FireTimers(harness.ChatRetryTimer)
	killing := len(app.Log())
	s.KillHarnessHosts()
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "end" })
	testworld.AwaitSessionSince(app, killing, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	sending := len(app.Log())
	requireTalked(t, "the next send", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: protocol.SessionID(session), Text: "model"}))
	s.AwaitACPRead("session/resume")
	if got := s.AwaitACPRead(acpSetConfig).Text; got != "model=gpt-6-luna" {
		t.Fatalf("the new agent was set %q, want the chat's model before its turn", got)
	}
	s.AwaitACPRead(acpPrompt)
	rows := turnRows(t, app, session, sending)
	if last := rows[len(rows)-1]; last.Text != "on gpt-6-luna at low" {
		t.Fatalf("the chat ends with %+v, want its turn on luna", last)
	}
}

func TestContinueTellsTheAgentHowItsLastTurnEndedWhenItsProcessDiedItFailedOrThePersonStoppedIt(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Codex)
	sent := protocol.SessionID(session)
	continued := func(request string) string {
		t.Helper()
		continuing := len(app.Log())
		requireTalked(t, request, talkToChat(app, request, protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: request, SessionID: sent}))
		text := s.AwaitACPRead(acpPrompt).Text
		turnEnded(app, session, continuing)
		return text
	}
	fake := acpChatFake(fakeagent.Codex)

	cut, _ := fake.held(t)
	requireTalked(t, "a send the host's death cuts short", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: sent, Text: cut}))
	s.AwaitACPRead(acpPrompt)
	screen := watchChat(t, app, session, "screen-1", nil)
	cutCall := screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" })
	s.FireTimers(harness.ChatRetryTimer)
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
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	owed := s.PauseEvery(pausepoint.ACPPromptOwed)
	s.Start()
	app := s.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	session := s.Spawn(app, fakeagent.Codex, s.Path("shop"), inChat)
	testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	sent := protocol.SessionID(session)
	s.FireTimers(harness.ChatRetryTimer)

	sending := len(app.Log())
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: sent, Text: "hello"}))
	owed.Await()
	owed.Release()
	s.AwaitACPRead(acpPrompt)
	turnEnded(app, session, sending)

	sending = len(app.Log())
	requireTalked(t, "a send as the host dies", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: sent, Text: "are you there?"}))
	owed.Await()
	s.KillHarnessHosts()
	owed.Release()
	rows := turnRows(t, app, session, sending)
	if got, want := strings.Join(rowTexts(rows), " | "), "user: hello | assistant: you said: hello | user: are you there? | end: "; got != want {
		t.Fatalf("after the host died under the next words the chat's rows are %q, want %q", got, want)
	}
	if end := rows[len(rows)-1]; end.Outcome != "failed" || !strings.Contains(protocol.Deref(end.failed().Details), "before it read") {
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
	rows = turnRows(t, app, session, continuing)
	if last := rows[len(rows)-1]; last.Text != "you said: are you there?" {
		t.Fatalf("the chat ends with %+v, want the answer to the words continue sent", last)
	}
	requireEachRowOnce(t, rows)
}

func TestChangedInstructionsAnAgentDiedBeforeReadingGoWithTheNextWordsAndOnlyThem(t *testing.T) {
	t.Parallel()
	for _, h := range []fakeagent.Harness{fakeagent.Codex, fakeagent.OpenCode} {
		t.Run(string(h), func(t *testing.T) {
			t.Parallel()
			s := testworld.NewStack(t, testworld.WithAgents(h))
			owed := s.PauseEvery(pausepoint.ACPPromptOwed)
			s.Start()
			app := s.App()
			setSetting(t, app, "chat_agents_enabled", "true")
			session := s.Spawn(app, h, s.Path("shop"), inChat)
			testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
			s.FireTimers(harness.ChatRetryTimer)
			say := func(request, words string) string {
				sending := len(app.Log())
				requireTalked(t, request, talkToChat(app, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: words}))
				owed.Await()
				owed.Release()
				got := s.AwaitACPRead(acpPrompt).Text
				turnEnded(app, session, sending)
				return got
			}
			say("words-1", "hello")

			setSetting(t, app, "surfaces_enabled", "true")
			dying := len(app.Log())
			requireTalked(t, "a send as the host dies", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: protocol.SessionID(session), Text: "are you there?"}))
			owed.Await()
			s.KillHarnessHosts()
			owed.Release()
			if rows := turnRows(t, app, session, dying); !strings.Contains(protocol.Deref(rows[len(rows)-1].failed().Details), "before it read") {
				t.Fatalf("the words sent to the dead agent end as %+v, want it said that the agent never read them", rows[len(rows)-1])
			}

			if got := say("words-3", "and now?"); strings.Count(got, "## Working with attn") != 1 || !strings.HasSuffix(got, "and now?") {
				t.Fatalf("after the agent died before it read the changed instructions, the next prompt is %q, want them in front of the words", got)
			}
			if got := say("words-4", "still there?"); got != "still there?" {
				t.Fatalf("once the agent read the changed instructions the next prompt is %q, want the words alone", got)
			}
		})
	}
}

func TestWhatAttnHandedAnAgentThatDiedBeforeReadingItGoesBackUnread(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	owed, settled := s.PauseEvery(pausepoint.ACPPromptOwed), s.EveryPassOf(pausepoint.InboxRingSettled)
	s.Start()
	app, cli := s.App(), s.Client()
	setSetting(t, app, "chat_agents_enabled", "true")
	var ids []string
	for _, name := range []string{"shop", "lead", "reviewer"} {
		id := s.Spawn(app, fakeagent.Codex, s.Path(name), inChat)
		testworld.AwaitSession(app, id, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
		ids = append(ids, id)
	}
	session, senders := ids[0], ids[1:]
	s.FireTimers(harness.ChatRetryTimer)

	held, release := acpChatFake(fakeagent.Codex).held(t)
	sendToChat(t, app, session, "words-1", strings.Replace(held, "gate", "deaf", 1))
	owed.Await()
	owed.Release()
	s.AwaitACPRead(acpPrompt)
	screen := watchChat(t, app, session, "screen-1", nil)
	var messages []string
	for i, from := range senders {
		messages = append(messages, sendPeerMessage(t, cli, from, session, fmt.Sprint("news ", i), "steer").MessageID)
		screen.awaitState(func(x protocol.ChatState) bool { return len(x.Inbox) == i+1 })
	}
	release()
	owed.Await()
	s.KillHarnessHosts()
	owed.Release()
	screen.awaitRow(func(r chatRow) bool {
		return r.Tag == "end" && strings.Contains(protocol.Deref(r.failed().Details), "before it read")
	})
	for range senders {
		<-settled
	}
	for i, id := range messages {
		if status := peerMessageStatus(t, cli, senders[i], id); status.ReadAt != nil || status.DeliveredAs != nil {
			t.Fatalf("message %d, which the dead agent never read, reads %+v, want it unread with no turn use", i, status)
		}
	}

	owed.Await()
	owed.Release()
	if got := s.AwaitACPRead(acpPrompt).Text; !strings.Contains(got, "unread items in your attn inbox") || strings.Contains(got, "news ") {
		t.Fatalf("once the messages went back unread the agent was sent %q, want only the ring for its inbox", got)
	}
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
	requireTalked(t, "a send queued behind the first", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: protocol.SessionID(session), Text: "again", AfterTurn: protocol.Ptr(true)}))
	release()
	if next := s.AwaitACPRead(acpPrompt).Text; next != "again" {
		t.Fatalf("after a daemon restart in the session's first turn, OpenCode's next prompt is %q, want the words alone", next)
	}
}

func TestAnIdleClaudeCompactionSurvivesADaemonRestartAndFiresAtCacheExpiryLead(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Claude)
	setSetting(t, app, "chat_idle_compaction_enabled", "true")
	screen := watchChat(t, app, session, "screen-1", nil)

	mark := len(app.Log())
	requireTalked(t, "fill", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "fill context"}))
	first := s.HeadlessTask()
	first.AnswerWithCache("filled", 300_000, time.Hour)
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "filled" })
	turnEnded(app, session, mark)
	s.AwaitArmed(harness.ChatIdleTimer)
	s.AwaitArmed(harness.ChatCompactTimer)
	s.FirePending(harness.ChatIdleTimer)
	first.AwaitExited()

	s.Signal(syscall.SIGKILL)
	s.AwaitCrash()
	s.Start()
	app = s.App()
	testworld.AwaitSessionFromConnect(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	s.AwaitArmed(harness.ChatCompactTimer)

	s.Advance(58 * time.Minute)
	compact := s.HeadlessTask()
	if !slices.ContainsFunc(compact.Argv, func(arg string) bool { return strings.HasPrefix(arg, "--resume=fake-claude-") }) || compact.Prompt != "/compact" || compact.Composed {
		t.Fatalf("after daemon restart idle compaction started Claude as %q with %q (composed=%v), want --resume and uncomposed \"/compact\"", compact.Argv, compact.Prompt, compact.Composed)
	}
	compact.StartCompacting()
	s.HeadlessTask().Compacted(300_000, 22_000)
	s.HeadlessTask().Answer("")

	restarted := watchChat(t, app, session, "screen-2", nil)
	restarted.awaitRow(func(r chatRow) bool {
		return r.Tag == "notice" && r.Text == "Compacted while idle · 300k → 22k tokens"
	})
	rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
	requireNoCompactUserRow(t, rows)
}

func TestAChatWhoseHarnessHostDiesDuringStartupReturnsItsPeerRingUnread(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		name    string
		harness fakeagent.Harness
		setting string
		execEnv string
		await   func(*testworld.Stack, string) string
	}{
		{
			name:    "claude",
			harness: fakeagent.Claude,
			setting: "claude_chat_executable",
			execEnv: "ATTN_CLAUDE_EXECUTABLE",
			await: func(s *testworld.Stack, reply string) string {
				task := s.HeadlessTask()
				task.Answer(reply)
				return task.Prompt
			},
		},
		{
			name:    "acp",
			harness: fakeagent.Codex,
			setting: "codex_chat_executable",
			execEnv: "ATTN_CODEX_CHAT_EXECUTABLE",
			await: func(s *testworld.Stack, _ string) string {
				return s.AwaitACPRead(acpPrompt).Text
			},
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			s := testworld.NewStack(t, testworld.WithAgents(tc.harness))
			handled := s.PassesOf(pausepoint.ChatAgentEndHandled)
			settled := s.PauseAt(pausepoint.InboxRingSettled)
			s.Start()
			app, cli := s.App(), s.Client()
			setSetting(t, app, "chat_agents_enabled", "true")
			if err := s.InjectSession("lead", "lead", s.Path("lead"), "claude"); err != nil {
				t.Fatalf("register lead: %v", err)
			}
			session := s.Spawn(app, tc.harness, s.Path("shop"), inChat)
			testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
			defer s.FireTimers(harness.ChatRetryTimer)()

			mark := len(app.Log())
			requireTalked(t, "initial send", talkToChat(app, "init-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "init-1", SessionID: protocol.SessionID(session), Text: "hi"}))
			tc.await(s, "ok")
			turnEnded(app, session, mark)

			tmp := t.TempDir()
			startedPath := filepath.Join(tmp, "started")
			if err := syscall.Mkfifo(startedPath, 0o600); err != nil {
				t.Fatal(err)
			}
			startedFile, err := os.OpenFile(startedPath, os.O_RDWR, 0)
			if err != nil {
				t.Fatal(err)
			}
			defer startedFile.Close()

			stalled := filepath.Join(tmp, "stalled-"+tc.name)
			script := "#!/bin/sh\nprintf 'x' > '" + startedPath + "'\nexec cat >/dev/null\n"
			if err := fakeagent.WriteExecutable(stalled, []byte(script), 0o755); err != nil {
				t.Fatal(err)
			}

			setSetting(t, app, tc.setting, stalled)
			<-handled

			sent := sendPeerMessage(t, cli, "lead", session, "Audit after host loss.")
			buf := make([]byte, 1)
			if _, err := startedFile.Read(buf); err != nil {
				t.Fatalf("await stalled %s startup: %v", tc.name, err)
			}

			s.KillHarnessHosts()

			settled.Await()
			settled.Release()
			<-handled

			if status := peerMessageStatus(t, cli, "lead", sent.MessageID); status.ReadAt != nil {
				t.Fatalf("peer message after HostGone during startup was still marked read: %+v", status)
			}
			rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
			sawHostGone := false
			for _, r := range rows {
				if r.Tag == "end" && r.Outcome == "failed" && strings.Contains(protocol.Deref(r.failed().Details), "harness host gone") {
					sawHostGone = true
				}
			}
			if !sawHostGone {
				t.Fatalf("rows after HostGone during %s startup = %+v, want a failed end row mentioning harness host gone", tc.name, rows)
			}

			if err := fakeagent.WriteExecutable(stalled, []byte("#!/bin/sh\nexec \"$"+tc.execEnv+"\" \"$@\"\n"), 0o755); err != nil {
				t.Fatal(err)
			}
			requireTalked(t, "next words", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "hello"}))
			if first := tc.await(s, "hi"); first != "hello" {
				t.Fatalf("first prompt after host recovery = %q, want hello", first)
			}
			mail := tc.await(s, "audited")
			if !strings.Contains(mail, "Audit after host loss.") && !strings.Contains(mail, "inbox") {
				t.Fatalf("after host recovery, chat got %q, want the returned peer message or inbox doorbell", mail)
			}
		})
	}
}
