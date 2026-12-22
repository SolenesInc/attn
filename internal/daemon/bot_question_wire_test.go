package daemon_test

import (
	"encoding/json"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

const firstJobAsk = `:::question
What first?
- [ ] List my subscriptions
- [ ] Find renewals
:::
`

func askFrom(t *testing.T, cli *client.Client, session protocol.SessionID, seed, markdown, subject, dir string) protocol.Ask {
	t.Helper()
	asked, err := cli.AskOpen(session, seed, markdown, subject, dir)
	if err != nil {
		t.Fatalf("%s asks %q: %v", session, subject, err)
	}
	return *asked
}

func answerQuestions(app *testworld.Peer, ask string, answers ...protocol.AskAnswer) protocol.AskAnswerResultMessage {
	app.T.Helper()
	request := uuid.NewString()
	return testworld.Request(app, protocol.AskAnswerMessage{Cmd: protocol.CmdAskAnswer, RequestID: request, AskID: ask, Answers: answers},
		protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool { return r.RequestID == request })
}

func requireAnswered(t *testing.T, app *testworld.Peer, ask string, answers ...protocol.AskAnswer) {
	t.Helper()
	if r := answerQuestions(app, ask, answers...); !r.Success {
		t.Fatalf("answering %s: %s", ask, protocol.Deref(r.Error))
	}
}

func readAsk(app *testworld.Peer, id string) *protocol.Ask {
	app.T.Helper()
	return testworld.Request(app, protocol.AskGetMessage{Cmd: protocol.CmdAskGet, AskID: id},
		protocol.EventAskRead, func(r protocol.AskReadMessage) bool { return r.AskID == id }).Ask
}

func questionCards(t *testing.T, app *testworld.Peer, session protocol.SessionID) []string {
	t.Helper()
	var cards []string
	for _, r := range readChatRows(t, app, protocol.ChatRowsMessage{SessionID: session}).Rows {
		if r.Tag != "card" {
			continue
		}
		var subject struct {
			Ask string `json:"ask"`
		}
		if err := json.Unmarshal(r.CardSubject, &subject); err != nil {
			t.Fatalf("the card's subject %s: %v", r.CardSubject, err)
		}
		cards = append(cards, r.Module+"/"+r.Screen+" "+subject.Ask+" "+r.Text)
	}
	return cards
}

func messagesNaming(rows []chatRow, ask string) []string {
	var texts []string
	for _, r := range rows {
		if r.Tag == "user" && r.Ask == ask {
			texts = append(texts, r.Text)
		}
	}
	return texts
}

func TestTheAnswerToABotsAskIsTheUsersMessageNamingTheAskWithOneLineForEachQuestion(t *testing.T) {
	for _, h := range []fakeagent.Harness{fakeagent.Claude, fakeagent.Codex} {
		t.Run(string(h), func(t *testing.T) {
			w := newWorld(t, h)
			app, cli, ledger := idleBot(t, w, h)
			setSetting(t, app, "asks_enabled", "true")
			asked := askFrom(t, cli, ledger.SessionID, "", firstJobAsk+"\n:::question\nWhich currency?\n- [ ] Kronor\n- [ ] Euro\n:::\n\n:::question\nWhich day?\n- [ ] Monday\n- [ ] Friday\n:::\n", "What first?", w.Path("shop"))
			if got, want := questionCards(t, app, ledger.SessionID), []string{"bots/question " + asked.ID + " Asked you: What first?"}; !slices.Equal(got, want) {
				t.Fatalf("after the bot asked, its chat's cards are %q, want %q", got, want)
			}

			mark := len(app.Log())
			requireAnswered(t, app, asked.ID,
				protocol.AskAnswer{Key: "q1", Picked: []string{"Find renewals"}},
				protocol.AskAnswer{Key: "q3", Picked: []string{}, Other: protocol.Ptr("the 25th")})
			const line = "The user answered \"What first?\": Find renewals\nThe user did not answer \"Which currency?\".\nThe user answered \"Which day?\": the 25th"
			var given string
			if h == fakeagent.Claude {
				task := w.HeadlessTask()
				given = task.Prompt
				task.Answer("On it.")
			} else {
				given = w.AwaitACPRead(acpPrompt).Text
			}
			turnEnded(app, string(ledger.SessionID), mark)
			if !strings.HasSuffix(given, line) {
				t.Errorf("the bot was given %q, want it to end with %q", given, line)
			}
			rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: ledger.SessionID}).Rows
			if got := messagesNaming(rows, asked.ID); !slices.Equal(got, []string{line}) || countRows(rows, "user") != 1 || len(attnRows(rows)) != 0 {
				t.Errorf("the chat's rows are %q, want one message of the user's that names %s", rowTexts(rows), asked.ID)
			}
			if again := answerQuestions(app, asked.ID, protocol.AskAnswer{Key: "q1", Picked: []string{"List my subscriptions"}}); again.Success {
				t.Errorf("a second answer to %s was taken", asked.ID)
			}
		})
	}
}

func TestTheAnswerToAnAskFromAChatThatIsNoBotsNamesNoAskAndPlacesNoCard(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	turnBotsOn(t, app)
	setSetting(t, app, "asks_enabled", "true")
	session := protocol.SessionID(chatAtRest(t, w, app, fakeagent.Claude))
	asked := askFrom(t, cli, session, "", firstJobAsk, "What first?", w.Path("shop"))
	mark := len(app.Log())
	requireAnswered(t, app, asked.ID, protocol.AskAnswer{Key: "q1", Picked: []string{"Find renewals"}})
	task := w.HeadlessTask()
	task.Answer("On it.")
	turnEnded(app, string(session), mark)
	if !strings.Contains(task.Prompt, asked.ID) || !strings.Contains(task.Prompt, "## 1. What first?\n\nAnswer: Find renewals") {
		t.Errorf("the agent was given %q, want the answer as every ask's answer reads", task.Prompt)
	}
	rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: session}).Rows
	if len(messagesNaming(rows, asked.ID)) != 0 || countRows(rows, "card") != 0 {
		t.Errorf("the chat's rows are %q, want no card and no message naming %s", rowTexts(rows), asked.ID)
	}
}

func TestAnAnswerFromThePhoneToABotsAskIsItsOneAnswer(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli, ledger := idleBot(t, w, fakeagent.Claude)
	setSetting(t, app, "asks_enabled", "true")
	setSetting(t, app, "phone_access_enabled", "true")
	phone := connectPhone(t, w, "phone", app.SelectedProfile())
	phone.welcomed()
	asked := askFrom(t, cli, ledger.SessionID, "", firstJobAsk, "What first?", w.Path("shop"))
	phone.showsAsks(func(asks []homegateway.HomeGatewayAsk) bool { return len(asks) == 1 && asks[0].ID == asked.ID })

	mark := len(app.Log())
	if result := phone.answer(asked.ID, []homegateway.HomeGatewayAskAnswer{{Key: "q1", Picked: []string{"Find renewals"}}}, ""); result.Error != nil {
		t.Fatalf("answering from the phone: %s", *result.Error)
	}
	if second := answerQuestions(app, asked.ID, protocol.AskAnswer{Key: "q1", Picked: []string{"List my subscriptions"}}); second.Success {
		t.Errorf("after the phone's answer the app's answer to %s was taken too", asked.ID)
	}
	w.HeadlessTask().Answer("On it.")
	turnEnded(app, string(ledger.SessionID), mark)
	rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: ledger.SessionID}).Rows
	if got := messagesNaming(rows, asked.ID); !slices.Equal(got, []string{"The user answered \"What first?\": Find renewals"}) {
		t.Errorf("the chat's messages for the ask are %q, want the phone's answer alone", got)
	}
}

func followUp(app *testworld.Peer, ask, text string) protocol.AskFollowUpResultMessage {
	app.T.Helper()
	request := uuid.NewString()
	return testworld.Request(app, protocol.AskFollowUpMessage{Cmd: protocol.CmdAskFollowUp, RequestID: request, AskID: ask, Text: text},
		protocol.EventAskFollowUpResult, func(r protocol.AskFollowUpResultMessage) bool { return r.RequestID == request })
}

func TestAFollowUpOnAnAnsweredAskReadsAsOneLineInABotsChatAndAsEveryFollowUpElsewhere(t *testing.T) {
	const line = "The user followed up on \"What first?\": Leave out the yearly ones."
	w := newWorld(t, fakeagent.Claude)
	app, cli, ledger := idleBot(t, w, fakeagent.Claude)
	setSetting(t, app, "asks_enabled", "true")
	follow := func(session protocol.SessionID) (string, []chatRow) {
		asked := askFrom(t, cli, session, "", firstJobAsk, "What first?", w.Path("shop"))
		mark := len(app.Log())
		requireAnswered(t, app, asked.ID, protocol.AskAnswer{Key: "q1", Picked: []string{"Find renewals"}})
		w.HeadlessTask().Answer("On it.")
		turnEnded(app, string(session), mark)
		mark = len(app.Log())
		if r := followUp(app, asked.ID, "Leave out the yearly ones."); !r.Success {
			t.Fatalf("following up on %s: %s", asked.ID, protocol.Deref(r.Error))
		}
		task := w.HeadlessTask()
		task.Answer("Left out.")
		turnEnded(app, string(session), mark)
		return task.Prompt, readChatRows(t, app, protocol.ChatRowsMessage{SessionID: session}).Rows
	}

	given, rows := follow(ledger.SessionID)
	if !strings.HasSuffix(given, line) {
		t.Errorf("the bot was given %q, want it to end with %q", given, line)
	}
	if !slices.Contains(rowTexts(rows), "user: "+line) {
		t.Errorf("the bot's chat holds %q, want the follow-up %q as a message", rowTexts(rows), line)
	}

	given, _ = follow(protocol.SessionID(chatAtRest(t, w, app, fakeagent.Claude)))
	if !strings.Contains(given, "They have likely moved on") || strings.Contains(given, line) {
		t.Errorf("an agent that is no bot was given %q, want the follow-up every agent reads", given)
	}
}

func TestAnAskABotWithdrewReadsAsNone(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli, ledger := idleBot(t, w, fakeagent.Claude)
	setSetting(t, app, "asks_enabled", "true")
	asked := askFrom(t, cli, ledger.SessionID, "", firstJobAsk, "What first?", w.Path("shop"))
	if open := readAsk(app, asked.ID); open == nil {
		t.Fatalf("the open ask %s reads as none", asked.ID)
	}
	mark := len(app.Log())
	if err := cli.AskClose(ledger.SessionID, asked.ID, "The user wrote it in the chat."); err != nil {
		t.Fatal(err)
	}
	testworld.AwaitSince(app, mark, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool { return len(m.Asks) == 0 })
	if withdrawn := readAsk(app, asked.ID); withdrawn != nil {
		t.Errorf("the withdrawn ask reads %+v, want none, so its card shows its text line", withdrawn)
	}
	if cards := questionCards(t, app, ledger.SessionID); len(cards) != 1 {
		t.Errorf("after the withdrawal the chat's cards are %q, want the question's kept", cards)
	}
}

func TestTheAnswerToABotsAskReachesItAtOnceAfterTheUserStoppedItsRun(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli, ledger := idleBot(t, w, fakeagent.Claude)
	setSetting(t, app, "asks_enabled", "true")
	session := string(ledger.SessionID)
	mark := sendToChat(t, app, session, "words-1", "track my subscriptions")
	w.HeadlessTask()
	asked := askFrom(t, cli, ledger.SessionID, "", firstJobAsk, "What first?", w.Path("shop"))
	requireTalked(t, "stop", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: ledger.SessionID}))
	turnEnded(app, session, mark)

	requireAnswered(t, app, asked.ID, protocol.AskAnswer{Key: "q1", Picked: []string{"Find renewals"}})
	if task := w.HeadlessTask(); !strings.HasSuffix(task.Prompt, "The user answered \"What first?\": Find renewals") {
		t.Fatalf("after a stop and an answer the bot was given %q, want the answer", task.Prompt)
	}
}

func TestABotsAnsweredAskStaysReadableAfterItLeavesTheListAndGoesWithTheBot(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli, ledger := idleBot(t, w, fakeagent.Codex)
	setSetting(t, app, "asks_enabled", "true")
	other := protocol.SessionID(chatAtRest(t, w, app, fakeagent.Codex))
	books := runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Books"})
	testworld.AwaitSession(app, string(books.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	bots := askFrom(t, cli, ledger.SessionID, "", firstJobAsk, "What first?", w.Path("shop"))
	booksAsk := askFrom(t, cli, books.SessionID, "", firstJobAsk, "What first?", w.Path("shop"))
	others := askFrom(t, cli, other, "", firstJobAsk, "What first?", w.Path("shop"))
	for session, asked := range map[protocol.SessionID]protocol.Ask{ledger.SessionID: bots, books.SessionID: booksAsk, other: others} {
		mark := len(app.Log())
		requireAnswered(t, app, asked.ID, protocol.AskAnswer{Key: "q1", Picked: []string{"Find renewals"}})
		turnEnded(app, string(session), mark)
	}

	w.stop()
	w.elapse(23*time.Hour + 30*time.Minute)
	w.start()
	later := w.App()
	if len(later.Initial.Asks) != 3 {
		t.Fatalf("23 and a half hours after the answers the app lists %+v, want all three asks", later.Initial.Asks)
	}
	w.advance(time.Hour + time.Minute)
	testworld.Await(later, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool { return len(m.Asks) == 0 })
	if kept := readAsk(later, bots.ID); kept == nil || kept.Reply == nil || !slices.Equal(kept.Reply.Answers[0].Picked, []string{"Find renewals"}) {
		t.Fatalf("a day after the answer the bot's ask reads %+v, want it with its answer", kept)
	}
	if gone := readAsk(later, others.ID); gone != nil {
		t.Errorf("a day after the answer the other chat's ask reads %+v, want it forgotten", gone)
	}

	runBot[protocol.BotRemoveResult](t, w.Client(), "bot remove", command.BotRemoveArgs{Bot: "Ledger"})
	awaitClosed(later, string(ledger.SessionID))
	if gone := readAsk(later, bots.ID); gone != nil {
		t.Errorf("after the bot was removed its ask reads %+v, want it gone", gone)
	}
	setSetting(t, later, "bots_enabled", "false")
	if kept := readAsk(later, booksAsk.ID); kept == nil {
		t.Fatalf("turning bots off lost the ask of a bot that is still there")
	}
	if result := closeFromApp(later, string(books.SessionID)); !result.Accepted {
		t.Fatalf("close %s with bots off: %+v", books.SessionID, result)
	}
	awaitClosed(later, string(books.SessionID))
	if gone := readAsk(later, booksAsk.ID); gone != nil {
		t.Errorf("after the bot's chat was closed with bots off its ask reads %+v, want it gone", gone)
	}
}
