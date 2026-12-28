package daemon_test

import (
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

type acpRunner interface {
	AwaitACPRead(method string) fakeagent.ACPRead
}

// acpReads sends words to a chat whose agent speaks ACP, and returns the prompt that the agent read once its run has ended.
func (g *goingBack) acpReads(w acpRunner, message protocol.ChatSendMessage) fakeagent.ACPRead {
	g.t.Helper()
	mark := len(g.app.Log())
	requireTalked(g.t, "sending "+message.Text, g.send(message))
	read := w.AwaitACPRead(acpPrompt)
	turnEnded(g.app, string(g.session), mark)
	return read
}

func acpChatThatGoesBack(t *testing.T, h fakeagent.Harness) (*world, *goingBack) {
	t.Helper()
	w := newWorld(t, h)
	if h == fakeagent.Pi {
		w.SignInToACP(fakeagent.PiACPAgentName)
	}
	app := w.App()
	session := acpChat(t, w, app, h, "")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	return w, newGoingBack(t, nil, app, session)
}

func requireACPRead(t *testing.T, what string, read fakeagent.ACPRead, words string, remembers ...string) {
	t.Helper()
	if !strings.HasSuffix(read.Text, words) || strings.Contains(strings.TrimSuffix(read.Text, words), "first") {
		t.Fatalf("%s the agent read %q, want the words %q and nothing retold", what, read.Text, words)
	}
	if !slices.Equal(read.Remembers, remembers) {
		t.Fatalf("%s the agent remembers %q before the prompt, want %q", what, read.Remembers, remembers)
	}
}

func TestABranchOfACodexChatReadsInstructionsAgainThatStayedOnTheOther(t *testing.T) {
	w, g := acpChatThatGoesBack(t, fakeagent.Codex)
	for _, words := range []string{"first", "second"} {
		g.acpReads(w, protocol.ChatSendMessage{Text: words})
	}
	setSetting(t, g.app, "surfaces_enabled", "true")
	g.acpReads(w, protocol.ChatSendMessage{Text: "third"})
	for _, words := range []string{"another way", "a third way"} {
		read := g.acpReads(w, g.from("first", words))
		if strings.Count(read.Text, "## Working with attn") != 1 || !strings.HasSuffix(read.Text, words) {
			t.Fatalf("with the prompt that carried the changed instructions on another branch, Codex read %q, want them in front of %q", read.Text, words)
		}
	}
}

func TestACodexChatDoesNotGoOnFromAPlaceThatACommandFollowedOnceCodexCutItThere(t *testing.T) {
	w, g := acpChatThatGoesBack(t, fakeagent.Codex)
	for _, words := range []string{"first", "second"} {
		g.acpReads(w, protocol.ChatSendMessage{Text: words})
	}
	g.acpReads(w, g.from("first", "/status"))
	g.acpReads(w, protocol.ChatSendMessage{Text: "third"})
	g.requireTree("after a command", "first after the start (No agent can go on from this message, so you can only read it.) | second after first (Codex no longer holds this branch, so you can only read it.) | /status after first | third after /status")
}

func TestABranchOfAnOpenCodeChatFromBeforeACompactionHasItsTurnsWhole(t *testing.T) {
	w, g := acpChatThatGoesBack(t, fakeagent.OpenCode)
	for _, words := range []string{"first", "/compact keep the fruits", "second"} {
		g.acpReads(w, protocol.ChatSendMessage{Text: words})
	}
	read := g.acpReads(w, g.from("first", "go on"))
	requireACPRead(t, "from before the compaction", read, "go on", "user: first", "assistant: you said: first")
}

func TestABranchOfPiStaysInItsSessionWhenTheChatPassesThroughAnotherAgentUnused(t *testing.T) {
	w := newWorld(t, fakeagent.Pi, fakeagent.Codex)
	w.SignInToACP(fakeagent.PiACPAgentName)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Pi, "")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	g := newGoingBack(t, nil, app, session)
	for _, words := range []string{"first", "second"} {
		g.acpReads(w, protocol.ChatSendMessage{Text: words})
	}
	g.acpReads(w, g.from("first", "another way"))
	g.acpReads(w, g.from("second", "third"))
	g.pick(fakeagent.Codex, "gpt-6.2-astra")
	g.pick(fakeagent.Pi, "")

	read := g.acpReads(w, protocol.ChatSendMessage{Text: "go on"})
	requireACPRead(t, "back in the session of the branch", read, "go on", "user: first", "assistant: you said: first", "user: second", "assistant: you said: second", "user: third", "assistant: you said: third")
}

func TestAChatThatStartsOverDoesNotGoOnInTheSessionItsAgentLost(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.OpenCode)
	g := newGoingBack(t, nil, app, session)
	for _, words := range []string{"first", "second", "forget"} {
		g.acpReads(s, protocol.ChatSendMessage{Text: words})
	}
	g.requireTree("while its agent has the session", "first after the start | second after first | forget after second")
	s.Stop()
	s.KillHarnessHosts()
	s.Start()
	g.app = s.App()
	testworld.AwaitSessionFromConnect(g.app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	g.acpReads(s, protocol.ChatSendMessage{Text: "are you there?"})
	g.requireTree("once its agent lost the session", "first after the start (No agent can go on from this message, so you can only read it.) | second after first (No agent can go on from this message, so you can only read it.) | forget after second (No agent can go on from this message, so you can only read it.) | are you there? after forget")
}
