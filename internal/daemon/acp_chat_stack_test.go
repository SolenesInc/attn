package daemon_test

import (
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/acp"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func acpChatStack(t *testing.T) (*testworld.Stack, *testworld.Peer, string) {
	t.Helper()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.ClaudeChat))
	s.Start()
	app := s.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	session := s.Spawn(app, fakeagent.ClaudeChat, s.Path("shop"))
	testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	return s, app, session
}

func TestAChatsTurnRunsOnThroughADaemonKilledInItAndEachRowShowsOnce(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t)
	held, release := acpChatFake(fakeagent.ClaudeChat).held(t)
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
	s, app, session := acpChatStack(t)
	held, _ := acpChatFake(fakeagent.ClaudeChat).held(t)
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
	s, app, session := acpChatStack(t)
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
	s, app, session := acpChatStack(t)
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
