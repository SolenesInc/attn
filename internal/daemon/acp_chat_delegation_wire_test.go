package daemon_test

import (
	"cmp"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestADelegationInARoleThatNamesClaudeChatStartsAChatOnTheBriefAndConfirmsItsFirstTurn(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "chat_agents_enabled", "true")
	roles := buildRole()
	roles.Roles[0].Choices[0].Selection = protocol.DelegationSelection{Harness: string(fakeagent.Claude), Kind: protocol.Ptr(protocol.SessionKindChat)}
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
}

// workingACPChat is a chat over ACP whose run holds at a gate until release, with a lead session to message it.
func workingACPChat(t *testing.T) (w *world, app *testworld.Peer, session string, release func()) {
	t.Helper()
	w = newWorld(t, fakeagent.Claude)
	app = w.App()
	registerSessions(t, w, w.Client(), "lead")
	gate := filepath.Join(t.TempDir(), "gate")
	if err := syscall.Mkfifo(gate, 0o600); err != nil {
		t.Fatal(err)
	}
	session = acpChat(t, w, app, fakeagent.Claude, "gate "+gate)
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

func TestAnAgentsMessageToAWorkingACPChatWaitsForItsRunUnlessItInterrupts(t *testing.T) {
	const words = "Leave the migration for tonight."
	for _, tc := range []struct {
		flag string
		want protocol.AgentMsgStatus
	}{{"", protocol.AgentMsgStatusQueued}, {"steer", protocol.AgentMsgStatusNotified}} {
		flag := tc.flag
		t.Run("taken as queue with "+cmp.Or(flag, "no turn use"), func(t *testing.T) {
			w, app, session, release := workingACPChat(t)
			cli := w.Client()
			var flags []string
			if flag != "" {
				flags = append(flags, flag)
			}
			sent := sendPeerMessage(t, cli, "lead", session, words, flags...)
			if sent.Status != tc.want {
				t.Fatalf("a message with %q to a working chat = %+v, want %s: it waits for the run to end", flag, sent, tc.want)
			}
			if got := w.ACPReadCount(acpCancel); got != 0 {
				t.Fatalf("a message with %q cancelled the chat's run %d times, want the run left to end", flag, got)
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
	}

	t.Run("taken as interrupt ahead of the user's waiting words", func(t *testing.T) {
		w, app, session, _ := workingACPChat(t)
		cli := w.Client()
		const waiting = "then bump the cache TTL"
		requireTalked(t, "a send while the chat works", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: waiting}))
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

func TestAnAgentsInterruptStopsWorkAnACPChatsAgentStartedByItselfAheadOfWordsThatWaited(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "lead")
	later := filepath.Join(t.TempDir(), "later")
	if err := syscall.Mkfifo(later, 0o600); err != nil {
		t.Fatal(err)
	}
	session := acpChat(t, w, app, fakeagent.Claude, "later "+later)
	watchChat(t, app, session, "screen-1", nil).awaitRow(func(r chatRow) bool { return r.Tag == "call" })
	w.AwaitACPRead(acpPrompt)

	requireTalked(t, "a send while the agent works by itself", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "next"}))
	const words = "Leave the migration for tonight."
	sent := sendPeerMessage(t, cli, "lead", session, words, "interrupt")
	if sent.Status != protocol.AgentMsgStatusInterrupted {
		t.Fatalf("an interrupt while the agent works by itself = %+v, want it interrupted: the agent's own work is a run it stops", sent)
	}
	w.AwaitACPRead(acpCancel)
	if got := w.AwaitACPRead(acpPrompt).Text; !strings.Contains(got, words) {
		t.Fatalf("after the cancel the chat took %q first, want the interrupt's message", got)
	}
	if got := w.AwaitACPRead(acpPrompt).Text; got != "next" {
		t.Fatalf("after the interrupt the chat took %q, want the words that waited", got)
	}
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if status := peerMessageStatus(t, cli, "lead", sent.MessageID); protocol.Deref(status.DeliveredAs) != protocol.PeerTurnInterrupt {
		t.Fatalf("the interrupt's status = %+v, want it delivered as an interrupt", status)
	}
}

func TestAnAgentsMessageTheUsersStopWithdrewFromAnACPChatGoesBackUnreadOnceAndReachesTheChatAfterTheirNextWords(t *testing.T) {
	w, app, session, _ := workingACPChat(t)
	cli := w.Client()
	chat := protocol.SessionID(session)
	sent := sendPeerMessage(t, cli, "lead", session, "New code logs through slog, not log.Printf.", "steer")
	if sent.Status != protocol.AgentMsgStatusNotified {
		t.Fatalf("a steer to a working chat = %+v, want it notified for after the run", sent)
	}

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
