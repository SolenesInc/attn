package daemon_test

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func botSetInstructions(t *testing.T, s *testworld.Stack, bot, text string) {
	t.Helper()
	path := filepath.Join(t.TempDir(), "instructions.md")
	if err := os.WriteFile(path, []byte(text), 0o600); err != nil {
		t.Fatal(err)
	}
	if set := s.Attn("bot", "set", bot, "--instructions-file", path); set.Code != 0 {
		t.Fatalf("attn bot set: %s%s", set.Stdout, set.Stderr)
	}
}

func resumes(task *fakeagent.HeadlessTask) bool {
	return slices.ContainsFunc(task.Argv, func(arg string) bool { return strings.HasPrefix(arg, "--resume=fake-claude-") })
}

func TestABotsAgentStartsWithItsInstructionsStartsAgainWithEachChangeKeepsThemThroughACompactionAndKeepsItsChatThroughAHomeRestart(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	s.Start()
	app := s.App()
	turnBotsOn(t, app)
	var made protocol.Bot
	s.Attn("bot", "new", "Ledger", "--json").JSON(t, &made)
	session := string(made.SessionID)
	testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	botSetInstructions(t, s, "Ledger", "Answer in rhymes.")

	screen := watchChat(t, app, session, "screen-1", nil)
	requireTalked(t, "a send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: "hello"}))
	first := s.HeadlessTask()
	if !strings.Contains(first.Instructions, "You are Ledger") || !strings.Contains(first.Instructions, "Answer in rhymes.") || first.Prompt != "hello" {
		t.Fatalf("the bot's agent started with %q and was prompted with %q, want its name and its instructions, and the words alone", first.Instructions, first.Prompt)
	}
	first.Answer("hello, fellow")
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "hello, fellow" })

	botSetInstructions(t, s, "Ledger", "Answer in one word.")
	requireTalked(t, "a send after the change", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: protocol.SessionID(session), Text: "and now?"}))
	first.AwaitExited()
	second := s.HeadlessTask()
	if !resumes(second) || !strings.Contains(second.Instructions, "Answer in one word.") || strings.Contains(second.Instructions, "Answer in rhymes.") || second.Prompt != changedNote("Answer in rhymes.", "Answer in one word.")+"\n\nand now?" {
		t.Fatalf("after the change the agent started as %q with %q and was prompted with %q, want it resuming the chat with the new instructions, and what changed in front of the words", second.Argv, second.Instructions, second.Prompt)
	}
	second.Compacted(400_000, 30_000)
	s.HeadlessTask().Answer("fine")
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "fine" })

	requireTalked(t, "a send after the compaction", talkToChat(app, "words-2a", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2a", SessionID: protocol.SessionID(session), Text: "still short?"}))
	compacted := s.HeadlessTask()
	if !strings.Contains(compacted.Instructions, "Answer in one word.") || compacted.Prompt != "still short?" {
		t.Fatalf("after Claude compacted the conversation the bot's agent ran with %q and was prompted with %q, want the current instructions and the words alone", compacted.Instructions, compacted.Prompt)
	}
	compacted.Answer("indeed")
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "indeed" })

	botSetInstructions(t, s, "Ledger", "")
	requireTalked(t, "a send after the clear", talkToChat(app, "words-2b", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2b", SessionID: protocol.SessionID(session), Text: "plainly now?"}))
	second.AwaitExited()
	cleared := s.HeadlessTask()
	if !resumes(cleared) || !strings.Contains(cleared.Instructions, "instructions were cleared") || strings.Contains(cleared.Instructions, "Answer in one word.") || cleared.Prompt != changedNote("Answer in one word.", "")+"\n\nplainly now?" {
		t.Fatalf("after the instructions were cleared the agent started as %q with %q and was prompted with %q, want it resuming with word that they were cleared, and what was removed in front of the words", cleared.Argv, cleared.Instructions, cleared.Prompt)
	}
	cleared.Answer("sure")
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "sure" })

	botSetInstructions(t, s, "Ledger", "Answer in ALL CAPS.")

	s.Signal(syscall.SIGKILL)
	s.AwaitCrash()
	s.Start()
	app = s.App()
	testworld.AwaitSessionFromConnect(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	var listed protocol.BotListResult
	s.Attn("bot", "ls", "--json").JSON(t, &listed)
	if len(listed.Bots) != 1 || listed.Bots[0].ID != made.ID || string(listed.Bots[0].SessionID) != session {
		t.Fatalf("after the restart attn bot ls = %+v, want Ledger with its chat %s", listed.Bots, session)
	}
	rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
	if got, want := strings.Join(rowTexts(rows), " | "), "card: Wrote instructions | user: hello | assistant: hello, fellow | card: Updated instructions | user: and now? | notice: Compacted when full · 400k → 30k tokens | assistant: fine | user: still short? | assistant: indeed | card: Cleared instructions | user: plainly now? | assistant: sure | card: Wrote instructions"; got != want {
		t.Fatalf("after the restart the bot chat's rows are %q, want %q", got, want)
	}

	requireTalked(t, "a send after the change and restart", talkToChat(app, "words-3", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-3", SessionID: protocol.SessionID(session), Text: "still there?"}))
	cleared.AwaitExited()
	third := s.HeadlessTask()
	if !resumes(third) || third.Session != cleared.Session || !strings.Contains(third.Instructions, "Answer in ALL CAPS.") || strings.Contains(third.Instructions, "instructions were cleared") || third.Prompt != changedNote("", "Answer in ALL CAPS.")+"\n\nstill there?" {
		t.Fatalf("after the change and restart the next words reached %q in session %q with %q as %q, want the chat's session %q resumed with the updated instructions, and what changed in front of the words", third.Argv, third.Session, third.Instructions, third.Prompt, cleared.Session)
	}
	third.Answer("YES")
	screen = watchChat(t, app, session, "screen-2", nil)
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "YES" })

	if set := s.Attn("bot", "set", "Ledger", "--model", "claude-opus-fake", "--effort", "high"); set.Code != 0 {
		t.Fatalf("attn bot set --model: %s%s", set.Stdout, set.Stderr)
	}
	requireTalked(t, "a send after the model change", talkToChat(app, "words-4", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-4", SessionID: protocol.SessionID(session), Text: "which model?"}))
	if fourth := s.HeadlessTask(); fourth.Model != "claude-opus-fake" || fourth.Effort != "high" {
		t.Fatalf("after attn bot set --model the bot ran on %q at %q, want claude-opus-fake at high", fourth.Model, fourth.Effort)
	}
}

func TestBotNewMakesABotWhoseHarnessIsGoneAndSaysThatItDidNotStart(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	s.Start()
	app := s.App()
	turnBotsOn(t, app)
	gone := filepath.Join(t.TempDir(), "claude")
	if err := os.WriteFile(gone, []byte("#!/bin/sh\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	setSetting(t, app, "claude_chat_executable", gone)
	if err := os.Remove(gone); err != nil {
		t.Fatal(err)
	}
	made := s.Attn("bot", "new", "Quill")
	if _, why, _ := strings.Cut(made.Stdout, "did not start: "); made.Code != 0 || !strings.Contains(why, gone) || !strings.Contains(why, "\nto try again: message the bot, or press Retry in its chat\n") {
		t.Fatalf("attn bot new (exit %d) prints:\n%s%s\nwant the bot made, and that it did not start for a reason that names %s", made.Code, made.Stdout, made.Stderr, gone)
	}
}
