package daemon_test

import (
	"math"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// answersQuestions makes the chat's fake agent run script for each prompt that is none, such as the question for a
// summary, and returns the words that told it so.
func (g *goingBack) answersQuestions(w *world, script string) string {
	g.t.Helper()
	words := "noted " + script
	mark := len(g.app.Log())
	requireTalked(g.t, "sending "+words, g.send(protocol.ChatSendMessage{Text: words}))
	w.AwaitACPRead(acpPrompt)
	turnEnded(g.app, string(g.session), mark)
	return words
}

func requireQuestion(t *testing.T, read fakeagent.ACPRead, messages string) {
	t.Helper()
	if !strings.Contains(read.Text, "Write a handover note about my last "+messages) {
		t.Fatalf("the agent read %q, want the question about the last %s", read.Text, messages)
	}
}

func TestAnAgentOverACPWritesASummaryThatTheChatNeverShows(t *testing.T) {
	for _, tc := range []struct {
		harness fakeagent.Harness
		refusal string
	}{
		{fakeagent.Codex, `"no"`},
		{fakeagent.OpenCode, `"reject"`},
		{fakeagent.Pi, `"no"`},
	} {
		t.Run(string(tc.harness), func(t *testing.T) {
			w, g := acpChatThatGoesBack(t, tc.harness)
			first := g.answersQuestions(w, "say "+strconv.Quote("Two was tried. It failed."))
			before := backTexts(g.rows())
			g.presses("note-1", first)
			requireQuestion(t, w.AwaitACPRead(acpPrompt), "message")
			if r := g.result("note-1"); !r.Success || protocol.Deref(r.Note) != "Two was tried. It failed." {
				t.Fatalf("the summary came as %+v", r)
			}
			requireRows(t, "after the summary", g.rows(), before)

			g.answersQuestions(w, "call 2")
			before = backTexts(g.rows())
			g.presses("note-read", first)
			requireQuestion(t, w.AwaitACPRead(acpPrompt), "2 messages")
			if r := g.result("note-read"); protocol.Deref(r.Note) != "made 2 calls" {
				t.Fatalf("after the agent read two files, the summary came as %+v", r)
			}
			requireRows(t, "after the agent read files", g.rows(), before)

			g.answersQuestions(w, "ask")
			before = backTexts(g.rows())
			asked := len(sessionUpdatesOf(g.app, string(g.session)))
			g.presses("note-2", first)
			requireQuestion(t, w.AwaitACPRead(acpPrompt), "3 messages")
			if answer := w.AwaitACPRead(fakeagent.ACPPermission).Text; !strings.Contains(answer, tc.refusal) {
				t.Fatalf("beside the chat the agent's command was answered with %s, want it refused", answer)
			}
			g.result("note-2")
			requireRows(t, "after the agent asked to run a command", g.rows(), before)
			updates := sessionUpdatesOf(g.app, string(g.session))
			for _, s := range updates[asked:] {
				if s.State != protocol.SessionStateIdle {
					t.Fatalf("while the summary was written the session showed %s, want idle", s.State)
				}
			}

			g.answersQuestions(w, "pr https://github.com/acme/app/pull/7")
			before = backTexts(g.rows())
			g.presses("note-3", first)
			if r := g.result("note-3"); !strings.HasSuffix(testworld.Refusal(r), " ran gh pr create --fill instead of writing a summary") {
				t.Fatalf("after the agent ran a command that nobody was asked about, the summary came as %+v", r)
			}
			w.AwaitACPRead(acpCancel)
			requireRows(t, "after the agent ran a command", g.rows(), before)
		})
	}
}

func TestAnAgentOverACPThatGoesBackIsToldTheSummaryAndForgetsWritingIt(t *testing.T) {
	for _, h := range []fakeagent.Harness{fakeagent.Codex, fakeagent.OpenCode, fakeagent.Pi} {
		t.Run(string(h), func(t *testing.T) {
			w, g := acpChatThatGoesBack(t, h)
			g.answersQuestions(w, "say "+strconv.Quote("Two was tried. It failed."))
			stays := g.acpReads(w, protocol.ChatSendMessage{Text: "second"}).Remembers
			g.acpReads(w, protocol.ChatSendMessage{Text: "third"})
			for i, back := range []struct{ to, messages, instead string }{
				{"second", "2 messages", "another way"},
				{"another way", "message", "a third way"},
			} {
				point := g.find(back.to)
				if point.Back == nil || !point.Back.Note {
					t.Fatalf("the row of %q offers %+v, want a summary", back.to, point.Back)
				}
				request := "note-" + strconv.Itoa(i)
				g.presses(request, back.to)
				requireQuestion(t, w.AwaitACPRead(acpPrompt), back.messages)
				note := protocol.Deref(g.result(request).Note)
				read := g.acpReads(w, protocol.ChatSendMessage{Text: back.instead, BackTo: protocol.Ptr(int(point.Entry)), Note: &note})
				if !strings.Contains(read.Text, "Two was tried. It failed.") || read.Blocks[len(read.Blocks)-1] != back.instead {
					t.Fatalf("after going back to %q the agent read %q, want the summary and then the words", back.to, read.Text)
				}
				if !slices.Equal(read.Remembers, stays) {
					t.Fatalf("after going back to %q the agent remembers %q before the prompt, want %q", back.to, read.Remembers, stays)
				}
			}
		})
	}
}

func TestASummaryOverACPEndsWithAReasonAndTheAgentStopsWritingIt(t *testing.T) {
	w, g := acpChatThatGoesBack(t, fakeagent.Codex)
	gate := filepath.Join(t.TempDir(), "gate")
	if err := syscall.Mkfifo(gate, 0o600); err != nil {
		t.Fatal(err)
	}
	first := g.answersQuestions(w, "gate "+gate)
	before := backTexts(g.rows())

	g.presses("stopped", first)
	requireQuestion(t, w.AwaitACPRead(acpPrompt), "message")
	requireTalked(t, "a stop", talkToChat(g.app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: g.session}))
	g.requireNoSummary("stopped", "the chat was stopped before the summary was written")
	w.AwaitACPRead(acpCancel)

	g.presses("replaced", first)
	requireQuestion(t, w.AwaitACPRead(acpPrompt), "message")
	g.presses("newer", first)
	g.requireNoSummary("replaced", "another summary was asked for")
	w.AwaitACPRead(acpCancel)
	requireQuestion(t, w.AwaitACPRead(acpPrompt), "message")

	w.restart()
	g.app = w.App()
	w.AwaitACPRead(acpCancel)

	g.presses("overtaken", first)
	requireQuestion(t, w.AwaitACPRead(acpPrompt), "message")
	mark := len(g.app.Log())
	requireTalked(t, "a send", g.send(protocol.ChatSendMessage{Text: "say " + strconv.Quote("on we go")}))
	g.requireNoSummary("overtaken", "the chat got a message before the summary was written")
	w.AwaitACPRead(acpCancel)
	w.AwaitACPRead(acpPrompt)
	turnEnded(g.app, string(g.session), mark)
	before += " | user: say \"on we go\" | assistant: on we go"
	requireRows(t, "after the message", g.rows(), before)

	g.presses("died", first)
	read := w.AwaitACPRead(acpPrompt)
	requireQuestion(t, read, "2 messages")
	if err := syscall.Kill(read.PID, syscall.SIGKILL); err != nil {
		t.Fatal(err)
	}
	g.requireNoSummary("died", "the agent ended before it wrote the summary")
	requireRows(t, "after all of these", g.rows(), before)
}

func TestASummaryEndsWithTheReasonWhenItsAgentGetsNoSession(t *testing.T) {
	t.Run("signed out", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
		app := w.App()
		g := newGoingBack(t, w, app, claudeChatFake().idle(t, w, app))
		g.says(protocol.ChatSendMessage{Text: "first"}, "one")
		g.moves(w, fakeagent.Codex, "gpt-6.2-astra")
		w.SignOutOfACP(fakeagent.CodexACPAgentName)
		g.presses("note-1", "first")
		g.requireNoSummary("note-1", "Codex wrote no summary: Authentication required")
	})
	t.Run("session lost", func(t *testing.T) {
		w, g := acpChatThatGoesBack(t, fakeagent.Codex)
		g.acpReads(w, protocol.ChatSendMessage{Text: "first"})
		read := g.acpReads(w, protocol.ChatSendMessage{Text: "forget"})
		handled := w.PassesOf(pausepoint.ChatAgentEndHandled)
		if err := syscall.Kill(read.PID, syscall.SIGKILL); err != nil {
			t.Fatal(err)
		}
		<-handled
		g.presses("note-1", "first")
		g.requireNoSummary("note-1", "Codex no longer has the turns to write about")
	})
}

func TestASummaryCountsOnceWhereTheAgentStatesWhatItsSessionCost(t *testing.T) {
	w, g := acpChatThatGoesBack(t, fakeagent.OpenCode)
	first := g.answersQuestions(w, "say "+strconv.Quote("Two was tried."))
	awaitUsageTokens(g.app, string(g.session), fakeagent.ACPTurnTokens)
	g.presses("note-1", first)
	requireQuestion(t, w.AwaitACPRead(acpPrompt), "message")
	if r := g.result("note-1"); !r.Success {
		t.Fatalf("the summary came as %+v", r)
	}
	g.acpReads(w, protocol.ChatSendMessage{Text: "on we go"})
	usage := awaitUsageTokens(g.app, string(g.session), 2*fakeagent.ACPTurnTokens)
	if want := 3 * fakeagent.ACPTurnCost; usage.CostUsd == nil || math.Abs(*usage.CostUsd-want) > 1e-12 {
		t.Fatalf("after two runs and a summary the chat's usage = %+v, want it to cost %v", usage, want)
	}
}

func TestASummaryOverACPCountsInWhatTheChatUsed(t *testing.T) {
	w, g := acpChatThatGoesBack(t, fakeagent.Codex)
	first := g.answersQuestions(w, "count "+strconv.Quote("Two was tried."))
	awaitUsageTokens(g.app, string(g.session), fakeagent.ACPTurnTokens)
	g.presses("note-1", first)
	if r := g.result("note-1"); !r.Success {
		t.Fatalf("the summary came as %+v", r)
	}
	awaitUsageTokens(g.app, string(g.session), 2*fakeagent.ACPTurnTokens)
}
