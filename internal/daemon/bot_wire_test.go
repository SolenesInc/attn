package daemon_test

import (
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func turnBotsOn(t *testing.T, app *testworld.Peer) {
	t.Helper()
	for _, key := range []string{"chat_agents_enabled", "modules_enabled", "bots_enabled"} {
		setSetting(t, app, key, "true")
	}
}

func runBot[T any](t *testing.T, cli *client.Client, name string, args any) T {
	t.Helper()
	var out T
	if err := cli.RunCommand(name, "", args, &out); err != nil {
		t.Fatalf("%s: %v", name, err)
	}
	return out
}

// botSets changes the bot's instructions as the bot itself does, so that its agent needs no note about them.
func botSets(t *testing.T, cli *client.Client, b protocol.Bot, text string) {
	t.Helper()
	var changed protocol.Bot
	if err := cli.RunCommand("bot set", b.SessionID, command.BotSetArgs{Bot: b.ID, Instructions: &text}, &changed); err != nil {
		t.Fatalf("bot set by the bot itself: %v", err)
	}
}

func refusedBot(t *testing.T, cli *client.Client, name string, args any) (code, message string) {
	t.Helper()
	var out map[string]any
	err := cli.RunCommand(name, "", args, &out)
	if err == nil {
		t.Fatalf("%s was not refused: %v", name, out)
	}
	return docRefusal(err)
}

func listedBots(t *testing.T, cli *client.Client) []protocol.Bot {
	t.Helper()
	return runBot[protocol.BotListResult](t, cli, "bot ls", command.BotLsArgs{}).Bots
}

func botMessages(id string) map[string]any {
	return map[string]any{
		"bot_new":    protocol.BotNewMessage{Cmd: protocol.CmdBotNew, RequestID: "new-" + id, Name: "Ledger"},
		"bot_set":    protocol.BotSetMessage{Cmd: protocol.CmdBotSet, RequestID: "set-" + id, Bot: "Ledger", Instructions: protocol.Ptr("Rhyme.")},
		"bot_revert": protocol.BotRevertMessage{Cmd: protocol.CmdBotRevert, RequestID: "revert-" + id, Bot: "Ledger", What: protocol.BotTextInstructions},
		"bot_remove": protocol.BotRemoveMessage{Cmd: protocol.CmdBotRemove, RequestID: "remove-" + id, Bot: "Ledger"},
	}
}

func TestEveryWayToMakeChangeOrRemoveABotIsRefusedWithTheSettingThatIsOff(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	agent := launchedToolsCaller(t, w, w.Launched(w.Spawn(app, fakeagent.Claude, w.Path("shop"))))
	commands := map[string]any{
		"bot new":    command.BotNewArgs{Name: "Ledger"},
		"bot set":    command.BotSetArgs{Bot: "Ledger", Instructions: protocol.Ptr("Rhyme.")},
		"bot revert": command.BotRevertArgs{Bot: "Ledger", What: "instructions"},
		"bot remove": command.BotRemoveArgs{Bot: "Ledger"},
		"bot ls":     command.BotLsArgs{},
	}
	tools := map[string]map[string]any{
		"bot_new":    {"name": "Ledger"},
		"bot_set":    {"bot": "Ledger", "instructions": "Rhyme."},
		"bot_revert": {"bot": "Ledger", "what": "instructions"},
		"bot_remove": {"bot": "Ledger"},
	}
	refusesNaming := func(step, setting string) {
		t.Helper()
		for name, args := range commands {
			if _, message := refusedBot(t, cli, name, args); !strings.Contains(message, setting) {
				t.Errorf("%s: attn %s = %q, want a refusal naming %s", step, name, message, setting)
			}
		}
		for tool, args := range tools {
			result, err := agent.call(t, tool, args)
			if err != nil || !result.IsError || !strings.Contains(resultText(result), setting) {
				t.Errorf("%s: the tool %s = %q (%v), want a refusal naming %s", step, tool, resultText(result), err, setting)
			}
		}
		for name, message := range botMessages(setting) {
			request := map[string]string{"bot_new": "new-", "bot_set": "set-", "bot_revert": "revert-", "bot_remove": "remove-"}[name] + setting
			answer := outcomeOf(app, message, request)
			if answer.Outcome != protocol.CommandOutcomeRefused || !strings.Contains(protocol.Deref(answer.Reason), setting) {
				t.Errorf("%s: the app's %s = %+v, want refused naming %s", step, name, answer, setting)
			}
		}
	}

	refusesNaming("with every setting off", "bots_enabled")
	setSetting(t, app, "bots_enabled", "true")
	refusesNaming("with bots on and chats off", "chat_agents_enabled")
	setSetting(t, app, "chat_agents_enabled", "true")
	refusesNaming("with bots and chats on and modules off", "modules_enabled")
	setSetting(t, app, "modules_enabled", "true")
	if bots := listedBots(t, cli); len(bots) != 0 {
		t.Fatalf("with every setting on and no bot made, bot ls = %+v", bots)
	}
}

func TestABotIsMadeWithItsChatAndFolderAndItsChatClosesOnlyWhenTheBotIsRemoved(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	turnBotsOn(t, app)

	made := runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Ledger"})
	if filepath.Base(made.Folder) != "ledger" || filepath.Base(filepath.Dir(made.Folder)) != "bots" {
		t.Errorf("the new bot's folder is %s, want <Notebook>/bots/ledger", made.Folder)
	}
	if info, err := os.Stat(made.Folder); err != nil || !info.IsDir() {
		t.Fatalf("the bot folder %s: %v", made.Folder, err)
	}
	chat := testworld.AwaitSession(app, string(made.SessionID), func(s protocol.Session) bool {
		return s.Kind == protocol.SessionKindChat && s.Label == "Ledger" && protocol.Deref(s.Bot) == made.ID && string(s.Directory) == made.Folder
	})
	if chat.Agent != "claude" {
		t.Errorf("the bot chat runs %s, want the new chat default, claude", chat.Agent)
	}
	testworld.Await(app, protocol.EventBotsUpdated, func(m protocol.BotsUpdatedMessage) bool {
		return len(m.Bots) == 1 && m.Bots[0].ID == made.ID
	})

	if code, message := refusedBot(t, cli, "bot new", command.BotNewArgs{Name: "LEDGER"}); code != "exists" {
		t.Errorf("a second bot named LEDGER = %s %q, want exists", code, message)
	}
	if code, _ := refusedBot(t, cli, "bot new", command.BotNewArgs{Name: made.ID}); code != "bad_name" {
		t.Errorf("a bot named like an id = %s, want bad_name", code)
	}

	closing := outcomeOf(app, protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: made.SessionID, RequestID: protocol.Ptr("close-bot-chat")}, "close-bot-chat")
	if closing.Outcome != protocol.CommandOutcomeRefused || !strings.Contains(protocol.Deref(closing.Reason), "attn bot remove") {
		t.Errorf("closing the bot chat = %+v, want refused saying to remove the bot", closing)
	}
	if _, err := cli.AgentClose(string(made.SessionID), made.SessionID, "done"); err == nil {
		t.Errorf("the bot chat closed itself, want it refused while the bot exists")
	}

	renamed := outcomeOf(app, protocol.RenameSessionMessage{Cmd: protocol.CmdRenameSession, SessionID: made.SessionID, Label: "Books", RequestID: protocol.Ptr("rename-bot-chat")}, "rename-bot-chat")
	if renamed.Outcome != protocol.CommandOutcomeOk {
		t.Fatalf("renaming the bot chat = %+v, want ok", renamed)
	}
	if shown := runBot[protocol.Bot](t, cli, "bot show", command.BotShowArgs{Bot: "books"}); shown.ID != made.ID || shown.Name != "Books" {
		t.Errorf("after the chat was renamed Books, bot show books = %+v", shown)
	}
	runBot[protocol.Bot](t, cli, "bot set", command.BotSetArgs{Bot: made.ID, Name: "Ledger"})
	testworld.AwaitSession(app, string(made.SessionID), func(s protocol.Session) bool { return s.Label == "Ledger" })

	removed := runBot[protocol.BotRemoveResult](t, cli, "bot remove", command.BotRemoveArgs{Bot: "ledger"})
	if removed.Bot != made.ID {
		t.Errorf("bot remove = %+v, want %s", removed, made.ID)
	}
	awaitClosed(app, string(made.SessionID))
	if bots := listedBots(t, cli); len(bots) != 0 {
		t.Errorf("after the remove, bot ls = %+v", bots)
	}
	if _, err := os.Stat(made.Folder); err != nil {
		t.Errorf("the removed bot's folder %s is gone: %v", made.Folder, err)
	}
	again := runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Ledger"})
	if filepath.Base(again.Folder) != "ledger-2" {
		t.Errorf("a new Ledger beside the kept folder has the folder %s, want ledger-2", again.Folder)
	}
}

func TestABotsInstructionsAreSetFromTheCommandTheToolAndTheApp(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	turnBotsOn(t, app)
	agent := launchedToolsCaller(t, w, w.Launched(w.Spawn(app, fakeagent.Claude, w.Path("shop"))))

	result, err := agent.call(t, "bot_new", map[string]any{"name": "Atlas"})
	if err != nil || result.IsError {
		t.Fatalf("the tool bot_new = %q (%v)", resultText(result), err)
	}
	set := runBot[protocol.Bot](t, cli, "bot set", command.BotSetArgs{Bot: "atlas", Instructions: protocol.Ptr("Answer in one line."), Description: protocol.Ptr("Plans the day")})
	if set.Instructions != "Answer in one line." || set.InstructionsVersion != 1 || protocol.Deref(set.Description) != "Plans the day" {
		t.Errorf("bot set = %+v, want the instructions at version 1 and the description", set)
	}
	if same := runBot[protocol.Bot](t, cli, "bot set", command.BotSetArgs{Bot: "atlas", Instructions: protocol.Ptr("Answer in one line.")}); same.InstructionsVersion != 1 {
		t.Errorf("setting the same instructions again counts version %d, want 1", same.InstructionsVersion)
	}
	if code, _ := refusedBot(t, cli, "bot set", command.BotSetArgs{Bot: "atlas"}); code != "nothing_to_set" {
		t.Errorf("bot set with nothing = %s, want nothing_to_set", code)
	}
	if result, err := agent.call(t, "bot_set", map[string]any{"bot": "atlas", "instructions": "Answer in Portuguese."}); err != nil || result.IsError {
		t.Fatalf("the tool bot_set = %q (%v)", resultText(result), err)
	}
	if answer := outcomeOf(app, protocol.BotSetMessage{Cmd: protocol.CmdBotSet, RequestID: "app-set", Bot: "Atlas", Instructions: protocol.Ptr("Answer in French.")}, "app-set"); answer.Outcome != protocol.CommandOutcomeOk {
		t.Fatalf("the app's bot_set = %+v", answer)
	}
	shown := runBot[protocol.Bot](t, cli, "bot show", command.BotShowArgs{Bot: "Atlas"})
	if shown.Instructions != "Answer in French." || shown.InstructionsVersion != 3 {
		t.Errorf("after the tool and the app set it, bot show = %q at version %d, want French at version 3", shown.Instructions, shown.InstructionsVersion)
	}
	if result, err := agent.call(t, "bot_remove", map[string]any{"bot": "atlas"}); err != nil || result.IsError {
		t.Fatalf("the tool bot_remove = %q (%v)", resultText(result), err)
	}
	awaitClosed(app, string(shown.SessionID))
	if answer := outcomeOf(app, protocol.BotRemoveMessage{Cmd: protocol.CmdBotRemove, RequestID: "app-remove", Bot: "Atlas"}, "app-remove"); answer.Outcome != protocol.CommandOutcomeRefused {
		t.Errorf("the app removing a bot that is gone = %+v, want refused", answer)
	}
	if answer := outcomeOf(app, protocol.BotNewMessage{Cmd: protocol.CmdBotNew, RequestID: "app-new", Name: "Atlas"}, "app-new"); answer.Outcome != protocol.CommandOutcomeOk {
		t.Fatalf("the app's bot_new = %+v", answer)
	}
	if bots := listedBots(t, cli); len(bots) != 1 || bots[0].Name != "Atlas" {
		t.Errorf("after the app made Atlas again, bot ls = %+v", bots)
	}
}

func TestABotOnAnACPChatGetsItsInstructionsAndEachChangeWithTheNextMessageOnly(t *testing.T) {
	for _, tc := range []struct {
		name      string
		harness   fakeagent.Harness
		runs      string
		inSession bool
		commands  []string
	}{
		{name: "codex", harness: fakeagent.Codex, inSession: true},
		{name: "opencode", harness: fakeagent.OpenCode, commands: []string{"/init"}},
		{name: "codex-that-takes-no-system-prompt", harness: fakeagent.Codex, runs: fakeagent.OpenCodeACPAgentName, commands: []string{"/init"}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			w := newWorld(t, tc.harness)
			app, cli := w.App(), w.Client()
			turnBotsOn(t, app)
			if tc.runs != "" {
				setSetting(t, app, string(tc.harness)+"_chat_executable", filepath.Join(w.Dir, "bin", tc.runs))
			}
			setSetting(t, app, "new_chat_harness", string(tc.harness))
			made := runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Ledger"})
			session := string(made.SessionID)
			testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
			initialSession := w.AwaitACPRead("session/new").Instructions
			if tc.inSession && !strings.Contains(initialSession, "Ledger") {
				t.Fatalf("initial session/new took %q, want bot identity instructions", initialSession)
			}
			if !tc.inSession && initialSession != "" {
				t.Fatalf("initial session/new took %q, want empty in-session instructions", initialSession)
			}
			instruct := func(text string) { botSets(t, cli, made, text) }
			said := 0
			prompted := func(words string) string {
				said++
				talkUntilIdle(t, app, session, fmt.Sprint("words-", said), words)
				return w.AwaitACPRead(acpPrompt).Text
			}
			readsOnce := func(prompt, words, want string, gone ...string) {
				t.Helper()
				if strings.Count(prompt, want) != 1 || !strings.HasSuffix(prompt, words) {
					t.Fatalf("after the change the bot's prompt is %q, want %q once in front of %q", prompt, want, words)
				}
				texts := []string{prompt}
				if tc.inSession {
					texts = append(texts, w.AwaitACPRead("session/resume").Instructions)
				}
				for _, text := range texts {
					if !strings.Contains(text, want) || slices.ContainsFunc(gone, func(old string) bool { return strings.Contains(text, old) }) {
						t.Fatalf("after the change the bot's agent took %q, want %q and nothing of %q", text, want, gone)
					}
				}
			}

			instruct("Answer in rhymes.")
			first := prompted("hello")
			if tc.inSession {
				if resumed := w.AwaitACPRead("session/resume").Instructions; !strings.Contains(resumed, "Answer in rhymes.") || first != "hello" {
					t.Fatalf("session/resume took %q and first prompt = %q, want instructions in session and plain prompt", resumed, first)
				}
			} else {
				readsOnce(first, "hello", "Answer in rhymes.")
			}
			instruct("Answer in one word.")
			readsOnce(prompted("and now?"), "and now?", "Answer in one word.", "Answer in rhymes.")
			if third := prompted("still there?"); third != "still there?" {
				t.Fatalf("with no change the bot's prompt is %q, want the message alone", third)
			}
			instruct("")
			readsOnce(prompted("plainly now?"), "plainly now?", "instructions were cleared", "Answer in one word.")
			for _, command := range tc.commands {
				instruct("Answer after " + command)
				if got := prompted(command); got != command {
					t.Fatalf("after a change the agent's command arrives as %q, want %q alone, as text in front makes it no command", got, command)
				}
				readsOnce(prompted("and after it?"), "and after it?", "Answer after "+command)
			}
		})
	}
}

func TestABotOnACodexChatReadsAChangeOnceAcrossRestartsAndACompaction(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, _, ledger := idleBot(t, w, fakeagent.Codex)
	session := string(ledger.SessionID)
	instruct := func(text string) { botSets(t, w.Client(), ledger, text) }
	said := 0
	prompted := func(words string) string {
		said++
		talkUntilIdle(t, app, session, fmt.Sprint("words-", said), words)
		return w.AwaitACPRead(acpPrompt).Text
	}
	plain := func(when, words string) {
		t.Helper()
		if got := prompted(words); got != words {
			t.Fatalf("%s the agent's prompt is %q, want the words alone", when, got)
		}
	}
	restart := func() {
		w.restart()
		app = w.App()
		testworld.AwaitSessionFromConnect(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	}

	plain("in a new chat", "hello")
	restart()
	plain("after a restart with no change", "still there?")

	instruct("Answer in one word.")
	restart()
	if got := prompted("and now?"); strings.Count(got, "Answer in one word.") != 1 || !strings.HasSuffix(got, "and now?") {
		t.Fatalf("after a change and a restart the agent's prompt is %q, want the new instructions once in front of the words", got)
	}
	restart()
	plain("after a restart since it read the change", "and again?")

	instruct("Answer in French.")
	w.DropACPReads(acpResume)
	plain("with a compaction next after a change", "/compact")
	if resumed := w.AwaitACPRead(acpResume).Instructions; !strings.Contains(resumed, "Answer in French.") {
		t.Fatalf("before the compaction the agent resumed with %q, want the changed instructions, which the compaction puts in the chat", resumed)
	}
	plain("after the compaction", "bonjour?")
}

func TestABotOnAnACPChatGetsInstructionsOnceWhenBotSetRunsDuringSessionNew(t *testing.T) {
	for _, tc := range []struct {
		harness   fakeagent.Harness
		inSession bool
	}{
		{harness: fakeagent.Codex, inSession: true},
		{harness: fakeagent.OpenCode, inSession: false},
	} {
		t.Run(string(tc.harness), func(t *testing.T) {
			w := newWorld(t, tc.harness)
			app, cli := w.App(), w.Client()
			turnBotsOn(t, app)
			setSetting(t, app, "new_chat_harness", string(tc.harness))

			release := w.HoldACPSessionNew()

			made := runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Ledger"})
			session := string(made.SessionID)
			initialSession := w.AwaitACPRead("session/new").Instructions
			if strings.Contains(initialSession, "Answer in rhymes.") {
				t.Fatalf("initial session/new already carried Answer in rhymes.: %q", initialSession)
			}

			runBot[protocol.Bot](t, cli, "bot set", command.BotSetArgs{Bot: "Ledger", Instructions: protocol.Ptr("Answer in rhymes.")})
			release()

			talkUntilIdle(t, app, session, "words-1", "hello")
			if tc.inSession {
				resumed := w.AwaitACPRead("session/resume").Instructions
				first := w.AwaitACPRead(acpPrompt).Text
				if !strings.Contains(resumed, "Answer in rhymes.") || first != "hello" {
					t.Fatalf("after bot set during session/new, session/resume = %q and first prompt = %q, want instructions once in session/resume and plain prompt", resumed, first)
				}
			} else {
				first := w.AwaitACPRead(acpPrompt).Text
				if !strings.Contains(first, "Answer in rhymes.") || !strings.HasSuffix(first, "hello") {
					t.Fatalf("after bot set during session/new, first prompt = %q, want instructions once in front of hello", first)
				}
				talkUntilIdle(t, app, session, "words-2", "second")
				if second := w.AwaitACPRead(acpPrompt).Text; second != "second" {
					t.Fatalf("second prompt = %q, want plain second without repeating instructions", second)
				}
			}
		})
	}
}

func TestABotChatClosesOnceBotsAreTurnedOffAndTakesItsBotWithIt(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	turnBotsOn(t, app)
	made := runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Ledger"})
	testworld.AwaitSession(app, string(made.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	setSetting(t, app, "bots_enabled", "false")
	closing := outcomeOf(app, protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: made.SessionID, RequestID: protocol.Ptr("close-bot-chat")}, "close-bot-chat")
	if closing.Outcome != protocol.CommandOutcomeOk {
		t.Fatalf("with bots off, closing the bot chat = %+v, want it closed", closing)
	}

	setSetting(t, app, "bots_enabled", "true")
	if listed := runBot[protocol.BotListResult](t, cli, "bot ls", command.BotLsArgs{}); len(listed.Bots) != 0 {
		t.Fatalf("after its chat closed with bots off, bot ls = %+v, want no bot", listed.Bots)
	}
	if info, err := os.Stat(made.Folder); err != nil || !info.IsDir() {
		t.Fatalf("the bot folder %s after its chat closed: %v, want it kept", made.Folder, err)
	}
}

func TestEveryClaudeChatVersionsInstructionsAndReconcilesInstructionDrift(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "chat_agents_enabled", "true")
	idle := func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle }

	plain := acpChat(t, w, app, fakeagent.Claude, "")
	testworld.AwaitSession(app, plain, idle)
	mark := sendToChat(t, app, plain, "plain-1", "hello")
	first := w.HeadlessTask()
	if first.Snapshot == nil || *first.Snapshot {
		t.Errorf("plain chat launched Claude with systemPromptSnapshot=%v, want false", first.Snapshot)
	}
	initialInstructions := first.Instructions
	first.Answer("hi")
	turnEnded(app, plain, mark)

	turnBotsOn(t, app)
	first.AwaitExited()

	mark = sendToChat(t, app, plain, "plain-2", "after views")
	second := w.HeadlessTask()
	if second.Snapshot == nil || *second.Snapshot {
		t.Errorf("resumed plain chat launched Claude with systemPromptSnapshot=%v, want false", second.Snapshot)
	}
	if second.Instructions == initialInstructions || second.Prompt != "after views" {
		t.Fatalf("non-bot chat after modules_enabled change: instructions changed=%v prompt=%q, want updated instructions and plain prompt", second.Instructions != initialInstructions, second.Prompt)
	}
	second.Answer("updated")
	turnEnded(app, plain, mark)

	made := runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Ledger"})
	testworld.AwaitSession(app, string(made.SessionID), idle)
	requireTalked(t, "a send to the bot", talkToChat(app, "bot-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "bot-1", SessionID: made.SessionID, Text: "hello"}))
	bot := w.HeadlessTask()
	if bot.Snapshot == nil || *bot.Snapshot {
		t.Errorf("a bot's chat launched Claude asking for systemPromptSnapshot %v, want it off", bot.Snapshot)
	}
	bot.Answer("hi")
}

func TestNonBotACPChatReconcilesInstructionDriftAcrossSettingChanges(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	setSetting(t, app, "chat_agents_enabled", "true")
	session := acpChat(t, w, app, fakeagent.Codex, "hello")
	initial := w.AwaitACPRead("session/new").Instructions
	if first := w.AwaitACPRead(acpPrompt).Text; first != "hello" {
		t.Fatalf("first prompt = %q, want plain hello", first)
	}
	idleRows(t, app, session, 0)

	setSetting(t, app, "modules_enabled", "true")
	talkUntilIdle(t, app, session, "words-2", "after views")
	resumed := w.AwaitACPRead("session/resume").Instructions
	if !strings.Contains(resumed, "surface_open") {
		t.Errorf("session/resume appended %q, want attn's intent map with the setting's rows", resumed)
	}
	if resumed == initial {
		t.Fatalf("non-bot Codex ACP chat did not receive updated instructions on session/resume after modules_enabled changed")
	}
	if second := w.AwaitACPRead(acpPrompt).Text; second != resumed+"after views" {
		t.Fatalf("second prompt = %q, want the updated instructions in front of 'after views'", second)
	}

	setSetting(t, app, "bots_enabled", "true")
	talkUntilIdle(t, app, session, "words-3", "after bots")
	resumed = w.AwaitACPRead("session/resume").Instructions
	if third := w.AwaitACPRead(acpPrompt).Text; third != resumed+"after bots" {
		t.Fatalf("third prompt = %q, want the updated instructions in front of 'after bots'", third)
	}
	talkUntilIdle(t, app, session, "words-4", "after nothing")
	if fourth := w.AwaitACPRead(acpPrompt).Text; fourth != "after nothing" {
		t.Fatalf("fourth prompt = %q, want plain 'after nothing'", fourth)
	}
}

func TestAClaudeChatKeepsItsAgentThroughASettingChangeWhileBackgroundWorkRuns(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session := claudeChatFake().idle(t, w, app)

	mark := sendToChat(t, app, session, "words-1", "start background work")
	first := w.HeadlessTask()
	first.AnswerWithCacheThenIdle("started", 1_000, 5*time.Minute, "bg-1")
	restsOnBackground(app, session, mark)
	w.HeadlessTask().SetBackgroundTasks("bg-1")

	setSetting(t, app, "bots_enabled", "true")
	mark = sendToChat(t, app, session, "words-2", "how is it going?")
	second := w.HeadlessTask()
	if second.Prompt != "how is it going?" || !slices.Equal(second.Argv, first.Argv) {
		t.Fatalf("with background work running, a message after bots_enabled reached Claude as %q in a process with %q, want the process that runs the work, %q", second.Prompt, second.Argv, first.Argv)
	}
	second.AnswerWithCacheThenIdle("still going", 1_000, 5*time.Minute, "bg-1")
	restsOnBackground(app, session, mark)

	w.HeadlessTask().SetBackgroundTasks()
	first.AwaitExited()
	mark = sendToChat(t, app, session, "words-3", "and now?")
	third := w.HeadlessTask()
	if slices.Equal(third.Argv, first.Argv) {
		t.Fatalf("once the background work ended Claude still runs with %q, want it resumed with the new commands", third.Argv)
	}
	third.Answer("done")
	turnEnded(app, session, mark)
}

func TestSwitchingProfilesSendsThatProfilesBots(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	turnBotsOn(t, app)
	original := app.SelectedProfile()

	ledger := runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Ledger"})
	testworld.Await(app, protocol.EventBotsUpdated, func(m protocol.BotsUpdatedMessage) bool {
		return string(m.ProfileID) == original && len(m.Bots) == 1 && m.Bots[0].ID == ledger.ID
	})

	side := createProfile(app, "Side")
	selectProfile(app, string(side.ID))
	testworld.Await(app, protocol.EventBotsUpdated, func(m protocol.BotsUpdatedMessage) bool {
		return m.ProfileID == side.ID && len(m.Bots) == 0
	})

	selectProfile(app, original)
	testworld.Await(app, protocol.EventBotsUpdated, func(m protocol.BotsUpdatedMessage) bool {
		return string(m.ProfileID) == original && len(m.Bots) == 1 && m.Bots[0].ID == ledger.ID
	})
}

func TestABotsInstructionsReconcileOnContinueDuringARunAndAcrossRestartAfterCompaction(t *testing.T) {
	t.Run("claude-continue-and-running-turn", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude)
		app, cli := w.App(), w.Client()
		turnBotsOn(t, app)
		made := runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Ledger"})
		session := string(made.SessionID)
		testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
		runBot[protocol.Bot](t, cli, "bot set", command.BotSetArgs{Bot: "Ledger", Instructions: protocol.Ptr("Answer in rhymes.")})

		mark := sendToChat(t, app, session, "words-1", "hello")
		first := w.HeadlessTask()
		if !strings.Contains(first.Instructions, "Answer in rhymes.") {
			t.Fatalf("first turn instructions = %q, want Answer in rhymes.", first.Instructions)
		}
		requireTalked(t, "stop", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: made.SessionID}))
		turnEnded(app, session, mark)

		runBot[protocol.Bot](t, cli, "bot set", command.BotSetArgs{Bot: "Ledger", Instructions: protocol.Ptr("Answer in haiku.")})
		requireTalked(t, "continue", talkToChat(app, "cont-1", protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: "cont-1", SessionID: made.SessionID}))
		first.AwaitExited()
		second := w.HeadlessTask()
		if !strings.Contains(second.Instructions, "Answer in haiku.") {
			t.Fatalf("after bot set before Continue, instructions = %q, want Answer in haiku.", second.Instructions)
		}

		runBot[protocol.Bot](t, cli, "bot set", command.BotSetArgs{Bot: "Ledger", Instructions: protocol.Ptr("Answer in emojis.")})
		second.Answer("haiku done")
		second.AwaitExited()
		sendToChat(t, app, session, "words-3", "next")
		third := w.HeadlessTask()
		if !strings.Contains(third.Instructions, "Answer in emojis.") {
			t.Fatalf("after bot set during a running turn, instructions = %q, want Answer in emojis.", third.Instructions)
		}
		third.Answer("ok")
	})

	for _, tc := range []struct {
		name           string
		harness        fakeagent.Harness
		wantReinjected bool
	}{
		{"codex-session-instructed", fakeagent.Codex, false},
		{"opencode-prompt-instructed", fakeagent.OpenCode, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			w := newWorld(t, tc.harness)
			app, cli := w.App(), w.Client()
			turnBotsOn(t, app)
			setSetting(t, app, "new_chat_harness", string(tc.harness))
			made := runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Ledger"})
			session := string(made.SessionID)
			testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
			runBot[protocol.Bot](t, cli, "bot set", command.BotSetArgs{Bot: "Ledger", Instructions: protocol.Ptr("Answer in rhymes.")})

			talkUntilIdle(t, app, session, "words-1", "context 200000 258400")
			w.AwaitACPRead(acpPrompt)
			talkUntilIdle(t, app, session, "compact-1", "/compact")
			w.AwaitACPRead(acpPrompt)

			w.restart()
			app = w.App()
			testworld.AwaitSessionFromConnect(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

			talkUntilIdle(t, app, session, "words-2", "after restart")
			after := w.AwaitACPRead(acpPrompt).Text
			if got := strings.Contains(after, "Answer in rhymes."); got != tc.wantReinjected {
				t.Fatalf("after compaction + daemon restart, %s prompt = %q, want reinjected=%v", tc.harness, after, tc.wantReinjected)
			}

			cli = w.Client()
			botSets(t, cli, made, "Answer in ALL CAPS.")
			w.restart()
			app = w.App()
			testworld.AwaitSessionFromConnect(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

			w.DropACPReads("session/resume")
			talkUntilIdle(t, app, session, "words-3", "after change and restart")
			if tc.wantReinjected {
				afterChange := w.AwaitACPRead(acpPrompt).Text
				if !strings.Contains(afterChange, "Answer in ALL CAPS.") || strings.Contains(afterChange, "Answer in rhymes.") || !strings.HasSuffix(afterChange, "after change and restart") {
					t.Fatalf("after instructions change + daemon restart, %s prompt = %q, want new instructions in front of the message", tc.harness, afterChange)
				}
			} else {
				resumed := w.AwaitACPRead("session/resume").Instructions
				afterChange := w.AwaitACPRead(acpPrompt).Text
				if !strings.Contains(resumed, "Answer in ALL CAPS.") || strings.Contains(resumed, "Answer in rhymes.") || afterChange != resumed+"after change and restart" {
					t.Fatalf("after instructions change + daemon restart, %s session/resume = %q and prompt = %q, want updated instructions in session and in front of the message", tc.harness, resumed, afterChange)
				}
			}
		})
	}

	t.Run("bot-set-name-collision-does-not-mutate-model", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude)
		app, cli := w.App(), w.Client()
		turnBotsOn(t, app)
		ledger := runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Ledger"})
		runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Atlas"})
		testworld.AwaitSession(app, string(ledger.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

		if code, _ := refusedBot(t, cli, "bot set", command.BotSetArgs{Bot: "Ledger", Name: "Atlas", Model: "claude-sonnet-fake"}); code != "exists" {
			t.Fatalf("bot set colliding name = %s, want exists", code)
		}
		if got := answerTo(t, app, string(ledger.SessionID), "words-1", "model"); got != "on claude-opus-fake at default" {
			t.Fatalf("after refused bot set, Ledger ran %q, want original default model unchanged", got)
		}
	})
}

func TestBotEditReconcilesChatWithoutConnectedWSClients(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	turnBotsOn(t, app)
	made := runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Ledger"})
	session := string(made.SessionID)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	runBot[protocol.Bot](t, cli, "bot set", command.BotSetArgs{Bot: "Ledger", Instructions: protocol.Ptr("Answer in rhymes.")})

	mark := sendToChat(t, app, session, "words-1", "hello")
	first := w.HeadlessTask()
	if !strings.Contains(first.Instructions, "Answer in rhymes.") {
		t.Fatalf("first turn instructions = %q, want Answer in rhymes.", first.Instructions)
	}
	first.Answer("hi")
	turnEnded(app, session, mark)

	app.Close()
	w.restart()

	runBot[protocol.Bot](t, w.Client(), "bot set", command.BotSetArgs{Bot: "Ledger", Instructions: protocol.Ptr("Answer in haiku.")})
	first.AwaitExited()

	app = w.App()
	testworld.AwaitSessionFromConnect(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	mark = sendToChat(t, app, session, "words-2", "next")
	second := w.HeadlessTask()
	if !strings.Contains(second.Instructions, "Answer in haiku.") || strings.Contains(second.Instructions, "Answer in rhymes.") {
		t.Fatalf("after headless bot set, instructions = %q, want Answer in haiku.", second.Instructions)
	}
	second.Answer("ok")
	turnEnded(app, session, mark)
}
