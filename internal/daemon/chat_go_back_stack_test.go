package daemon_test

import (
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAChatWhoseDaemonDiesAsItGoesBackHasGoneBackOnceAndSentItsWordsOnce(t *testing.T) {
	t.Parallel()
	for _, point := range []string{pausepoint.ChatGoingBack, pausepoint.ChatWentBack} {
		t.Run(point, func(t *testing.T) {
			t.Parallel()
			s, app, session := acpChatStack(t, fakeagent.Claude)
			g := newGoingBack(t, s, app, session)
			g.says(protocol.ChatSendMessage{Text: "first"}, "one")
			g.says(protocol.ChatSendMessage{Text: "second"}, "two")
			back := protocol.ChatSendMessage{RequestID: "back-1", Text: "another way", BackTo: protocol.Ptr(int(g.find("second").Entry))}

			s.Stop()
			s.StartCrashingAt(point)
			g.app = s.App()
			back.Cmd, back.SessionID = protocol.CmdChatSend, g.session
			g.app.Send(back)
			s.AwaitCrash()
			s.Start()
			g.app = s.App()

			task := s.HeadlessTask()
			if task.Prompt != "another way" {
				t.Fatalf("after the restart Claude read %q, want the words that took the chat back", task.Prompt)
			}
			requireRemembers(t, "after the restart", task, "user: first", "assistant: one")
			requireTalked(t, "the same send again", g.send(back))
			task.Answer("four")
			testworld.AwaitSessionFromConnect(g.app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
			rows := g.rows()
			requireRows(t, "after the restart", rows, "user: first | assistant: one | went_back: 1 | user: another way | assistant: four")
			requireRows(t, "among the turns that left", g.aside(wentBack(t, rows).Entry), "user: second | assistant: two")

			task = g.says(protocol.ChatSendMessage{Text: "go on"}, "five")
			requireRemembers(t, "with the next words", task, "user: first", "assistant: one", "user: another way", "assistant: four")
			g.bringBack("bring-1", wentBack(t, rows).Entry)
			requireRows(t, "after bringing the turns back", g.rows(), "user: first | assistant: one | user: second | assistant: two | went_back: 2")
		})
	}
}
