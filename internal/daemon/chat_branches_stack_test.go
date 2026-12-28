package daemon_test

import (
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// diesAt has the daemon die at that point of the send, and starts it again.
func (g *goingBack) diesAt(s *testworld.Stack, point string, send protocol.ChatSendMessage) {
	g.t.Helper()
	s.Stop()
	s.StartCrashingAt(point)
	g.app = s.App()
	send.Cmd, send.SessionID = protocol.CmdChatSend, g.session
	if send.RequestID == "" {
		send.RequestID = uuid.NewString()
	}
	g.app.Send(send)
	s.AwaitCrash()
	s.Start()
	g.app = s.App()
}

func (g *goingBack) rests() {
	g.t.Helper()
	testworld.AwaitSessionFromConnect(g.app, string(g.session), func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
}

func TestAChatWhoseDaemonDiesAsABranchBeginsHasThatBranchOnceWithItsFiles(t *testing.T) {
	for _, point := range []string{pausepoint.ChatGoingBack, pausepoint.ChatWentBack} {
		t.Run(point, func(t *testing.T) {
			inSessions(t)
			s, app, session := acpChatStack(t, fakeagent.Claude)
			folder := newCheckoutFolder(t, s.Path("shop"))
			g := newGoingBack(t, s, app, session)
			g.says(protocol.ChatSendMessage{Text: "first"}, "one")
			folder.write("a", "a, by the first run\n")
			atFirst := folder.files()
			g.says(protocol.ChatSendMessage{Text: "second"}, "two")
			folder.write("a", "a, by the second run\n")
			folder.write("new", "new\n")
			atSecond := folder.files()

			branch := g.from("first", "another way")
			branch.RequestID, branch.RestoreFiles = "branch-1", new(true)
			g.diesAt(s, point, branch)
			task := s.HeadlessTask()
			requireRemembers(t, "after the restart", task, "user: first", "assistant: one")
			requireTalked(t, "the same send again", g.send(branch))
			folder.requireFiles("after the restart", atFirst)
			task.Answer("three")
			g.rests()
			requireRows(t, "after the restart", g.rows(), "user: first | assistant: one | user: another way | assistant: three")
			g.requireTree("after the restart", "first after the start | second after first | another way after first")
			if row := g.find("another way"); row.Restored == nil || row.Restored.Changes != 2 {
				t.Fatalf("after the restart the message that took the files back is %+v, want 2 changes", row)
			}

			left := g.from("second", "and now?")
			left.RequestID, left.RestoreFiles = "branch-2", new(true)
			g.diesAt(s, point, left)
			task = s.HeadlessTask()
			requireRemembers(t, "on the branch that was left", task, "user: first", "assistant: one", "user: second", "assistant: two")
			folder.requireFiles("on the branch that was left", atSecond)
			task.Answer("four")
			g.rests()
			g.requireTree("at last", "first after the start | second after first | another way after first | and now? after second")
		})
	}
}

func TestAnACPChatWhoseDaemonDiesOnceItsSessionMovedToAnotherBranchHasThatBranchOnce(t *testing.T) {
	for _, h := range []fakeagent.Harness{fakeagent.Codex, fakeagent.OpenCode, fakeagent.Pi} {
		t.Run(string(h), func(t *testing.T) {
			inSessions(t)
			s := testworld.NewStack(t, testworld.WithAgents(h))
			if h == fakeagent.Pi {
				s.SignInToACP(fakeagent.PiACPAgentName)
			}
			s.Start()
			app := s.App()
			turnChatsOn(t, app, h)
			session := s.Spawn(app, h, s.Path("shop"), inChat)
			testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
			g := newGoingBack(t, nil, app, session)
			for _, words := range []string{"first", "second", "third"} {
				g.acpReads(s, protocol.ChatSendMessage{Text: words})
			}

			g.diesAt(s, pausepoint.ChatGoingBack, g.from("first", "another way"))
			requireACPRead(t, "after the restart", s.AwaitACPRead(acpPrompt), "another way", "user: first", "assistant: you said: first")
			g.rests()
			requireRows(t, "after the restart", g.rows(), "user: first | assistant: you said: first | user: another way | assistant: you said: another way")
			requireRows(t, "on the branch that was left", g.branch("third"), "user: first | assistant: you said: first | user: second | assistant: you said: second | user: third | assistant: you said: third")
			if h == fakeagent.Codex {
				return
			}

			g.diesAt(s, pausepoint.ChatGoingBack, g.from("second", "third again"))
			requireACPRead(t, "in the middle of the branch that was left", s.AwaitACPRead(acpPrompt), "third again", "user: first", "assistant: you said: first", "user: second", "assistant: you said: second")
			g.rests()
			read := g.acpReads(s, g.from("third", "still here"))
			requireACPRead(t, "at the end of that branch", read, "still here", "user: first", "assistant: you said: first", "user: second", "assistant: you said: second", "user: third", "assistant: you said: third")
			read = g.acpReads(s, g.from("another way", "on we go"))
			requireACPRead(t, "on the other branch", read, "on we go", "user: first", "assistant: you said: first", "user: another way", "assistant: you said: another way")
		})
	}
}
