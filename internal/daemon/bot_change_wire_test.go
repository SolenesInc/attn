package daemon_test

import (
	"encoding/json"
	"fmt"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// idleBot is a bot named Ledger whose bot chat runs on h and has said nothing yet.
func idleBot(t *testing.T, w *world, h fakeagent.Harness) (*testworld.Peer, *client.Client, protocol.Bot) {
	t.Helper()
	app, cli := w.App(), w.Client()
	return app, cli, newBotOn(t, app, cli, h)
}

func newBotOn(t *testing.T, app *testworld.Peer, cli *client.Client, h fakeagent.Harness) protocol.Bot {
	t.Helper()
	turnBotsOn(t, app)
	setSetting(t, app, "new_chat_harness", string(h))
	if h == fakeagent.Attnx {
		setSetting(t, app, "new_chat_model", terraInAttnx)
	}
	made := runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Ledger"})
	testworld.AwaitSession(app, string(made.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	return made
}

func setFromPage(t *testing.T, app *testworld.Peer, request string, msg protocol.BotSetMessage) {
	t.Helper()
	msg.Cmd, msg.RequestID, msg.Bot = protocol.CmdBotSet, request, "Ledger"
	if answer := outcomeOf(app, msg, request); answer.Outcome != protocol.CommandOutcomeOk {
		t.Fatalf("the page's change %s = %+v, want ok", request, answer)
	}
}

// changeCards are the change cards of the bot's chat, oldest first, as "<title> <what> <version>".
func changeCards(t *testing.T, app *testworld.Peer, b protocol.Bot) []string {
	t.Helper()
	var cards []string
	for _, r := range readChatRows(t, app, protocol.ChatRowsMessage{SessionID: b.SessionID}).Rows {
		if r.Tag != "card" {
			continue
		}
		var subject struct {
			Bot     string `json:"bot"`
			What    string `json:"what"`
			Version int    `json:"version"`
		}
		if err := json.Unmarshal(r.CardSubject, &subject); err != nil {
			t.Fatalf("the card's subject %s: %v", r.CardSubject, err)
		}
		if r.Module != "bots" || r.Screen != "change" || subject.Bot != b.ID {
			t.Fatalf("the bot chat holds the card %+v (subject %s), want bots/change for %s", r, r.CardSubject, b.ID)
		}
		cards = append(cards, fmt.Sprintf("%s %s %d", r.Text, subject.What, subject.Version))
	}
	return cards
}

func requireCards(t *testing.T, app *testworld.Peer, b protocol.Bot, step string, want ...string) {
	t.Helper()
	if got := changeCards(t, app, b); !slices.Equal(got, want) {
		t.Fatalf("%s: the bot chat's cards are %q, want %q", step, got, want)
	}
}

func shownBot(t *testing.T, cli *client.Client) protocol.Bot {
	t.Helper()
	return runBot[protocol.Bot](t, cli, "bot show", command.BotShowArgs{Bot: "Ledger"})
}

func keptVersions(b protocol.Bot, what protocol.BotText) []protocol.BotVersion {
	return slices.DeleteFunc(slices.Clone(b.Versions), func(v protocol.BotVersion) bool { return v.What != what })
}

func TestEachChangeOfABotsTextByTheBotOrTheUserIsAVersionWithOneCardInItsChat(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli, ledger := idleBot(t, w, fakeagent.Codex)

	setFromPage(t, app, "page-1", protocol.BotSetMessage{Instructions: protocol.Ptr("Warn 3 days before."), Description: protocol.Ptr("Tracks subscriptions")})
	requireCards(t, app, ledger, "after the page set both texts", "Wrote instructions instructions 1", "Set description description 1")

	rows := talkUntilIdle(t, app, string(ledger.SessionID), "words-1", "run attn bot set Ledger --description 'Tracks subscriptions and renewals'")
	if last := rows[len(rows)-1]; last.Tag != "card" || last.Text != "Updated description" {
		t.Fatalf("after the bot changed its description in a run, the chat ends with %+v, want that change's card after the answer", last)
	}
	before := changeCards(t, app, ledger)

	setFromPage(t, app, "page-same", protocol.BotSetMessage{Instructions: protocol.Ptr("Warn 3 days before."), Description: protocol.Ptr("Tracks subscriptions and renewals")})
	runBot[protocol.Bot](t, cli, "bot set", command.BotSetArgs{Bot: "Ledger", Name: "Ledger", Instructions: protocol.Ptr("Warn 3 days before.")})
	requireCards(t, app, ledger, "after the same texts were set again", before...)

	for n := 2; n <= 11; n++ {
		runBot[protocol.Bot](t, cli, "bot set", command.BotSetArgs{Bot: "Ledger", Instructions: protocol.Ptr(fmt.Sprintf("Warn %d days before.", n))})
	}
	shown := shownBot(t, cli)
	kept := keptVersions(shown, protocol.BotTextInstructions)
	if len(kept) != 10 || kept[0].Version != 11 || kept[0].Text != "Warn 11 days before." || kept[9].Version != 2 || shown.InstructionsVersion != 11 {
		t.Errorf("after 11 versions attn keeps %+v, want the 10 newest, 11 to 2", kept)
	}
	if described := keptVersions(shown, protocol.BotTextDescription); len(described) != 2 || described[1].Text != "Tracks subscriptions" || shown.DescriptionVersion != 2 {
		t.Errorf("the description keeps %+v, want both its versions", described)
	}
	if cards := changeCards(t, app, ledger); len(cards) != 13 || cards[0] != "Wrote instructions instructions 1" || cards[12] != "Updated instructions instructions 11" {
		t.Errorf("after 13 changes the bot chat's cards are %q, want one for each, the dropped version's included", cards)
	}

	runBot[protocol.Bot](t, cli, "bot set", command.BotSetArgs{Bot: "Ledger", Instructions: protocol.Ptr("")})
	if cards := changeCards(t, app, ledger); cards[len(cards)-1] != "Cleared instructions instructions 12" {
		t.Errorf("after the instructions were cleared the last card is %q", cards[len(cards)-1])
	}
	told := testworld.Request(app, protocol.BotVersionsGetMessage{Cmd: protocol.CmdBotVersionsGet, Bot: ledger.ID}, protocol.EventBotVersions, func(m protocol.BotVersionsMessage) bool { return m.Bot == ledger.ID })
	if now := shownBot(t, cli); fmt.Sprint(told.Versions) != fmt.Sprint(now.Versions) {
		t.Errorf("the app reads the versions %+v, want the %+v bot show reads", told.Versions, now.Versions)
	}
}

func TestRevertBringsBackTheTextFromBeforeTheNewestChangeFromTheCardTheCommandAndTheTool(t *testing.T) {
	w := newWorld(t, fakeagent.Codex, fakeagent.Claude)
	app, cli, ledger := idleBot(t, w, fakeagent.Codex)
	agent := launchedToolsCaller(t, w, w.Launched(w.Spawn(app, fakeagent.Claude, w.Path("shop"))))
	fromCard := func(request string, version int) protocol.CommandOutcomeEvent {
		t.Helper()
		return outcomeOf(app, protocol.BotRevertMessage{Cmd: protocol.CmdBotRevert, RequestID: request, Bot: ledger.ID, What: protocol.BotTextInstructions, Version: protocol.Ptr(version)}, request)
	}

	if code, _ := refusedBot(t, cli, "bot revert", command.BotRevertArgs{Bot: "Ledger", What: "instructions"}); code != "nothing_to_revert" {
		t.Errorf("reverting instructions nobody wrote = %s, want nothing_to_revert", code)
	}
	setFromPage(t, app, "page-1", protocol.BotSetMessage{Instructions: protocol.Ptr("Warn 3 days before.")})
	setFromPage(t, app, "page-2", protocol.BotSetMessage{Instructions: protocol.Ptr("Warn 7 days before.")})

	stale := fromCard("card-stale", 1)
	if stale.Outcome != protocol.CommandOutcomeRefused || !strings.Contains(protocol.Deref(stale.Reason), "version 1 is not the newest") {
		t.Errorf("reverting from an older change's card = %+v, want it refused", stale)
	}
	if code, _ := refusedBot(t, cli, "bot revert", command.BotRevertArgs{Bot: "Ledger", What: "instructions", Version: protocol.Ptr(int64(1))}); code != "not_newest" {
		t.Errorf("bot revert of version 1 = %s, want not_newest", code)
	}
	if shown := shownBot(t, cli); shown.Instructions != "Warn 7 days before." || shown.InstructionsVersion != 2 {
		t.Fatalf("after the refusals the bot reads %q at version %d, want it unchanged", shown.Instructions, shown.InstructionsVersion)
	}

	if answer := fromCard("card-newest", 2); answer.Outcome != protocol.CommandOutcomeOk {
		t.Fatalf("Revert on the newest card = %+v, want ok", answer)
	}
	shown := shownBot(t, cli)
	if newest := shown.Versions[0]; shown.Instructions != "Warn 3 days before." || newest.Version != 3 || newest.RestoredFrom == nil || *newest.RestoredFrom != 1 {
		t.Fatalf("after Revert the bot reads %q, its newest version %+v, want version 3 restored from version 1", shown.Instructions, newest)
	}

	if back := runBot[protocol.Bot](t, cli, "bot revert", command.BotRevertArgs{Bot: "ledger", What: "instructions"}); back.Instructions != "Warn 7 days before." || back.InstructionsVersion != 4 {
		t.Errorf("reverting the revert reads %q at version %d, want the change back at version 4", back.Instructions, back.InstructionsVersion)
	}
	if result, err := agent.call(t, "bot_revert", map[string]any{"bot": "ledger", "what": "instructions", "version": 4}); err != nil || result.IsError {
		t.Fatalf("the tool bot_revert = %q (%v)", resultText(result), err)
	}

	runBot[protocol.Bot](t, cli, "bot set", command.BotSetArgs{Bot: "Ledger", Description: protocol.Ptr("Tracks subscriptions")})
	first := runBot[protocol.Bot](t, cli, "bot revert", command.BotRevertArgs{Bot: "Ledger", What: "description"})
	if first.Description != nil || first.DescriptionVersion != 2 || first.Instructions != "Warn 3 days before." {
		t.Errorf("reverting the first description reads %+v, want it empty again and the instructions as they were", first)
	}
	if newest := keptVersions(shownBot(t, cli), protocol.BotTextDescription)[0]; newest.RestoredFrom == nil || *newest.RestoredFrom != 0 {
		t.Errorf("the description's revert is %+v, want it restored from the empty text before version 1", newest)
	}
	requireCards(t, app, ledger, "after every revert",
		"Wrote instructions instructions 1", "Updated instructions instructions 2", "Reverted instructions instructions 3",
		"Reverted instructions instructions 4", "Reverted instructions instructions 5",
		"Set description description 1", "Reverted description description 2")
}

func TestABotFollowsRevertedInstructionsFromItsNextMessage(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli, ledger := idleBot(t, w, fakeagent.Claude)
	runBot[protocol.Bot](t, cli, "bot set", command.BotSetArgs{Bot: "Ledger", Instructions: protocol.Ptr("Answer in rhymes.")})
	runBot[protocol.Bot](t, cli, "bot set", command.BotSetArgs{Bot: "Ledger", Instructions: protocol.Ptr("Answer in one word.")})
	mark := sendToChat(t, app, string(ledger.SessionID), "words-1", "hello")
	first := w.HeadlessTask()
	if !strings.Contains(first.Instructions, "Answer in one word.") {
		t.Fatalf("before the revert Claude reads %q", first.Instructions)
	}
	first.Answer("hi")
	turnEnded(app, string(ledger.SessionID), mark)

	runBot[protocol.Bot](t, cli, "bot revert", command.BotRevertArgs{Bot: "Ledger", What: "instructions"})
	first.AwaitExited()
	mark = sendToChat(t, app, string(ledger.SessionID), "words-2", "and now?")
	second := w.HeadlessTask()
	if !strings.Contains(second.Instructions, "Answer in rhymes.") || strings.Contains(second.Instructions, "Answer in one word.") {
		t.Fatalf("after the revert Claude reads %q, want the instructions from before", second.Instructions)
	}
	second.Answer("sublime")
	turnEnded(app, string(ledger.SessionID), mark)
}
