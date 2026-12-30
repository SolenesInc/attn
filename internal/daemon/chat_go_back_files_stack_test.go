package daemon_test

import (
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
)

func TestFilesThatWereGoingBackAsTheDaemonDiedGoBackOnTheNextStartAndLaterWorkStays(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.Claude)
	folder := newCheckoutFolder(t, s.Path("shop"))
	g := newGoingBack(t, s, app, session)
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	folder.write("a", "a, by the agent\n")
	folder.write("lib/b", "b, by the agent\n")
	folder.write("run.sh", "by the agent\n")
	folder.write("new", "by the agent\n")
	now := folder.files()
	branch := g.from("first", "another way")
	branch.Cmd, branch.SessionID, branch.RequestID, branch.RestoreFiles = protocol.CmdChatSend, g.session, "back-1", new(true)

	s.Stop()
	s.StartCrashingAt(pausepoint.ChatFilesWentBack)
	g.app = s.App()
	g.app.Send(branch)
	s.AwaitCrash()
	// As a daemon killed inside git's restore leaves it: one file is gone but not written, and one has not gone back yet.
	folder.remove("a")
	folder.write("lib/b", "b, by the agent\n")
	folder.write("run.sh", "by the user, after the crash\n")
	s.Start()
	g.app = s.App()
	s.HeadlessTask().Answer("three")
	g.restsOn("three")

	files := folder.files()
	for name, want := range map[string]string{"a": "a\n", "lib/b": "b\n", "run.sh": "by the user, after the crash\n"} {
		if got := files[name]; got != "-rw-r--r-- "+want {
			t.Errorf("after the restart %s is %q, want %q", name, got, want)
		}
	}
	g.requireRestored("another way", 3)
	g.withFiles("second", "and now?", "four")
	folder.requireFiles("on the branch that was left", now)
}
