package daemon_test

import (
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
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

func (g *goingBack) acpBackTo(w acpRunner, words, instead string) fakeagent.ACPRead {
	g.t.Helper()
	return g.acpReads(w, protocol.ChatSendMessage{Text: instead, BackTo: protocol.Ptr(int(g.find(words).Entry))})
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

func TestAChatOfAnAgentThatSpeaksACPGoesBackInTheAgentsOwnMemory(t *testing.T) {
	for _, h := range []fakeagent.Harness{fakeagent.Codex, fakeagent.OpenCode, fakeagent.Pi} {
		t.Run(string(h), func(t *testing.T) {
			w, g := acpChatThatGoesBack(t, h)
			returns := h != fakeagent.Codex
			for _, words := range []string{"first", "second", "third"} {
				g.acpReads(w, protocol.ChatSendMessage{Text: words})
			}
			for _, words := range []string{"first", "second", "third"} {
				if back := g.find(words).Back; back == nil || back.BringsBack != returns {
					t.Fatalf("the row of %q offers %+v, want going back, with turns that can return: %t", words, back, returns)
				}
			}

			read := g.acpBackTo(w, "second", "another way")
			requireACPRead(t, "after going back", read, "another way", "user: first", "assistant: you said: first")
			rows := g.rows()
			requireRows(t, "after going back", rows, "user: first | assistant: you said: first | went_back: 2 | user: another way | assistant: you said: another way")
			went := wentBack(t, rows)
			if went.BringsBack != returns {
				t.Fatalf("the chat went back in row %+v, want turns that can return: %t", went, returns)
			}
			requireRows(t, "among the turns that left", g.aside(went.Entry), "user: second | assistant: you said: second | user: third | assistant: you said: third")

			read = g.acpBackTo(w, "another way", "a third way")
			requireACPRead(t, "after going back to the same place again", read, "a third way", "user: first", "assistant: you said: first")
			went = wentBack(t, g.rows())
			if !returns {
				bring := protocol.ChatBringBackMessage{Cmd: protocol.CmdChatBringBack, RequestID: "bring-1", SessionID: g.session, GoBack: int(went.Entry)}
				if r := talkToChat(g.app, "bring-1", bring); r.Success || protocol.Deref(r.Error) != "those turns cannot be brought back" {
					t.Fatalf("bringing Codex's turns back answered %+v, want a refusal", r)
				}
				return
			}

			g.bringBack("bring-1", went.Entry)
			read = g.acpReads(w, protocol.ChatSendMessage{Text: "and now?"})
			requireACPRead(t, "after bringing the turns back", read, "and now?", "user: first", "assistant: you said: first", "user: second", "assistant: you said: second", "user: third", "assistant: you said: third")
			read = g.acpBackTo(w, "third", "third again")
			requireACPRead(t, "after going back among turns that came back", read, "third again", "user: first", "assistant: you said: first", "user: second", "assistant: you said: second")
			g.bringBack("bring-2", went.Entry)
			read = g.acpReads(w, protocol.ChatSendMessage{Text: "on we go"})
			requireACPRead(t, "after swapping again", read, "on we go", "user: first", "assistant: you said: first", "user: a third way", "assistant: you said: a third way")
		})
	}
}

func TestAChatWhoseAgentRefusesTheCutStaysAsItWasAndReturnsTheWords(t *testing.T) {
	for _, h := range []fakeagent.Harness{fakeagent.Codex, fakeagent.OpenCode, fakeagent.Pi} {
		t.Run(string(h), func(t *testing.T) {
			w, g := acpChatThatGoesBack(t, h)
			for _, words := range []string{"first", "second", "lose"} {
				g.acpReads(w, protocol.ChatSendMessage{Text: words})
			}
			before := backTexts(g.rows())
			screen := watchChat(t, g.app, string(g.session), "screen-1", nil)
			back := protocol.ChatSendMessage{RequestID: "back-1", Text: "another way", BackTo: protocol.Ptr(int(g.find("second").Entry))}
			requireTalked(t, "going back", g.send(back))
			stayed := screen.awaitRow(func(r chatRow) bool { return r.RequestID == "back-1" })
			if !strings.HasPrefix(stayed.Text, "The chat did not go back: ") || len(stayed.Withdrawn) != 1 || stayed.Withdrawn[0].Text != "another way" {
				t.Fatalf("the refused cut shows as %+v, want a notice that says why and returns the words", stayed)
			}
			requireRows(t, "after the refused cut", g.rows()[:len(g.rows())-1], before)
			read := g.acpReads(w, protocol.ChatSendMessage{Text: "go on"})
			requireACPRead(t, "after the refused cut", read, "go on", "assistant: lost")
		})
	}
}

func TestACodexChatGoesBackAfterACommandAndReadsInstructionsAgainThatLeftWithTheirPrompt(t *testing.T) {
	w, g := acpChatThatGoesBack(t, fakeagent.Codex)
	for _, words := range []string{"first", "second"} {
		g.acpReads(w, protocol.ChatSendMessage{Text: words})
	}
	g.acpBackTo(w, "second", "/status")
	if back := g.find("/status").Back; back != nil {
		t.Fatalf("the command offers %+v, want no going back to a place that Codex has cut and not named again", back)
	}
	g.acpReads(w, protocol.ChatSendMessage{Text: "third"})

	setSetting(t, g.app, "surfaces_enabled", "true")
	for _, words := range []string{"another way", "a third way"} {
		read := g.acpBackTo(w, map[string]string{"another way": "third", "a third way": "another way"}[words], words)
		if strings.Count(read.Text, "## Working with attn") != 1 || !strings.HasSuffix(read.Text, words) {
			t.Fatalf("with the prompt that carried the changed instructions gone, Codex read %q, want them in front of %q", read.Text, words)
		}
	}
}

func TestAnOpenCodeChatThatGoesBackToACompactionHasItsTurnsWhole(t *testing.T) {
	w, g := acpChatThatGoesBack(t, fakeagent.OpenCode)
	for _, words := range []string{"first", "/compact keep the fruits", "second"} {
		g.acpReads(w, protocol.ChatSendMessage{Text: words})
	}
	read := g.acpBackTo(w, "/compact keep the fruits", "go on")
	requireACPRead(t, "after going back to the compaction", read, "go on", "user: first", "assistant: you said: first")
}

func TestTurnsBroughtBackToPiStayInItsSessionWhenTheChatPassesThroughAnotherAgentUnused(t *testing.T) {
	w := newWorld(t, fakeagent.Pi, fakeagent.Codex)
	w.SignInToACP(fakeagent.PiACPAgentName)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Pi, "")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	g := newGoingBack(t, nil, app, session)
	for _, words := range []string{"first", "second"} {
		g.acpReads(w, protocol.ChatSendMessage{Text: words})
	}
	g.acpBackTo(w, "second", "another way")
	g.bringBack("bring-1", wentBack(t, g.rows()).Entry)
	g.pick(fakeagent.Codex, "gpt-6.2-astra")
	g.pick(fakeagent.Pi, "")

	read := g.acpReads(w, protocol.ChatSendMessage{Text: "go on"})
	requireACPRead(t, "back in the session whose turns returned", read, "go on", "user: first", "assistant: you said: first", "user: second", "assistant: you said: second")
}

func TestAChatThatStartsOverOffersNoGoingBackIntoTheSessionItsAgentLost(t *testing.T) {
	t.Parallel()
	s, app, session := acpChatStack(t, fakeagent.OpenCode)
	g := newGoingBack(t, nil, app, session)
	for _, words := range []string{"first", "second", "forget"} {
		g.acpReads(s, protocol.ChatSendMessage{Text: words})
	}
	if g.find("second").Back == nil {
		t.Fatal("the chat cannot go back to its second message while its agent has the session")
	}
	s.Stop()
	s.KillHarnessHosts()
	s.Start()
	g.app = s.App()
	testworld.AwaitSessionFromConnect(g.app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	g.acpReads(s, protocol.ChatSendMessage{Text: "are you there?"})
	for _, words := range []string{"second", "forget", "are you there?"} {
		if back := g.find(words).Back; back != nil {
			t.Fatalf("once the agent lost its session %q offers %+v, want no going back", words, back)
		}
	}
}

func TestAnACPChatWhoseDaemonDiesOnceItsSessionIsCutHasGoneBackOnce(t *testing.T) {
	t.Parallel()
	for _, h := range []fakeagent.Harness{fakeagent.Codex, fakeagent.OpenCode, fakeagent.Pi} {
		t.Run(string(h), func(t *testing.T) {
			t.Parallel()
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
			back := protocol.ChatSendMessage{RequestID: "back-1", Text: "another way", BackTo: protocol.Ptr(int(g.find("second").Entry))}

			s.Stop()
			s.StartCrashingAt(pausepoint.ChatGoingBack)
			g.app = s.App()
			back.Cmd, back.SessionID = protocol.CmdChatSend, g.session
			g.app.Send(back)
			s.AwaitCrash()
			s.Start()
			g.app = s.App()

			requireACPRead(t, "after the restart", s.AwaitACPRead(acpPrompt), "another way", "user: first", "assistant: you said: first")
			testworld.AwaitSessionFromConnect(g.app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
			rows := g.rows()
			requireRows(t, "after the restart", rows, "user: first | assistant: you said: first | went_back: 2 | user: another way | assistant: you said: another way")
			if h == fakeagent.Codex {
				return
			}
			g.bringBack("bring-1", wentBack(t, rows).Entry)
			read := g.acpReads(s, protocol.ChatSendMessage{Text: "go on"})
			requireACPRead(t, "after bringing the turns back", read, "go on", "user: first", "assistant: you said: first", "user: second", "assistant: you said: second", "user: third", "assistant: you said: third")
		})
	}
}
