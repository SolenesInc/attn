package daemon_test

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
)

func attnxChatThatGoesBack(t *testing.T) (*world, *goingBack) {
	t.Helper()
	w, app, session := attnxChat(t)
	return w, newGoingBack(t, w, app, session)
}

// attnxSays sends words to an attnx chat and returns the last row of the chat once their run has ended.
func (g *goingBack) attnxSays(message protocol.ChatSendMessage) chatRow {
	g.t.Helper()
	mark := len(g.app.Log())
	requireTalked(g.t, "sending "+message.Text, g.send(message))
	turnEnded(g.app, string(g.session), mark)
	rows := g.rows()
	return rows[len(rows)-1]
}

func (g *goingBack) attnxKnows(what, want string, message protocol.ChatSendMessage) {
	g.t.Helper()
	if got := g.attnxSays(message).Text; got != "I know: "+want {
		g.t.Fatalf("%s attnx said %q, want it to know %q", what, got, want)
	}
}

// installOlderAttnx puts an attnx in place that knows one conversation in each session, until the returned function runs.
func installOlderAttnx(t *testing.T, w *world) (update func()) {
	t.Helper()
	older := filepath.Join(w.Dir, "bin", "attnx-older")
	if err := os.WriteFile(older, nil, 0o600); err != nil {
		t.Fatal(err)
	}
	return func() {
		if err := os.Remove(older); err != nil {
			t.Fatal(err)
		}
	}
}

func TestAnAttnxChatThatLeavesARunningCommandSaysOnceThatItWasInterrupted(t *testing.T) {
	_, g := attnxChatThatGoesBack(t)
	command, _ := leavesACommand(t, g.app, string(g.session), "command")
	began := g.tree()[0].Said
	mark := len(g.app.Log())
	requireTalked(t, "a send", g.send(protocol.ChatSendMessage{Text: "second"}))
	restsOnBackground(g.app, string(g.session), mark)
	requireSaidOnce := func(when string) {
		t.Helper()
		said := map[int64]string{}
		for _, row := range append(g.rows(), append(g.branch("second"), g.branch("another way")...)...) {
			said[row.Entry] = row.Text
		}
		times := 0
		for _, text := range said {
			times += strings.Count(text, "Stopped in the background: "+command)
		}
		if times != 1 {
			t.Fatalf("%s the branches say %v, want once that %q was interrupted", when, said, command)
		}
	}
	g.attnxSays(g.from(began, "another way"))
	requireSaidOnce("on a new branch")
	g.attnxSays(g.from("second", "third"))
	requireSaidOnce("on the branch that was left")
}

func TestAnAttnxChatThatWentBackStartsANewSessionOnceItsFileIsGone(t *testing.T) {
	_, g := attnxChatThatGoesBack(t)
	g.attnxSays(protocol.ChatSendMessage{Text: "first"})
	g.attnxSays(protocol.ChatSendMessage{Text: "second"})
	g.attnxKnows("on a new branch", "first", g.from("first", "recall"))
	screen := watchChat(t, g.app, string(g.session), "screen-1", nil)
	requireTalked(t, "a send", g.send(protocol.ChatSendMessage{Text: "lose"}))
	screen.awaitRow(func(r chatRow) bool { return r.Event == "reset" })
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	if got := g.attnxSays(protocol.ChatSendMessage{Text: "and now?"}); !strings.HasSuffix(got.Text, "and now?") {
		t.Fatalf("after its file was gone the chat ended in %+v, want an answer", got)
	}
}

func TestAnAttnxChatGoesBackIntoTheSessionFileThatTheMessageWasIn(t *testing.T) {
	w := newWorld(t, fakeagent.Attnx, fakeagent.Claude)
	app := w.App()
	g := newGoingBack(t, w, app, attnxChatFake().idle(t, w, app))
	g.attnxSays(protocol.ChatSendMessage{Text: "first"})
	g.attnxSays(protocol.ChatSendMessage{Text: "second"})
	g.attnxSays(g.from("first", "another way"))
	g.attnxSays(protocol.ChatSendMessage{Text: "third"})
	g.pick(fakeagent.Claude, "claude-sonnet-fake")
	claudeAnswers := func(message protocol.ChatSendMessage) {
		t.Helper()
		mark := len(app.Log())
		requireTalked(t, "words for Claude", g.send(message))
		w.HeadlessTask().Answer("yes")
		turnEnded(app, string(g.session), mark)
	}
	claudeAnswers(protocol.ChatSendMessage{Text: "to claude"})
	claudeAnswers(protocol.ChatSendMessage{Text: "claude again"})
	w.DropACPReads(fakeagent.AttnxOpen)
	g.pick(fakeagent.Attnx, terraInAttnx)
	g.attnxSays(protocol.ChatSendMessage{Text: "to attnx"})
	old := w.AwaitACPRead(fakeagent.AttnxOpen).Session
	g.pick(fakeagent.Claude, "claude-sonnet-fake")
	claudeAnswers(g.from("to claude", "claude another way"))
	w.DropACPReads(fakeagent.AttnxOpen)
	g.pick(fakeagent.Attnx, terraInAttnx)
	g.attnxSays(protocol.ChatSendMessage{Text: "to a new session"})
	if now := w.AwaitACPRead(fakeagent.AttnxOpen).Session; now == old {
		t.Fatalf("attnx goes on in %s, want a new session, because the old one knows the other branch", now)
	}
	g.attnxKnows("from a message of its first session", "first, another way", g.from("another way", "recall"))
}

func TestAnAttnxChatWritesASummaryBesideItsConversation(t *testing.T) {
	w, g := attnxChatThatGoesBack(t)
	g.attnxSays(protocol.ChatSendMessage{Text: "first"})
	g.attnxSays(protocol.ChatSendMessage{Text: "second"})
	before := backTexts(g.rows())
	reloadChat(t, g.app, string(g.session))
	g.presses("note-1", "first")
	if question := w.AwaitACPRead(fakeagent.AttnxBeside).Text; !strings.Contains(question, "my last message") {
		t.Fatalf("attnx was asked %q, want a summary of the last message", question)
	}
	summary := g.result("note-1")
	awaitUsageTokens(g.app, string(g.session), 2*15+fakeagent.AttnxBesideTokens)
	if protocol.Deref(summary.Note) != "The user said first, second" {
		t.Fatalf("the summary came as %+v, want what attnx's conversation holds", summary)
	}
	requireRows(t, "after the summary", g.rows(), before)

	w.DropACPReads(fakeagent.AttnxPrompt)
	branch := g.from("first", "another way")
	branch.Note = summary.Note
	g.attnxSays(branch)
	if read := w.AwaitACPRead(fakeagent.AttnxPrompt).Text; !strings.Contains(read, *summary.Note) || !strings.HasSuffix(read, "\n\nanother way") {
		t.Fatalf("on the new branch attnx read %q, want the summary and then the words", read)
	}
	g.attnxSays(protocol.ChatSendMessage{Text: "silent"})
	g.presses("note-2", "first")
	g.requireNoSummary("note-2", "attnx wrote no summary: The model gave no answer in words.")
	awaitUsageTokens(g.app, string(g.session), 4*15+2*fakeagent.AttnxBesideTokens)
}

func TestAnAttnxTooOldForBranchesIsGivenNoWordsAndTheChatGoesOnOnceItIsUpdated(t *testing.T) {
	w, g := attnxChatThatGoesBack(t)
	update := installOlderAttnx(t, w)
	reloadChat(t, g.app, string(g.session))
	g.attnxSays(protocol.ChatSendMessage{Text: "first"})
	g.attnxSays(protocol.ChatSendMessage{Text: "second"})
	g.requireTree("with an older attnx", "first after the start (No agent can go on from this message, so you can only read it.) | second after first")
	g.presses("older", "")
	g.requireNoSummary("older", "this attnx is too old to write a summary, so it needs an update")
	update()
	reloadChat(t, g.app, string(g.session))
	g.attnxSays(protocol.ChatSendMessage{Text: "third"})
	g.attnxSays(protocol.ChatSendMessage{Text: "fourth"})

	refused := func(what string, message protocol.ChatSendMessage) {
		t.Helper()
		prompts := w.ACPReadCount(fakeagent.AttnxPrompt)
		if end := g.attnxSays(message); !strings.Contains(protocol.Deref(end.failed().Details), "too old") {
			t.Fatalf("%s ended in %+v, want it to say that attnx is too old", what, end)
		}
		if got := w.ACPReadCount(fakeagent.AttnxPrompt); got != prompts {
			t.Fatalf("%s gave the older attnx the words, which it would answer in the wrong conversation", what)
		}
	}
	update = installOlderAttnx(t, w)
	refused("a branch", g.from("third", "another way"))
	update()
	g.attnxKnows("once it was updated", "first, second, third", protocol.ChatSendMessage{Text: "recall"})
	update = installOlderAttnx(t, w)
	reloadChat(t, g.app, string(g.session))
	refused("going on in a branch", protocol.ChatSendMessage{Text: "and now?"})
	update()
	g.attnxKnows("once it was updated again", "first, second, third, recall", protocol.ChatSendMessage{Text: "recall"})
}
