package daemon_test

import (
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestFilesThatWereGoingBackAsTheDaemonDiedGoBackOnTheNextStartAndLaterWorkStays(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Claude)
	folder := newCheckoutFolder(t, s.Path("shop"))
	g := newGoingBack(t, s, app, session)
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	folder.write("a", "a, by the agent\n")
	folder.write("lib/b", "b, by the agent\n")
	folder.write("run.sh", "by the agent\n")
	folder.write("new", "by the agent\n")
	now := folder.files()
	back := protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, SessionID: g.session, RequestID: "back-1", Text: "another way", BackTo: protocol.Ptr(int(g.find("first").Entry)), RestoreFiles: protocol.Ptr(true)}

	s.Stop()
	s.StartCrashingAt(pausepoint.ChatGoingBack)
	g.app = s.App()
	g.app.Send(back)
	s.AwaitCrash()
	// As a daemon killed inside git's restore leaves it: one file is gone but not written, and one has not gone back yet.
	folder.remove("a")
	folder.write("lib/b", "b, by the agent\n")
	folder.write("run.sh", "by the user, after the crash\n")
	s.Start()
	g.app = s.App()
	s.HeadlessTask().Answer("two")
	testworld.AwaitSessionFromConnect(g.app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })

	files := folder.files()
	for name, want := range map[string]string{"a": "a\n", "lib/b": "b\n", "run.sh": "by the user, after the crash\n"} {
		if got := files[name]; got != "-rw-r--r-- "+want {
			t.Errorf("after the restart %s is %q, want %q", name, got, want)
		}
	}
	went := wentBack(t, g.rows())
	if went.Files == nil || *went.Files != 3 {
		t.Fatalf("the chat went back in row %+v, want it to say that 3 files did", went)
	}
	g.bringBack("bring-1", went.Entry)
	folder.requireFiles("after bringing the turns back", now)
}
