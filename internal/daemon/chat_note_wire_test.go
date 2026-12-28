package daemon_test

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// presses asks for a summary of the turns after the message that says words, or of all when that is empty.
func (g *goingBack) presses(request, words string) {
	g.t.Helper()
	g.app.Send(protocol.ChatNoteMessage{Cmd: protocol.CmdChatNote, RequestID: request, SessionID: g.session, Place: *g.from(words, "").Place})
}

// moves picks a model of another harness, and returns once that harness has the chat. attn writes no summary before that.
func (g *goingBack) moves(w *world, h fakeagent.Harness, model string) {
	g.t.Helper()
	done := w.PassesOf(pausepoint.ChatSwitchDone)
	g.pick(h, model)
	<-done
}

// questioned is the question that Claude got beside the chat.
func (g *goingBack) questioned() *fakeagent.HeadlessTask {
	g.t.Helper()
	task := g.w.HeadlessTask()
	if !task.Beside {
		g.t.Fatalf("Claude got %q in the chat, want a question beside it", task.Prompt)
	}
	return task
}

func (g *goingBack) result(request string) protocol.ChatResultMessage {
	g.t.Helper()
	return testworld.Await(g.app, protocol.EventChatResult, func(r protocol.ChatResultMessage) bool { return r.RequestID == request })
}

func (g *goingBack) requireNoSummary(request, why string) {
	g.t.Helper()
	if r := g.result(request); r.Success || r.Note != nil || testworld.Refusal(r) != why {
		g.t.Fatalf("%s ended as success=%t %q, want no summary because %q", request, r.Success, testworld.Refusal(r), why)
	}
}

func TestASummaryIsWrittenBesideTheChatAndOnlyTheAgentThatGoesOnWithoutTheTurnsIsToldIt(t *testing.T) {
	w, g := claudeChatThatGoesBack(t)
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second\n\nwith more"}, "two")
	last := g.says(protocol.ChatSendMessage{Text: "third"}, "three")
	before := backTexts(g.rows())

	w.awaitArmed(harness.ChatIdleTimer)
	handled := w.PassesOf(pausepoint.ChatAgentEndHandled)
	w.advance(15 * time.Minute)
	last.AwaitExited()
	<-handled
	shown := len(sessionUpdatesOf(g.app, string(g.session)))
	g.presses("note-1", "first")
	question := g.questioned()
	if !strings.Contains(question.Prompt, "my last 2 messages") || !strings.Contains(question.Prompt, `"second with more"`) {
		t.Fatalf("Claude was asked %q, want the two messages from the second on", question.Prompt)
	}
	requireRemembers(t, "for the summary", question, "user: first", "assistant: one", "user: second\n\nwith more", "assistant: two", "user: third", "assistant: three")
	question.Answer("Two was tried. It failed.")
	if r := g.result("note-1"); !r.Success || protocol.Deref(r.Note) != "Two was tried. It failed." {
		t.Fatalf("the summary came as %+v", r)
	}
	requireRows(t, "after the summary", g.rows(), before)
	for _, s := range sessionUpdatesOf(g.app, string(g.session))[shown:] {
		if s.State != protocol.SessionStateIdle {
			t.Fatalf("while the summary was written the session showed %s, want idle", s.State)
		}
	}

	if r := g.send(protocol.ChatSendMessage{Text: "another way", Note: new("Two failed, says the user.")}); r.Success {
		t.Fatal("a summary went with a message that takes the chat nowhere")
	}
	branch := g.from("first", "/zap it")
	branch.Note = new("Two failed, says the user.")
	mark := len(g.app.Log())
	requireTalked(t, "a branch with a summary", g.send(branch))
	task := w.HeadlessTask()
	if !strings.Contains(task.Prompt, "Two failed, says the user.") || !strings.HasSuffix(task.Prompt, "\n/zap it") || task.Composed {
		t.Fatalf("Claude read %q (composed=%t), want the summary and then the command as the user's own", task.Prompt, task.Composed)
	}
	requireRemembers(t, "on the new branch", task, "user: first", "assistant: one")
	task.Answer("zapped")
	turnEnded(g.app, string(g.session), mark)
	g.says(protocol.ChatSendMessage{Text: "go on"}, "five")
}

func TestASummaryEndsWithAReasonAndTheChatGoesOnWithoutIt(t *testing.T) {
	w, g := claudeChatThatGoesBack(t)
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	before := backTexts(g.rows())

	g.presses("silent", "first")
	g.questioned().Answer("")
	g.requireNoSummary("silent", "Claude Code wrote no summary")

	g.presses("replaced", "first")
	replaced := g.questioned()
	g.presses("newer", "")
	g.requireNoSummary("replaced", "another summary was asked for")
	newer := g.questioned()
	replaced.Answer("too late")
	newer.Answer("the newer one")
	if r := g.result("newer"); protocol.Deref(r.Note) != "the newer one" {
		t.Fatalf("the newer summary came as %+v", r)
	}

	g.presses("died", "first")
	g.questioned().Die()
	g.requireNoSummary("died", "the agent ended before it wrote the summary")

	g.presses("stopped", "first")
	stopped := g.questioned()
	requireTalked(t, "a stop", talkToChat(g.app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: g.session}))
	g.requireNoSummary("stopped", "the chat was stopped before the summary was written")
	stopped.Answer("too late")

	g.presses("restarted", "first")
	restarted := g.questioned()
	w.restart()
	g.app = w.App()
	restarted.Answer("too late")
	requireRows(t, "after all of these", g.rows(), before)

	g.presses("overtaken", "first")
	overtaken := g.questioned()
	mark := len(g.app.Log())
	requireTalked(t, "a send", g.send(protocol.ChatSendMessage{Text: "third"}))
	g.requireNoSummary("overtaken", "the chat got a message before the summary was written")
	overtaken.Answer("too late")
	task := w.HeadlessTask()
	g.presses("working", "first")
	g.requireNoSummary("working", "the chat is working: ask for a summary once it has answered")
	requireRemembers(t, "after all of these", task, "user: first", "assistant: one", "user: second", "assistant: two")
	task.Answer("three")
	turnEnded(g.app, string(g.session), mark)
}

func TestASummaryOfTurnsThatAnotherHarnessAnsweredHoldsThem(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	app := w.App()
	g := newGoingBack(t, w, app, claudeChatFake().idle(t, w, app))
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.pick(fakeagent.Codex, "gpt-6.2-astra")
	g.codexReads(w, "to codex")

	g.moves(w, fakeagent.Claude, "claude-sonnet-fake")
	g.presses("note-1", "first")
	question := g.questioned()
	if told, asked := strings.Index(question.Prompt, "to codex"), strings.Index(question.Prompt, "my last message"); told < 0 || asked < told {
		t.Fatalf("Claude was asked %q, want the turns it has not seen and then the question", question.Prompt)
	}
	question.Answer("Codex did it.")
	if r := g.result("note-1"); protocol.Deref(r.Note) != "Codex did it." {
		t.Fatalf("the summary came as %+v", r)
	}
}

func TestASummaryWaitsWithTheWordsForAnAgentThatCouldNotStart(t *testing.T) {
	_, g := claudeChatThatGoesBack(t)
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	gone := filepath.Join(t.TempDir(), "missing-claude")
	if err := fakeagent.WriteExecutable(gone, []byte("#!/bin/sh\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	setSetting(t, g.app, "claude_chat_executable", gone)
	if err := os.Remove(gone); err != nil {
		t.Fatal(err)
	}
	screen := watchChat(t, g.app, string(g.session), "screen-1", nil)
	branch := g.from("first", "another way")
	branch.Note = new("Two failed.")
	requireTalked(t, "a branch", g.send(branch))
	screen.awaitRow(func(r chatRow) bool { return r.NotStarted })
	setSetting(t, g.app, "claude_chat_executable", "")

	requireTalked(t, "the same words again", g.send(protocol.ChatSendMessage{Text: "another way, again"}))
	task := g.w.HeadlessTask()
	if !strings.Contains(task.Prompt, "Two failed.") || !strings.HasSuffix(task.Prompt, "another way, again") {
		t.Fatalf("once it started Claude read %q, want the summary and then the words", task.Prompt)
	}
	task.Answer("three")
}

func TestAChatSaysWhetherItsAgentWritesSummariesAlsoAfterItSwitches(t *testing.T) {
	w := newWorld(t, fakeagent.Agy, fakeagent.Codex)
	app := w.App()
	setSetting(t, app, "chat_go_back_enabled", "true")
	session := acpChat(t, w, app, fakeagent.Agy, "find the flaky test")
	screen := watchChat(t, app, session, "screen-1", nil)
	says := func(writes bool) func(protocol.ChatState) bool {
		return func(s protocol.ChatState) bool {
			return s.Place != nil && s.WritesNotes != nil && *s.WritesNotes == writes
		}
	}
	screen.awaitState(says(false))
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" })
	switchTo(t, app, session, "model-1", fakeagent.Codex, "gpt-6.2-astra")
	screen.awaitState(says(true))
}
