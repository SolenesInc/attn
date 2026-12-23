package daemon_test

import (
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func standingText(t *testing.T, form string, b protocol.Bot) string {
	t.Helper()
	approved, err := fs.ReadFile(prompts.Files(), "content/session/bot-"+form+".md")
	if err != nil {
		t.Fatal(err)
	}
	return strings.TrimSpace(strings.NewReplacer("{{name}}", b.Name, "{{id}}", b.ID, "{{folder}}", b.Folder).Replace(string(approved)))
}

func TestEveryBotReadsTheStandingTextWithItsOwnNameIDAndFolderAndARenamedBotReadsItsNewName(t *testing.T) {
	for _, tc := range []struct {
		harness fakeagent.Harness
		reads   func(t *testing.T, w *world, app *testworld.Peer, session, request, opening string) string
	}{
		{fakeagent.Claude, func(t *testing.T, w *world, app *testworld.Peer, session, request, opening string) string {
			mark := sendToChat(t, app, session, request, "hello")
			task := w.HeadlessTask()
			task.Answer("hi")
			turnEnded(app, session, mark)
			return task.Instructions
		}},
		{fakeagent.Codex, func(t *testing.T, w *world, app *testworld.Peer, session, request, opening string) string {
			talkUntilIdle(t, app, session, request, "hello")
			loaded, prompt := w.AwaitACPRead(opening).Instructions, w.AwaitACPRead(acpPrompt).Text
			if request != "words-1" && prompt != loaded+"hello" {
				t.Fatalf("the bot's agent was loaded with %q and prompted with %q, want the same text in front of the words", loaded, prompt)
			}
			return loaded
		}},
		{fakeagent.OpenCode, func(t *testing.T, w *world, app *testworld.Peer, session, request, opening string) string {
			talkUntilIdle(t, app, session, request, "hello")
			return w.AwaitACPRead(acpPrompt).Text
		}},
	} {
		for _, form := range []string{"tools", "cli"} {
			t.Run(string(tc.harness)+"-"+form, func(t *testing.T) {
				w := newWorld(t, tc.harness)
				if form == "cli" {
					w.stop()
					if err := os.WriteFile(filepath.Join(w.Dir, "agent-key"), []byte("damaged"), 0o600); err != nil {
						t.Fatal(err)
					}
					w.start()
				}
				app, cli, ledger := idleBot(t, w, tc.harness)
				session := string(ledger.SessionID)
				opening := acpNew
				if tc.harness == fakeagent.Codex {
					w.AwaitACPRead(acpNew)
					opening = acpResume
				}
				runBot[protocol.Bot](t, cli, "bot set", command.BotSetArgs{Bot: "Ledger", Instructions: protocol.Ptr("Answer in rhymes.")})

				if read := tc.reads(t, w, app, session, "words-1", opening); !strings.Contains(read, standingText(t, form, ledger)) || !strings.Contains(read, "Answer in rhymes.") {
					t.Fatalf("the bot's agent reads %q, want the standing text for %s with its name, id and folder, and its instructions", read, form)
				} else if strings.Contains(read, "attn session rename") {
					t.Fatalf("the bot's agent reads %q, want no line that asks it to rename its session, which renames the bot", read)
				}
				atlas := runBot[protocol.Bot](t, cli, "bot set", command.BotSetArgs{Bot: "Ledger", Name: "Atlas"})
				read := tc.reads(t, w, app, session, "words-2", acpResume)
				if !strings.Contains(read, standingText(t, form, atlas)) || strings.Contains(read, "You are Ledger") || !strings.Contains(read, "Answer in rhymes.") || atlas.InstructionsVersion != 1 {
					t.Fatalf("after the rename the bot's agent reads %q, want the standing text with Atlas and the same instructions", read)
				}
			})
		}
	}
}
