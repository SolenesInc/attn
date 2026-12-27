package daemon_test

import (
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestADelegationInARoleThatNamesClaudeChatStartsAChatOnTheBriefAndConfirmsItsFirstTurn(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "chat_agents_enabled", "true")
	roles := buildRole()
	roles.Roles[0].Choices[0].Selection = protocol.DelegationSelection{Harness: string(fakeagent.Codex), Kind: protocol.Ptr(protocol.SessionKindChat)}
	if saved := savePreferences(app, roles); !saved.Success {
		t.Fatalf("saving a role that names Claude in a chat: %s", protocol.Deref(saved.Error))
	}
	cwd := w.Path("api")
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	request := brief(cwd, "# Discount field\n\nImplement the discount field")
	request.Role = protocol.Ptr("build")
	result, err := cli.Delegate(request)
	if err != nil {
		t.Fatal(err)
	}
	if unconfirmed := protocol.Deref(result.FirstTurnUnconfirmed); unconfirmed != "" || result.FirstTurnAt == nil {
		t.Fatalf("the delegation answered first turn at %v with %q unconfirmed, want its first turn confirmed", protocol.Deref(result.FirstTurnAt), unconfirmed)
	}
	session := string(result.SessionID)
	if pane := app.Pane(session); pane.Kind != protocol.LayoutPaneKindChat || pane.RuntimeID != "" {
		t.Fatalf("the delegate shows in pane %+v, want a chat pane with no terminal", pane)
	}
	prompt := w.AwaitACPRead(acpPrompt).Text
	for _, want := range []string{"Role: Build", "Keep {{literal}} intact", `seed_show({seed: "` + result.SeedID + `"})`} {
		if !strings.Contains(prompt, want) {
			t.Errorf("the chat's first prompt lacks %q: %s", want, prompt)
		}
	}
	rows := idleRows(t, app, session, 0)
	if len(rows) != 2 || rows[0].Tag != "user" || rows[1].Tag != "assistant" {
		t.Fatalf("the delegate's chat holds %q, want the brief and its answer", rowTexts(rows))
	}

	shownSeed, err := cli.SeedShow(result.SessionID, result.SeedID)
	if err != nil {
		t.Fatalf("seed show %s: %v", result.SeedID, err)
	}
	if !shownSeed.Seed.Claimed || shownSeed.Seed.Tender == nil || protocol.Deref(shownSeed.Seed.Tender.SessionID) != result.SessionID {
		t.Fatalf("seed %s tended by live local chat = claimed=%v tender=%+v, want claimed with tender session %s", result.SeedID, shownSeed.Seed.Claimed, shownSeed.Seed.Tender, result.SessionID)
	}
	redelegate := brief(cwd, "")
	redelegate.SourceSessionID = protocol.Ptr(result.SessionID)
	redelegate.Assignment = protocol.DelegateAssignment{Kind: protocol.DelegateAssignmentKindSeed, SeedID: protocol.Ptr(result.SeedID)}
	redelegate.Role = protocol.Ptr("build")
	if _, err := cli.Delegate(redelegate); err == nil || !strings.Contains(err.Error(), "--handover") {
		t.Fatalf("re-delegating a seed tended by a live local chat without --handover = %v, want refusal naming --handover", err)
	}
	shownSession, err := cli.SessionShow(result.SessionID)
	if err != nil {
		t.Fatalf("session show %s: %v", session, err)
	}
	if verdict := shownSession.Reopen; verdict == nil || verdict.Reopenable || !strings.Contains(protocol.Deref(verdict.Reason), "focus it") {
		t.Fatalf("reopen verdict on live local chat = %+v, want focus-it refusal", verdict)
	}
	if reopened := reopenOverTheWebSocket(app, session); !reopened.Success || reopened.Result == nil || !protocol.Deref(reopened.Result.AlreadyRunning) {
		t.Fatalf("reopening a live local chat = %+v, want already_running", reopened)
	}
	if closed := closeFromApp(app, session); !closed.Accepted {
		t.Fatalf("closing the local chat: %s", protocol.Deref(closed.Error))
	}
	awaitClosed(app, session)
	afterClose, err := cli.SeedShow("", result.SeedID)
	if err != nil {
		t.Fatalf("seed show %s after chat close: %v", result.SeedID, err)
	}
	if afterClose.Seed.Claimed || (afterClose.Seed.Tender != nil && afterClose.Seed.Tender.SessionID != nil) {
		t.Fatalf("seed %s after chat close = claimed=%v tender=%+v, want unclaimed with no live session", result.SeedID, afterClose.Seed.Claimed, afterClose.Seed.Tender)
	}
}

// workingACPChat is a chat over ACP whose run holds at a gate until release, with a lead session to message it.
func workingACPChat(t *testing.T) (w *world, app *testworld.Peer, session string, release func()) {
	t.Helper()
	return acpChatHeldBy(t, "gate")
}

// acpChatHeldBy is workingACPChat on the scripted agent's command that holds a run at a fifo.
func acpChatHeldBy(t *testing.T, command string) (w *world, app *testworld.Peer, session string, release func()) {
	t.Helper()
	w = newWorld(t, fakeagent.Codex)
	app = w.App()
	registerSessions(t, w, w.Client(), "lead")
	gate := filepath.Join(t.TempDir(), "gate")
	if err := syscall.Mkfifo(gate, 0o600); err != nil {
		t.Fatal(err)
	}
	session = acpChat(t, w, app, fakeagent.Codex, command+" "+gate)
	w.AwaitACPRead(acpPrompt)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	return w, app, session, func() {
		f, err := os.OpenFile(gate, os.O_WRONLY, 0)
		if err != nil {
			t.Fatal(err)
		}
		f.Close()
	}
}

func TestASteerAnInterruptPassedByReachesClaudeInTheNextRun(t *testing.T) {
	fake := claudeChatFake()
	w := newWorld(t, fake.harness)
	app := w.App()
	cli := w.Client()
	registerSessions(t, w, cli, "lead")
	session := fake.idle(t, w, app)
	sendToChat(t, app, session, "words-1", "hold on")
	fake.prompted(t, w, session)
	const steer = "only the payment step"
	sendToChat(t, app, session, "words-2", steer)
	if got := w.AwaitClaudeWaiting(); got != steer {
		t.Fatalf("the working Claude read %q, want the steer", got)
	}
	if sent := sendPeerMessage(t, cli, "lead", session, "Stop: the branch moved.", "interrupt"); sent.Status != protocol.AgentMsgStatusInterrupted {
		t.Fatalf("an interrupt to a working chat = %+v, want interrupted", sent)
	}
	if got := fake.prompted(t, w, session); !strings.Contains(got, "the branch moved") {
		t.Fatalf("after the interrupt Claude took %q, want the message", got)
	}
	if got := w.AwaitClaudeWaiting(); got != steer {
		t.Fatalf("the interrupted Claude read %q next, want the steer the interrupt cancelled", got)
	}
}

func TestTheUsersWordsAnAgentPassesOnJoinTheRunOfAWorkingChat(t *testing.T) {
	w, _, session, _ := workingACPChat(t)
	sendPeerMessage(t, w.Client(), "lead", session, "do not push yet", "as_user")
	if got := w.AwaitACPRead(acpSteer).Text; got != "do not push yet" {
		t.Fatalf("the working agent was steered with %q, want the user's words", got)
	}
}

func TestAnAgentsMessageToAWorkingACPChatWaitsForItsRunUnlessItSteersOrInterrupts(t *testing.T) {
	const words = "Leave the migration for tonight."
	t.Run("taken as queue with no turn use", func(t *testing.T) {
		w, app, session, release := workingACPChat(t)
		cli := w.Client()
		sent := sendPeerMessage(t, cli, "lead", session, words)
		if sent.Status != protocol.AgentMsgStatusQueued {
			t.Fatalf("a message to a working chat = %+v, want queued: it waits for the run to end", sent)
		}
		if cancels, steers := w.ACPReadCount(acpCancel), w.ACPReadCount(acpSteer); cancels != 0 || steers != 0 {
			t.Fatalf("a message cancelled the chat's run %d times and steered it %d times, want the run left to end", cancels, steers)
		}
		release()
		if got := w.AwaitACPRead(acpPrompt).Text; !strings.Contains(got, words) && !strings.Contains(got, "inbox") {
			t.Fatalf("after its run the chat took %q, want the message", got)
		}
		testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
		if status := peerMessageStatus(t, cli, "lead", sent.MessageID); status.DeliveredAs != nil {
			t.Fatalf("the message's status = %+v, want no turn use: the chat took it after its run", status)
		}
	})

	t.Run("taken as steer into the run", func(t *testing.T) {
		w, app, session, release := workingACPChat(t)
		cli := w.Client()
		sent := sendPeerMessage(t, cli, "lead", session, words, "steer")
		if sent.Status != protocol.AgentMsgStatusSteered {
			t.Fatalf("a steer to a working chat = %+v, want steered", sent)
		}
		if got := w.AwaitACPRead(acpSteer).Text; !strings.Contains(got, words) {
			t.Fatalf("the working agent was steered with %q, want the message", got)
		}
		release()
		testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
		if prompts, cancels := w.ACPReadCount(acpPrompt), w.ACPReadCount(acpCancel); prompts != 1 || cancels != 0 {
			t.Fatalf("the steered chat took %d prompts and %d cancels, want its first prompt alone", prompts, cancels)
		}
		if status := peerMessageStatus(t, cli, "lead", sent.MessageID); protocol.Deref(status.DeliveredAs) != protocol.PeerTurnSteer {
			t.Fatalf("the steer's status = %+v, want delivered as a steer", status)
		}
	})

	t.Run("taken as interrupt ahead of the user's waiting words", func(t *testing.T) {
		w, app, session, _ := workingACPChat(t)
		cli := w.Client()
		const waiting = "then bump the cache TTL"
		requireTalked(t, "a send while the chat works", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: waiting, AfterTurn: protocol.Ptr(true)}))
		sent := sendPeerMessage(t, cli, "lead", session, words, "interrupt")
		if sent.Status != protocol.AgentMsgStatusInterrupted {
			t.Fatalf("an interrupt to a working chat = %+v, want interrupted", sent)
		}
		w.AwaitACPRead(acpCancel)
		if got := w.AwaitACPRead(acpPrompt).Text; !strings.Contains(got, words) || !strings.Contains(got, interruptOrigin) {
			t.Fatalf("after the cancel the chat took %q first, want the interrupt's message", got)
		}
		if got := w.AwaitACPRead(acpPrompt).Text; got != waiting {
			t.Fatalf("after the interrupt's run the chat took %q, want the user's waiting words", got)
		}
		testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
		if status := peerMessageStatus(t, cli, "lead", sent.MessageID); protocol.Deref(status.DeliveredAs) != protocol.PeerTurnInterrupt {
			t.Fatalf("the interrupt's status = %+v, want delivered as an interrupt", status)
		}
	})
}

func TestAnAgentsMessageTheUsersStopWithdrewFromAnACPChatGoesBackUnreadOnceAndReachesTheChatAfterTheirNextWords(t *testing.T) {
	w, app, session, _ := acpChatHeldBy(t, "deaf")
	cli := w.Client()
	chat := protocol.SessionID(session)
	sent := sendPeerMessage(t, cli, "lead", session, "New code logs through slog, not log.Printf.", "steer")
	if sent.Status != protocol.AgentMsgStatusSteered {
		t.Fatalf("a steer to a working chat = %+v, want steered", sent)
	}
	w.AwaitACPRead(acpSteer)

	settled := w.PauseAt(pausepoint.InboxRingSettled)
	stopping := len(app.Log())
	requireTalked(t, "stop", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: chat}))
	w.AwaitACPRead(acpCancel)
	testworld.AwaitSessionSince(app, stopping, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	settled.Await()
	settled.Release()
	requireTalked(t, "the same stop again", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: chat}))
	requireTalked(t, "another stop", talkToChat(app, "stop-2", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-2", SessionID: chat}))
	if status := peerMessageStatus(t, cli, "lead", sent.MessageID); status.ReadAt != nil || status.DeliveredAs != nil {
		t.Fatalf("the withdrawn message reads %+v, want it unread with no turn use", status)
	}

	later := sendAgentMessage(t, cli, "lead", session, "The TTL lives in config/cache.yaml.")
	if want := "or in " + harness.StopHold.String() + " at most"; !strings.Contains(later.Detail, want) {
		t.Fatalf("a message after the stop told its sender %q, want it to wait for the user's next words %s", later.Detail, want)
	}
	if got := w.ACPReadCount(acpPrompt); got != 1 {
		t.Fatalf("the stopped chat took %d prompts, want only its first", got)
	}

	requireTalked(t, "the user's next words", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: chat, Text: "carry on with the cache"}))
	if got := w.AwaitACPRead(acpPrompt).Text; got != "carry on with the cache" {
		t.Fatalf("after the stop the chat took %q first, want the user's next words", got)
	}
	got := w.AwaitACPRead(acpPrompt).Text
	if strings.Contains(got, "slog") {
		t.Fatalf("after the user's run the chat took %q, want a doorbell for the mail", got)
	}
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if n := w.ACPReadCount(acpPrompt); n != 3 {
		t.Fatalf("the chat took %d prompts, want its first, the user's words and one doorbell", n)
	}
}

func TestAChatStopHoldSurvivesDaemonRestartAndUnsentStartKeepsItsRingUnread(t *testing.T) {
	t.Run("stop-hold-survives-restart", func(t *testing.T) {
		w, app, session, _ := workingACPChat(t)
		chat := protocol.SessionID(session)
		stopping := len(app.Log())
		requireTalked(t, "stop", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: chat}))
		w.AwaitACPRead(acpCancel)
		testworld.AwaitSessionSince(app, stopping, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

		w.restart()
		app, cli := w.App(), w.Client()
		registerSessions(t, w, cli, "lead")
		testworld.AwaitSessionFromConnect(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

		later := sendAgentMessage(t, cli, "lead", session, "Hold this until the user speaks.")
		if want := "the user stopped the target; lands after the user's next prompt"; !strings.Contains(later.Detail, want) {
			t.Fatalf("after restart a message during stop hold got %q, want %q", later.Detail, want)
		}
		if got := w.ACPReadCount(acpPrompt); got != 1 {
			t.Fatalf("stopped chat after restart took %d prompts, want only its first", got)
		}
	})

	t.Run("unsent-start-keeps-ring-unread-and-delivers-once-fixed", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude)
		app, cli := w.App(), w.Client()
		registerSessions(t, w, cli, "lead")
		session := claudeChatFake().idle(t, w, app)

		handled := w.PassesOf(pausepoint.ChatAgentEndHandled)
		w.awaitArmed(harness.ChatIdleTimer)
		w.advance(15 * time.Minute)
		<-handled

		gone := filepath.Join(t.TempDir(), "missing-claude")
		if err := fakeagent.WriteExecutable(gone, []byte("#!/bin/sh\n"), 0o755); err != nil {
			t.Fatal(err)
		}
		setSetting(t, app, "claude_chat_executable", gone)
		if err := os.Remove(gone); err != nil {
			t.Fatal(err)
		}

		sent := sendPeerMessage(t, cli, "lead", session, "Check the release notes.")
		if sent.Status != protocol.AgentMsgStatusQueued {
			t.Fatalf("peer message when claude binary is missing = %+v, want queued", sent)
		}
		if status := peerMessageStatus(t, cli, "lead", sent.MessageID); status.ReadAt != nil {
			t.Fatalf("peer message when claude binary is missing was marked read: %+v", status)
		}

		setSetting(t, app, "claude_chat_executable", "")
		sendToChat(t, app, session, "words-1", "hello")
		first := w.HeadlessTask()
		first.Answer("hi")
		mail := w.HeadlessTask()
		if !strings.Contains(mail.Prompt, "Check the release notes.") && !strings.Contains(mail.Prompt, "inbox") {
			t.Fatalf("after fixing claude binary, chat got %q, want the unread peer message or inbox doorbell", mail.Prompt)
		}
		mail.Answer("checked")
	})

	t.Run("async-refused-start-returns-ring-unread-without-spinning", func(t *testing.T) {
		for _, tc := range []struct {
			name    string
			harness fakeagent.Harness
			setting string
			execEnv string
			ready   func(*testing.T, *world, *testworld.Peer) string
			await   func(*testing.T, *world, string) string
		}{
			{
				name:    "claude",
				harness: fakeagent.Claude,
				setting: "claude_chat_executable",
				execEnv: "ATTN_CLAUDE_EXECUTABLE",
				ready: func(t *testing.T, w *world, app *testworld.Peer) string {
					session := claudeChatFake().idle(t, w, app)
					mark := sendToChat(t, app, session, "init-1", "hi")
					w.HeadlessTask().Answer("ok")
					turnEnded(app, session, mark)
					return session
				},
				await: func(_ *testing.T, w *world, reply string) string {
					task := w.HeadlessTask()
					task.Answer(reply)
					return task.Prompt
				},
			},
			{
				name:    "acp",
				harness: fakeagent.Codex,
				setting: "codex_chat_executable",
				execEnv: "ATTN_CODEX_CHAT_EXECUTABLE",
				ready: func(t *testing.T, w *world, app *testworld.Peer) string {
					session := acpChat(t, w, app, fakeagent.Codex, "hi")
					w.AwaitACPRead(acpPrompt)
					idleRows(t, app, session, 0)
					return session
				},
				await: func(_ *testing.T, w *world, _ string) string {
					return w.AwaitACPRead(acpPrompt).Text
				},
			},
		} {
			for _, exitCase := range []struct {
				name   string
				script string
			}{
				{name: "exit-1", script: "echo 'broken binary' >&2\nexit 1\n"},
				{name: "exit-0", script: "exit 0\n"},
			} {
				t.Run(tc.name+"/"+exitCase.name, func(t *testing.T) {
					w := newWorld(t, tc.harness)
					app, cli := w.App(), w.Client()
					registerSessions(t, w, cli, "lead")
					session := tc.ready(t, w, app)

					handled := w.PassesOf(pausepoint.ChatAgentEndHandled)
					spawnsPath := filepath.Join(t.TempDir(), "spawns")
					broken := filepath.Join(t.TempDir(), "broken-"+tc.name)
					brokenScript := "#!/bin/sh\nprintf 'x\\n' >> '" + spawnsPath + "'\n" + exitCase.script
					if err := fakeagent.WriteExecutable(broken, []byte(brokenScript), 0o755); err != nil {
						t.Fatal(err)
					}
					setSetting(t, app, tc.setting, broken)
					<-handled

					settled := w.PauseAt(pausepoint.InboxRingSettled)
					sent := sendPeerMessage(t, cli, "lead", session, "Audit the migration.")
					settled.Await()
					settled.Release()
					<-handled

					if status := peerMessageStatus(t, cli, "lead", sent.MessageID); status.ReadAt != nil {
						t.Fatalf("peer message after agent exited before init was still marked read: %+v", status)
					}
					second := sendPeerMessage(t, cli, "lead", session, "Second audit.")
					if second.Status != protocol.AgentMsgStatusQueued {
						t.Fatalf("second peer message after start refusal = %+v, want queued without spinning", second)
					}
					if status := peerMessageStatus(t, cli, "lead", second.MessageID); status.ReadAt != nil {
						t.Fatalf("second peer message after start refusal was marked read: %+v", status)
					}
					rawSpawns, err := os.ReadFile(spawnsPath)
					if err != nil {
						t.Fatalf("read spawn count: %v", err)
					}
					if got := len(strings.Split(strings.TrimSpace(string(rawSpawns)), "\n")); got != 1 {
						t.Fatalf("broken %s binary spawned %d times, want 1", tc.name, got)
					}

					sendToChat(t, app, session, "fail-1", "try broken")
					<-handled
					rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
					sawFailedUser := false
					for i, r := range rows {
						if r.Tag == "user" && r.Text == "try broken" && i+1 < len(rows) && rows[i+1].Tag == "end" && rows[i+1].Outcome == "failed" {
							sawFailedUser = true
						}
					}
					if !sawFailedUser {
						t.Fatalf("rows after user prompt hit broken %s binary = %+v, want user row followed by failed end row", tc.name, rows)
					}

					if err := fakeagent.WriteExecutable(broken, []byte("#!/bin/sh\nexec \"$"+tc.execEnv+"\" \"$@\"\n"), 0o755); err != nil {
						t.Fatal(err)
					}
					sendToChat(t, app, session, "words-1", "hello")
					if first := tc.await(t, w, "hi"); first != "hello" {
						t.Fatalf("first prompt after repair = %q, want hello", first)
					}
					mail := tc.await(t, w, "audited")
					if !strings.Contains(mail, "Audit the migration.") && !strings.Contains(mail, "inbox") {
						t.Fatalf("after fixing broken %s binary, chat got %q, want the returned peer message or inbox doorbell", tc.name, mail)
					}
				})
			}
		}
	})
}
