package daemon_test

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// presses asks for a summary of the turns from the message that says words on.
func (g *goingBack) presses(request, words string) {
	g.t.Helper()
	g.app.Send(protocol.ChatNoteMessage{Cmd: protocol.CmdChatNote, RequestID: request, SessionID: g.session, BackTo: int(g.find(words).Entry)})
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
	if r := g.result(request); r.Success || r.Note != nil || protocol.Deref(r.Error) != why {
		g.t.Fatalf("%s ended as success=%t %q, want no summary because %q", request, r.Success, protocol.Deref(r.Error), why)
	}
}

func TestASummaryIsWrittenBesideTheChatAndOnlyTheAgentThatGoesOnWithoutTheTurnsIsToldIt(t *testing.T) {
	w, g := claudeChatThatGoesBack(t)
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second\n\nwith more"}, "two")
	last := g.says(protocol.ChatSendMessage{Text: "third"}, "three")
	const second = "second\n\nwith more"
	point := g.find(second)
	if point.Back == nil || !point.Back.Note {
		t.Fatalf("the message offers %+v, want a summary", point.Back)
	}
	before := backTexts(g.rows())

	w.awaitArmed(harness.ChatIdleTimer)
	handled := w.PassesOf(pausepoint.ChatAgentEndHandled)
	w.advance(15 * time.Minute)
	last.AwaitExited()
	<-handled
	shown := len(sessionUpdatesOf(g.app, string(g.session)))
	g.presses("note-1", second)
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

	back := protocol.ChatSendMessage{Text: "another way", Note: protocol.Ptr("Two failed, says the user.")}
	if r := g.send(back); r.Success {
		t.Fatal("a summary went with a message that takes the chat nowhere")
	}
	back.BackTo = protocol.Ptr(int(point.Entry))
	mark := len(g.app.Log())
	requireTalked(t, "going back", g.send(back))
	task := w.HeadlessTask()
	if !strings.Contains(task.Prompt, "Two failed, says the user.") || !strings.HasSuffix(task.Prompt, "\n\nanother way") {
		t.Fatalf("after going back Claude read %q, want the summary and then the words", task.Prompt)
	}
	requireRemembers(t, "after going back", task, "user: first", "assistant: one")
	task.Answer("four")
	turnEnded(g.app, string(g.session), mark)
	rows := g.rows()
	requireRows(t, "after going back", rows, "user: first | assistant: one | went_back: 2 | user: another way | assistant: four")
	went := wentBack(t, rows)
	if went.Note != "Two failed, says the user." || went.Said != second {
		t.Fatalf("the chat went back in row %+v, want it to say what Claude was told and which message was replaced", went)
	}
	g.says(protocol.ChatSendMessage{Text: "go on"}, "five")

	again := protocol.ChatSendMessage{Text: "/zap it", BackTo: protocol.Ptr(int(g.find("another way").Entry)), Note: protocol.Ptr("Another way failed too.")}
	mark = len(g.app.Log())
	requireTalked(t, "going back to the message that carried the summary", g.send(again))
	task = w.HeadlessTask()
	older, newer := strings.Index(task.Prompt, "Two failed, says the user."), strings.Index(task.Prompt, "Another way failed too.")
	if older < 0 || newer < older || !strings.HasSuffix(task.Prompt, "\n/zap it") || task.Composed {
		t.Fatalf("Claude read %q (composed=%t), want both summaries, oldest first, and then the command as the user's own", task.Prompt, task.Composed)
	}
	task.Answer("zapped")
	turnEnded(g.app, string(g.session), mark)
	rows = g.rows()
	slices.Reverse(rows)
	g.bringBack("bring-0", wentBack(t, rows).Entry)
	g.find("go on")

	g.bringBack("bring-1", went.Entry)
	if went := wentBack(t, g.rows()); went.Note != "" || went.Said != "another way" {
		t.Fatalf("over the turns that came back the row is %+v, want no summary, which their Claude was not told, and the message that stands aside now", went)
	}
	g.says(protocol.ChatSendMessage{Text: "and now?"}, "six")
	g.bringBack("bring-2", went.Entry)
	if went := wentBack(t, g.rows()); went.Note != "Two failed, says the user." || went.Said != second {
		t.Fatalf("over the turns that were told the summary the row is %+v", went)
	}
}

func TestASummaryEndsWithAReasonAndTheChatGoesOnWithoutIt(t *testing.T) {
	w, g := claudeChatThatGoesBack(t)
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	before := backTexts(g.rows())

	g.presses("silent", "second")
	g.questioned().Answer("")
	g.requireNoSummary("silent", "Claude Code wrote no summary")

	g.presses("replaced", "second")
	replaced := g.questioned()
	g.presses("newer", "first")
	g.requireNoSummary("replaced", "another summary was asked for")
	newer := g.questioned()
	replaced.Answer("too late")
	newer.Answer("the newer one")
	if r := g.result("newer"); protocol.Deref(r.Note) != "the newer one" {
		t.Fatalf("the newer summary came as %+v", r)
	}

	g.presses("died", "second")
	g.questioned().Die()
	g.requireNoSummary("died", "the agent ended before it wrote the summary")

	g.presses("stopped", "second")
	stopped := g.questioned()
	requireTalked(t, "a stop", talkToChat(g.app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: g.session}))
	g.requireNoSummary("stopped", "the chat was stopped before the summary was written")
	stopped.Answer("too late")

	g.presses("restarted", "second")
	restarted := g.questioned()
	w.restart()
	g.app = w.App()
	restarted.Answer("too late")
	requireRows(t, "after all of these", g.rows(), before)

	g.presses("overtaken", "second")
	overtaken := g.questioned()
	mark := len(g.app.Log())
	requireTalked(t, "a send", g.send(protocol.ChatSendMessage{Text: "third"}))
	g.requireNoSummary("overtaken", "the chat got a message before the summary was written")
	overtaken.Answer("too late")
	task := w.HeadlessTask()
	g.presses("working", "second")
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
	if back := g.find("to codex").Back; back != nil && back.Note {
		t.Fatalf("while Codex runs the chat its message offers %+v, want no summary", back)
	}
	g.app.Send(protocol.ChatNoteMessage{Cmd: protocol.CmdChatNote, RequestID: "codex", SessionID: g.session, BackTo: int(g.find("to codex").Entry)})
	g.requireNoSummary("codex", "a Codex chat writes no summary")

	g.pick(fakeagent.Claude, "claude-sonnet-fake")
	g.presses("note-1", "to codex")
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
	if err := os.WriteFile(gone, []byte("#!/bin/sh\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	setSetting(t, g.app, "claude_chat_executable", gone)
	if err := os.Remove(gone); err != nil {
		t.Fatal(err)
	}
	screen := watchChat(t, g.app, string(g.session), "screen-1", nil)
	back := protocol.ChatSendMessage{Text: "another way", BackTo: protocol.Ptr(int(g.find("second").Entry)), Note: protocol.Ptr("Two failed.")}
	requireTalked(t, "going back", g.send(back))
	screen.awaitRow(func(r chatRow) bool { return r.NotStarted })
	setSetting(t, g.app, "claude_chat_executable", "")

	requireTalked(t, "the same words again", g.send(protocol.ChatSendMessage{Text: "another way, again"}))
	task := g.w.HeadlessTask()
	if !strings.Contains(task.Prompt, "Two failed.") || !strings.HasSuffix(task.Prompt, "another way, again") {
		t.Fatalf("once it started Claude read %q, want the summary and then the words", task.Prompt)
	}
	task.Answer("three")
}
