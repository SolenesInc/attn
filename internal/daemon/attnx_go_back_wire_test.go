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

func (g *goingBack) attnxKnows(what, want string, backTo ...int64) {
	g.t.Helper()
	message := protocol.ChatSendMessage{Text: "recall"}
	for _, entry := range backTo {
		message.BackTo = protocol.Ptr(int(entry))
	}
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

func TestAnAttnxChatGoesBackAndBringsTheTurnsBackInOneSession(t *testing.T) {
	w, g := attnxChatThatGoesBack(t)
	for _, words := range []string{"first", "second", "third"} {
		g.attnxSays(protocol.ChatSendMessage{Text: words})
	}
	session := w.AwaitACPRead(fakeagent.AttnxOpen).Session

	g.attnxKnows("after going back", "first", g.find("second").Entry)
	rows := g.rows()
	requireRows(t, "after going back", rows, "user: first | assistant: you said: first | went_back: 2 | user: recall | assistant: I know: first")
	went := wentBack(t, rows)
	requireRows(t, "among the turns that left", g.aside(went.Entry), "user: second | assistant: you said: second | user: third | assistant: you said: third")
	if open := w.AwaitACPRead(fakeagent.AttnxOpen); open.Session != session {
		t.Fatalf("the chat went back into the file %s, want it to stay in %s, which has the provider's cache", open.Session, session)
	}
	reloadChat(t, g.app, string(g.session))
	g.attnxKnows("after going back and a new process", "first, recall")
	if got := g.attnxSays(protocol.ChatSendMessage{Text: "drop"}).Text; got != "you said: drop" {
		t.Fatalf("words that an attnx died before taking were answered %q after going back", got)
	}

	g.bringBack("bring-1", went.Entry)
	g.attnxKnows("after bringing the turns back", "first, second, third")
	g.attnxKnows("after going back in turns that came back", "first, second", g.find("third").Entry)
	g.attnxKnows("after going back to a turn from before the last go-back", "first", g.find("second").Entry)

	g.attnxKnows("after going back to the first message", "", g.find("first").Entry)
	g.attnxKnows("in the session that began there", "recall")
	g.bringBack("bring-2", wentBack(t, g.rows()).Entry)
	g.attnxKnows("after bringing back the turns from the first message on", "first, recall")
}

func TestAnAttnxChatThatWorksStopsAsItGoesBack(t *testing.T) {
	w, g := attnxChatThatGoesBack(t)
	g.attnxSays(protocol.ChatSendMessage{Text: "first"})
	held, _ := attnxChatFake().held(t)
	screen := watchChat(t, g.app, string(g.session), "screen-1", nil)
	requireTalked(t, "a send", g.send(protocol.ChatSendMessage{Text: held}))
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "call" })
	requireTalked(t, "going back", g.send(protocol.ChatSendMessage{Text: "recall", BackTo: protocol.Ptr(int(g.find(held).Entry))}))
	w.AwaitACPRead(fakeagent.AttnxStop)
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "I know: first" })
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
}

func TestAnAttnxChatThatGoesBackPastARunningCommandSaysOnceThatItWasInterrupted(t *testing.T) {
	_, g := attnxChatThatGoesBack(t)
	command, _ := leavesACommand(t, g.app, string(g.session), "command")
	mark := len(g.app.Log())
	requireTalked(t, "a send", g.send(protocol.ChatSendMessage{Text: "second"}))
	restsOnBackground(g.app, string(g.session), mark)
	g.attnxSays(protocol.ChatSendMessage{Text: "another way", BackTo: protocol.Ptr(int(g.find("second").Entry))})
	went := wentBack(t, g.rows())
	said := backTexts(append(g.rows(), g.aside(went.Entry)...))
	if strings.Count(said, command+" was interrupted") != 1 {
		t.Fatalf("after going back the chat says %q, want once that %q was interrupted", said, command)
	}
	g.bringBack("bring-1", went.Entry)
	g.attnxSays(protocol.ChatSendMessage{Text: "third"})
	said = backTexts(append(g.rows(), g.aside(went.Entry)...))
	if strings.Count(said, command+" was interrupted") != 1 {
		t.Fatalf("after bringing the turns back the chat says %q, want once that %q was interrupted", said, command)
	}
}

func TestAnAttnxChatThatWentBackStartsANewSessionOnceItsFileIsGone(t *testing.T) {
	_, g := attnxChatThatGoesBack(t)
	g.attnxSays(protocol.ChatSendMessage{Text: "first"})
	g.attnxSays(protocol.ChatSendMessage{Text: "second"})
	g.attnxKnows("after going back", "first", g.find("second").Entry)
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
	g.attnxSays(protocol.ChatSendMessage{Text: "another way", BackTo: protocol.Ptr(int(g.find("second").Entry))})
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
	claudeAnswers(protocol.ChatSendMessage{Text: "claude another way", BackTo: protocol.Ptr(int(g.find("claude again").Entry))})
	w.DropACPReads(fakeagent.AttnxOpen)
	g.pick(fakeagent.Attnx, terraInAttnx)
	g.attnxSays(protocol.ChatSendMessage{Text: "to a new session"})
	if now := w.AwaitACPRead(fakeagent.AttnxOpen).Session; now == old {
		t.Fatalf("attnx goes on in %s, want a new session, because the old one knows the turns that left", now)
	}
	g.attnxKnows("after going back to a message of its first session", "first, another way", g.find("third").Entry)
}

func TestAnAttnxChatWritesASummaryBesideItsConversation(t *testing.T) {
	w, g := attnxChatThatGoesBack(t)
	g.attnxSays(protocol.ChatSendMessage{Text: "first"})
	g.attnxSays(protocol.ChatSendMessage{Text: "second"})
	before := backTexts(g.rows())
	reloadChat(t, g.app, string(g.session))
	g.presses("note-1", "second")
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
	g.attnxSays(protocol.ChatSendMessage{Text: "another way", BackTo: protocol.Ptr(int(g.find("second").Entry)), Note: summary.Note})
	if read := w.AwaitACPRead(fakeagent.AttnxPrompt).Text; !strings.Contains(read, *summary.Note) || !strings.HasSuffix(read, "\n\nanother way") {
		t.Fatalf("after going back attnx read %q, want the summary and then the words", read)
	}
	g.attnxSays(protocol.ChatSendMessage{Text: "silent"})
	g.presses("note-2", "first")
	g.requireNoSummary("note-2", "attnx wrote no summary: The model gave no answer in words.")
	awaitUsageTokens(g.app, string(g.session), 4*15+2*fakeagent.AttnxBesideTokens)
}

func TestAnAttnxTooOldToGoBackIsGivenNoWordsAndTheChatGoesOnOnceItIsUpdated(t *testing.T) {
	w, g := attnxChatThatGoesBack(t)
	update := installOlderAttnx(t, w)
	reloadChat(t, g.app, string(g.session))
	g.attnxSays(protocol.ChatSendMessage{Text: "first"})
	g.attnxSays(protocol.ChatSendMessage{Text: "second"})
	if back := g.find("second").Back; back != nil {
		t.Fatalf("with an older attnx a message offers %+v, want no going back to it", back)
	}
	g.presses("older", "first")
	g.requireNoSummary("older", "this attnx is too old to write a summary, so it needs an update")
	update()
	reloadChat(t, g.app, string(g.session))
	g.attnxSays(protocol.ChatSendMessage{Text: "third"})
	g.attnxSays(protocol.ChatSendMessage{Text: "fourth"})
	fourth := g.find("fourth").Entry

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
	refused("going back", protocol.ChatSendMessage{Text: "another way", BackTo: protocol.Ptr(int(fourth))})
	update()
	g.attnxKnows("once it was updated", "first, second, third")
	update = installOlderAttnx(t, w)
	reloadChat(t, g.app, string(g.session))
	refused("going on after a go-back", protocol.ChatSendMessage{Text: "and now?"})
	update()
	g.attnxKnows("once it was updated again", "first, second, third, recall")
}
