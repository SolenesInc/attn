package daemon_test

import (
	"io/fs"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func approvedText(t *testing.T, name string) string {
	t.Helper()
	approved, err := fs.ReadFile(prompts.Files(), "content/"+name+".md")
	if err != nil {
		t.Fatal(err)
	}
	return strings.TrimSuffix(string(approved), "\n")
}

func standingText(t *testing.T, form string, b protocol.Bot) string {
	t.Helper()
	return standingTextWith(t, form, b, approvedText(t, "bot-chats/bot-ask-card"), "bot-chats/bot-shows-sent")
}

func routineStandingText(t *testing.T, b protocol.Bot) string {
	t.Helper()
	return standingTextWith(t, "bots/bot-tools", b, approvedText(t, "bot-routines/ask-card"), "bot-routines/bot-shows-all")
}

func standingTextWith(t *testing.T, form string, b protocol.Bot, card, shows string) string {
	t.Helper()
	return strings.TrimSpace(strings.NewReplacer("{{card}}", card, "{{what_shows}}", approvedText(t, shows), "{{name}}", b.Name, "{{id}}", b.ID, "{{folder}}", b.Folder).Replace(approvedText(t, form)))
}

// botReads is what the bot's agent has read of attn's text once it took a message. A harness that
// reads it as it opens reads it from the `opening` request.
func botReads(t *testing.T, w *world, app *testworld.Peer, h fakeagent.Harness, session, request, opening string) string {
	t.Helper()
	if h == fakeagent.Claude {
		mark := sendToChat(t, app, session, request, "hello")
		task := w.HeadlessTask()
		task.Answer("hi")
		turnEnded(app, session, mark)
		return task.Instructions
	}
	talkUntilIdle(t, app, session, request, "hello")
	if h == fakeagent.Codex {
		loaded, prompt := w.AwaitACPRead(opening).Instructions, w.AwaitACPRead(acpPrompt).Text
		if request != "words-1" && !(strings.HasPrefix(prompt, loaded) && strings.HasSuffix(prompt, "hello")) {
			t.Fatalf("the bot's agent was loaded with %q and prompted with %q, want the same text in front of the words", loaded, prompt)
		}
		return loaded
	}
	return w.AwaitACPRead(acpPrompt).Text
}

func TestABotReadsHowToInterviewTheUserOnlyWhileItHasNoInstructions(t *testing.T) {
	for _, h := range []fakeagent.Harness{fakeagent.Claude, fakeagent.Codex, fakeagent.OpenCode} {
		t.Run(string(h), func(t *testing.T) {
			w := newWorld(t, h)
			app, cli, ledger := idleBot(t, w, h)
			session, interview := string(ledger.SessionID), standingText(t, "bot-chats/bot-interview-tools", ledger)
			if read := botReads(t, w, app, h, session, "words-1", acpNew); !strings.Contains(read, interview) {
				t.Fatalf("a new bot's agent reads %q, want how to interview the user", read)
			}
			runBot[protocol.Bot](t, cli, "bot set", command.BotSetArgs{Bot: "Ledger", Instructions: protocol.Ptr("Answer in rhymes.")})
			if read := botReads(t, w, app, h, session, "words-2", acpResume); strings.Contains(read, "Start without instructions") || !strings.Contains(read, "Answer in rhymes.") {
				t.Fatalf("a bot with instructions reads %q, want them and nothing about an interview", read)
			}
			runBot[protocol.Bot](t, cli, "bot set", command.BotSetArgs{Bot: "Ledger", Instructions: protocol.Ptr("")})
			if read := botReads(t, w, app, h, session, "words-3", acpResume); !strings.Contains(read, interview) {
				t.Fatalf("after its instructions were cleared the bot's agent reads %q, want how to interview the user", read)
			}
		})
	}
}

func TestARoutineRunOfABotWithNoInstructionsReadsNothingAboutAnInterview(t *testing.T) {
	r := newRoutineWorld(t)
	r.hourly("Rent check", "Check the rent.")
	r.run("Rent check")
	read := r.HeadlessTask().Instructions
	if !strings.Contains(read, routineStandingText(t, r.bot)) || strings.Contains(read, "Start without instructions") {
		t.Fatalf("a routine run of a bot with no instructions reads %q, want the bot's standing text and nothing about an interview", read)
	}
}

func TestEveryBotReadsTheStandingTextWithItsOwnNameIDAndFolderAndARenamedBotReadsItsNewName(t *testing.T) {
	for _, h := range []fakeagent.Harness{fakeagent.Claude, fakeagent.Codex, fakeagent.OpenCode} {
		t.Run(string(h), func(t *testing.T) {
			w := newWorld(t, h)
			app, cli, ledger := idleBot(t, w, h)
			session := string(ledger.SessionID)
			opening := acpNew
			if h == fakeagent.Codex {
				w.AwaitACPRead(acpNew)
				opening = acpResume
			}
			runBot[protocol.Bot](t, cli, "bot set", command.BotSetArgs{Bot: "Ledger", Instructions: protocol.Ptr("Answer in rhymes.")})

			if read := botReads(t, w, app, h, session, "words-1", opening); !strings.Contains(read, standingText(t, "bots/bot-tools", ledger)) || !strings.Contains(read, "Answer in rhymes.") {
				t.Fatalf("the bot's agent reads %q, want the standing text with its name, id and folder, and its instructions", read)
			} else if strings.Contains(read, "attn session rename") {
				t.Fatalf("the bot's agent reads %q, want no line that asks it to rename its session, which renames the bot", read)
			}
			atlas := runBot[protocol.Bot](t, cli, "bot set", command.BotSetArgs{Bot: "Ledger", Name: "Atlas"})
			read := botReads(t, w, app, h, session, "words-2", acpResume)
			if !strings.Contains(read, standingText(t, "bots/bot-tools", atlas)) || strings.Contains(read, "You are Ledger") || !strings.Contains(read, "Answer in rhymes.") || atlas.InstructionsVersion != 1 {
				t.Fatalf("after the rename the bot's agent reads %q, want the standing text with Atlas and the same instructions", read)
			}
		})
	}
}
