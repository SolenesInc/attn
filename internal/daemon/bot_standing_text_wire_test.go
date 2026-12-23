package daemon_test

import (
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// botAskCard is how a bot reads that it asks on the card in its chat.
func botAskCard(t *testing.T, form string) string {
	t.Helper()
	approved, err := fs.ReadFile(prompts.Files(), map[string]string{"tools": "content/session/bot-ask-card.md", "cli": "content/session/bot-ask-card-cli.md"}[form])
	if err != nil {
		t.Fatal(err)
	}
	return strings.TrimSuffix(string(approved), "\n")
}

func standingText(t *testing.T, form string, b protocol.Bot) string {
	t.Helper()
	card := ""
	if !strings.HasPrefix(form, "interview-") {
		card = botAskCard(t, form)
	}
	approved, err := fs.ReadFile(prompts.Files(), "content/session/bot-"+form+".md")
	if err != nil {
		t.Fatal(err)
	}
	return strings.TrimSpace(strings.NewReplacer("{{card}}", card, "{{name}}", b.Name, "{{id}}", b.ID, "{{folder}}", b.Folder).Replace(string(approved)))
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

// idleBotIn is a bot at rest whose agent runs attn's commands as `form` says: as tools or in a
// shell.
func idleBotIn(t *testing.T, h fakeagent.Harness, form string) (*world, *testworld.Peer, *client.Client, protocol.Bot) {
	t.Helper()
	w := newWorld(t, h)
	if form == "cli" {
		w.stop()
		if err := os.WriteFile(filepath.Join(w.Dir, "agent-key"), []byte("damaged"), 0o600); err != nil {
			t.Fatal(err)
		}
		w.start()
	}
	app, cli, ledger := idleBot(t, w, h)
	return w, app, cli, ledger
}

func TestABotReadsHowToInterviewTheUserOnlyWhileItHasNoInstructions(t *testing.T) {
	for _, h := range []fakeagent.Harness{fakeagent.Claude, fakeagent.Codex, fakeagent.OpenCode} {
		for _, form := range []string{"tools", "cli"} {
			t.Run(string(h)+"-"+form, func(t *testing.T) {
				w, app, cli, ledger := idleBotIn(t, h, form)
				session, interview := string(ledger.SessionID), standingText(t, "interview-"+form, ledger)
				if read := botReads(t, w, app, h, session, "words-1", acpNew); !strings.Contains(read, interview) {
					t.Fatalf("a new bot's agent reads %q, want how to interview the user as %s", read, form)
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
}

func TestARoutineRunOfABotWithNoInstructionsReadsNothingAboutAnInterview(t *testing.T) {
	r := newRoutineWorld(t)
	r.hourly("Rent check", "Check the rent.")
	r.run("Rent check")
	read := r.HeadlessTask().Instructions
	if !strings.Contains(read, strings.Replace(standingText(t, "tools", r.bot), botAskCard(t, "tools"), "", 1)) || strings.Contains(read, "Start without instructions") {
		t.Fatalf("a routine run of a bot with no instructions reads %q, want the bot's standing text and nothing about an interview", read)
	}
}

func TestOnlyABotsOwnChatReadsHowToAskOnItsCardInPlaceOfAttnsRulesForEveryAsk(t *testing.T) {
	r := newRoutineWorld(t)
	setSetting(t, r.app, "asks_enabled", "true")
	reads := func(who, read string, card bool) {
		t.Helper()
		if strings.Contains(read, botAskCard(t, "tools")) != card || strings.Contains(read, "## Asking the user") == card {
			t.Errorf("%s reads %q, want how to ask on its card: %v, and attn's rules for every ask: %v", who, read, card, !card)
		}
	}
	reads("a bot in its own chat", botReads(t, r.world, r.app, fakeagent.Claude, string(r.bot.SessionID), "words-1", ""), true)
	r.hourly("Rent check", "Check the rent.")
	r.run("Rent check")
	run := r.HeadlessTask()
	run.Answer("")
	reads("a routine run", run.Instructions, false)
	reads("a chat that is no bot's", botReads(t, r.world, r.app, fakeagent.Claude, chatAtRest(t, r.world, r.app, fakeagent.Claude), "words-2", ""), false)
}

func TestEveryBotReadsTheStandingTextWithItsOwnNameIDAndFolderAndARenamedBotReadsItsNewName(t *testing.T) {
	for _, h := range []fakeagent.Harness{fakeagent.Claude, fakeagent.Codex, fakeagent.OpenCode} {
		for _, form := range []string{"tools", "cli"} {
			t.Run(string(h)+"-"+form, func(t *testing.T) {
				w, app, cli, ledger := idleBotIn(t, h, form)
				session := string(ledger.SessionID)
				opening := acpNew
				if h == fakeagent.Codex {
					w.AwaitACPRead(acpNew)
					opening = acpResume
				}
				runBot[protocol.Bot](t, cli, "bot set", command.BotSetArgs{Bot: "Ledger", Instructions: protocol.Ptr("Answer in rhymes.")})

				if read := botReads(t, w, app, h, session, "words-1", opening); !strings.Contains(read, standingText(t, form, ledger)) || !strings.Contains(read, "Answer in rhymes.") {
					t.Fatalf("the bot's agent reads %q, want the standing text for %s with its name, id and folder, and its instructions", read, form)
				} else if strings.Contains(read, "attn session rename") {
					t.Fatalf("the bot's agent reads %q, want no line that asks it to rename its session, which renames the bot", read)
				}
				atlas := runBot[protocol.Bot](t, cli, "bot set", command.BotSetArgs{Bot: "Ledger", Name: "Atlas"})
				read := botReads(t, w, app, h, session, "words-2", acpResume)
				if !strings.Contains(read, standingText(t, form, atlas)) || strings.Contains(read, "You are Ledger") || !strings.Contains(read, "Answer in rhymes.") || atlas.InstructionsVersion != 1 {
					t.Fatalf("after the rename the bot's agent reads %q, want the standing text with Atlas and the same instructions", read)
				}
			})
		}
	}
}
