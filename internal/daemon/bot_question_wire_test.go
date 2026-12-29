package daemon_test

import (
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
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

func cardsOf(t *testing.T, app *testworld.Peer, session protocol.SessionID) []string {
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

func questionCards(t *testing.T, app *testworld.Peer, session protocol.SessionID) []string {
	t.Helper()
	return slices.DeleteFunc(cardsOf(t, app, session), func(card string) bool { return !strings.HasPrefix(card, "bots/question ") })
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
			if got, want := cardsOf(t, app, ledger.SessionID), []string{"bots/question " + asked.ID + " Asked you: What first?"}; !slices.Equal(got, want) {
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
	if shown := rowTexts(rows); !slices.Contains(shown, "user: Leave out the yearly ones.") || slices.Contains(shown, "user: "+line) {
		t.Errorf("the bot's chat holds %q, want the user's own words as the message", shown)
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
	if cards := cardsOf(t, app, ledger.SessionID); len(cards) != 1 {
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

func TestAnAnswerToABotWhoseAgentRefusesToStartTriesItOnceUntilTheUserActsAgain(t *testing.T) {
	for _, tc := range []struct {
		harness    fakeagent.Harness
		executable string
		answer     func(*world)
	}{
		{fakeagent.Claude, "claude_chat_executable", func(w *world) { w.HeadlessTask().Answer("On it.") }},
		{fakeagent.Codex, "codex_chat_executable", func(w *world) { w.AwaitACPRead(acpPrompt) }},
	} {
		t.Run(string(tc.harness), func(t *testing.T) {
			w := newWorld(t, tc.harness)
			app, cli, ledger := idleBot(t, w, tc.harness)
			setSetting(t, app, "asks_enabled", "true")
			registerSessions(t, w, cli, "lead")
			session := string(ledger.SessionID)
			mark := sendToChat(t, app, session, "words-1", "track my subscriptions")
			tc.answer(w)
			turnEnded(app, session, mark)
			first := askFrom(t, cli, ledger.SessionID, "", firstJobAsk, "What first?", w.Path("shop"))
			second := askFrom(t, cli, ledger.SessionID, "", firstJobAsk, "What then?", w.Path("shop"))

			ended := w.PassesOf(pausepoint.ChatAgentEndHandled)
			spawns, broken := filepath.Join(t.TempDir(), "spawns"), filepath.Join(t.TempDir(), "broken")
			script := "#!/bin/sh\nprintf 'x\\n' >> '" + spawns + "'\nexit 1\n"
			if err := fakeagent.WriteExecutable(broken, []byte(script), 0o755); err != nil {
				t.Fatal(err)
			}
			setSetting(t, app, tc.executable, broken)
			<-ended
			starts := func() int {
				t.Helper()
				w.settle()
				raw, err := os.ReadFile(spawns)
				if err != nil {
					t.Fatal(err)
				}
				return strings.Count(string(raw), "x")
			}

			returned := w.PassesOf(pausepoint.InboxRingSettled)
			requireAnswered(t, app, first.ID, protocol.AskAnswer{Key: "q1", Picked: []string{"Find renewals"}})
			<-returned
			if mail := sendAgentMessage(t, cli, "lead", session, "The rent went up."); mail.Status != protocol.AgentMsgStatusQueued {
				t.Fatalf("mail for a bot whose agent refused to start = %+v, want it queued", mail)
			}
			if got := starts(); got != 1 {
				t.Fatalf("after one answer the agent was started %d times, want once", got)
			}
			rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: ledger.SessionID}).Rows
			failed := slices.DeleteFunc(slices.Clone(rows), func(r chatRow) bool { return r.Tag != "end" || r.Outcome != "failed" })
			if len(failed) != 1 || len(messagesNaming(rows, first.ID)) != 1 {
				t.Fatalf("after one answer the chat's rows are %q with %d failed runs, want the answer once and one failed run", rowTexts(rows), len(failed))
			}

			requireAnswered(t, app, second.ID, protocol.AskAnswer{Key: "q1", Picked: []string{"List my subscriptions"}})
			<-returned
			if got := starts(); got < 2 {
				t.Fatalf("after a second answer the agent was started %d times, want it tried again", got)
			}
		})
	}
}

func TestAnAnswerThatStopWithdrewWaitsForTheUsersNextActAlsoAcrossARestart(t *testing.T) {
	for name, act := range map[string]func(t *testing.T, app *testworld.Peer, answered, open protocol.Ask){
		"another-answer": func(t *testing.T, app *testworld.Peer, _, open protocol.Ask) {
			requireAnswered(t, app, open.ID, protocol.AskAnswer{Key: "q1", Picked: []string{"List my subscriptions"}})
		},
		"a-follow-up": func(t *testing.T, app *testworld.Peer, answered, _ protocol.Ask) {
			if r := followUp(app, answered.ID, "Leave out the yearly ones."); !r.Success {
				t.Fatalf("following up on %s: %s", answered.ID, protocol.Deref(r.Error))
			}
		},
	} {
		t.Run(name, func(t *testing.T) {
			w := newWorld(t, fakeagent.Claude)
			app, cli, ledger := idleBot(t, w, fakeagent.Claude)
			setSetting(t, app, "asks_enabled", "true")
			registerSessions(t, w, cli, "lead")
			session := string(ledger.SessionID)
			sendToChat(t, app, session, "words-1", "track my subscriptions")
			w.HeadlessTask()
			first := askFrom(t, cli, ledger.SessionID, "", firstJobAsk, "What first?", w.Path("shop"))
			second := askFrom(t, cli, ledger.SessionID, "", firstJobAsk, "What then?", w.Path("shop"))
			requireAnswered(t, app, first.ID, protocol.AskAnswer{Key: "q1", Picked: []string{"Find renewals"}})
			w.settle()

			returned := w.PassesOf(pausepoint.InboxRingSettled)
			requireTalked(t, "stop", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: ledger.SessionID}))
			<-returned
			requireStopped := func(when string) {
				t.Helper()
				mail := sendAgentMessage(t, cli, "lead", session, "The rent went up "+when+".")
				if want := "the user stopped the target"; !strings.Contains(mail.Detail, want) {
					t.Fatalf("mail %s told its sender %q, want %q", when, mail.Detail, want)
				}
				w.settle()
				rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: ledger.SessionID}).Rows
				if n := countRows(rows, "user"); n != 1 || len(attnRows(rows)) != 0 {
					t.Fatalf("%s the chat's rows are %q, want the user's first message alone", when, rowTexts(rows))
				}
			}
			requireStopped("after the stop")
			w.restart()
			app, cli = w.App(), w.Client()
			registerSessions(t, w, cli, "lead")
			requireStopped("after a restart")

			delivering := w.PauseAt(pausepoint.SessionInputDelivering)
			act(t, app, first, second)
			delivering.Await()
			w.stopMidWork()
			w.start()
			delivering.Await()
			delivering.Release()
			if task := w.HeadlessTask(); !strings.HasSuffix(task.Prompt, "The user answered \"What first?\": Find renewals") {
				t.Fatalf("after the user acted and attn restarted the bot was given %q, want the answer the stop withdrew", task.Prompt)
			}
		})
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

func askingBot(t *testing.T) (*routineWorld, *pushedPhone) {
	t.Helper()
	w, app, cli, phone := phonePushWorldRunning(t, true, true, pairHybrid, fakeagent.Claude)
	r := &routineWorld{world: w, t: t, app: app, cli: cli}
	turnBotsOn(t, app)
	setSetting(t, app, "asks_enabled", "true")
	r.bot = runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Ledger"})
	testworld.AwaitSession(app, string(r.bot.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	return r, phone
}

// asks has the user write to the bot, which opens a question and ends its run with `words`.
func (r *routineWorld) asks(words string) protocol.Ask {
	r.t.Helper()
	mark := len(r.app.Log())
	r.say(r.bot.SessionID, "track my subscriptions")
	task := r.HeadlessTask()
	asked := askFrom(r.t, r.cli, r.bot.SessionID, "", firstJobAsk, "What first?", r.Path("shop"))
	task.Answer(words)
	turnEnded(r.app, string(r.bot.SessionID), mark)
	return asked
}

func (r *routineWorld) failsARun() (line string) {
	r.t.Helper()
	rent := r.hourly("Rent check", "Check the rent.")
	r.run("Rent check")
	r.HeadlessTask().Fail("the network is down")
	failed := r.awaitOutcome(rent.ID, "failed")
	line = "Rent check · " + r.dueClock(failed) + " · " + protocol.Deref(failed.Line)
	r.awaitOwed("after the failed run", line)
	return line
}

func (r *routineWorld) settles() {
	r.t.Helper()
	settleFromApp(r.app, testworld.AwaitSessionFromConnect(r.App(), string(r.bot.SessionID), func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) }))
}

func (r *routineWorld) awaitSettled(step, line string) {
	r.t.Helper()
	testworld.AwaitSessionFromConnect(r.App(), string(r.bot.SessionID), func(s protocol.Session) bool {
		return s.State == protocol.SessionStateIdle && !protocol.Deref(s.TurnOwed)
	})
	r.awaitLine(step, line)
}

const askedFirst = "Asked you: What first?"

func TestAQuestionWithoutWordsIsTheBotsLastLineAndRingsThePhoneOnceUntilItIsAnswered(t *testing.T) {
	r, phone := askingBot(t)
	asked := r.asks("")
	r.awaitOwed("after a question without words", askedFirst)
	phone.expect("ask", "What first?")

	mark := len(r.app.Log())
	requireAnswered(t, r.app, asked.ID, protocol.AskAnswer{Key: "q1", Picked: []string{"Find renewals"}})
	r.HeadlessTask().Answer("")
	turnEnded(r.app, string(r.bot.SessionID), mark)
	r.awaitSettled("after the answer and a run without words", "")
	phone.expectClear(r.app.SelectedProfile(), "a:"+asked.ID)
}

func TestAWithdrawnQuestionGivesTheBotsRowBackWhatItSaidBefore(t *testing.T) {
	r, _ := askingBot(t)
	line := r.failsARun()
	r.settles()
	asked := r.asks("")
	r.awaitOwed("after a question without words", askedFirst)
	if err := r.cli.AskClose(r.bot.SessionID, asked.ID, "The user wrote it in the chat."); err != nil {
		t.Fatal(err)
	}
	r.awaitSettled("after the question was withdrawn", line)
}

func TestASeenQuestionLosesItsUnreadMarkAndStaysTheBotsLastLineUntilItIsAnswered(t *testing.T) {
	r, _ := askingBot(t)
	r.talk("hello", "Two renew this month.")
	asked := r.asks("")
	r.awaitOwed("after a question without words", askedFirst)
	showApp(r.app, true)
	watchChat(t, r.app, string(r.bot.SessionID), "screen-1", nil)
	r.awaitSettled("after the user saw the chat", askedFirst)
	mark := len(r.app.Log())
	requireAnswered(t, r.app, asked.ID, protocol.AskAnswer{Key: "q1", Picked: []string{"Find renewals"}})
	r.HeadlessTask().Answer("")
	turnEnded(r.app, string(r.bot.SessionID), mark)
	r.awaitLine("after the answer and a run without words", "Two renew this month.")
}

func TestAQuestionFromARunThatShowsNothingOpensTheBotsTurnOnce(t *testing.T) {
	r, phone := askingBot(t)
	rent := r.hourly("Rent check", "Check the rent.")
	silently := func(during func()) {
		t.Helper()
		r.run("Rent check")
		mark := len(r.app.Log())
		r.reports(rent.ID, "The rent is due.")
		note := r.HeadlessTask()
		during()
		note.Answer(noWords)
		turnEnded(r.app, string(r.bot.SessionID), mark)
	}
	silently(func() { askFrom(t, r.cli, r.bot.SessionID, "", firstJobAsk, "What first?", r.Path("shop")) })
	r.awaitOwed("after a question from a run that showed nothing", askedFirst)
	phone.expect("ask", "What first?")

	r.settles()
	silently(func() {})
	r.awaitSettled("after another run that showed nothing", askedFirst)
	r.talk("hello", "Two renew this month.")
	owed := testworld.AwaitSessionFromConnect(r.App(), string(r.bot.SessionID), func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
	if opened := protocol.Timestamp(protocol.Deref(owed.TurnOpenedAt)).Time(); opened.Before(protocol.Timestamp(owed.StateSince).Time()) {
		t.Errorf("the turn opened at %v, before the bot replied at %s, so the seen question opened it again", opened, owed.StateSince)
	}
}

func TestAQuestionInAChatThatHomeHidesKeepsTheBotsTurnOpenUntilTheChatIsSeen(t *testing.T) {
	r, _ := askingBot(t)
	w, app, session := r.world, r.app, string(r.bot.SessionID)
	showApp(app, true)

	line := r.failsARun()
	asked := r.asks("Two renew this month.")
	r.awaitOwed("after the question", askedFirst)
	r.requireRunCards("after the question", line)
	want := []string{"bots/change  Made the routine Rent check", "bots/run  " + line, "bots/question " + asked.ID + " Asked you: What first?"}
	if cards := cardsOf(t, app, r.bot.SessionID); !slices.Equal(cards, want) {
		t.Fatalf("the chat's cards are %q, want %q", cards, want)
	}

	mark := len(app.Log())
	watchChat(t, app, session, "screen-1", nil)
	testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return !protocol.Deref(s.TurnOwed) })
	if open := readAsk(app, asked.ID); open == nil || open.Reply != nil {
		t.Fatalf("once the chat was seen the question reads %+v, want it still open", open)
	}
	requireAnswered(t, app, asked.ID, protocol.AskAnswer{Key: "q1", Picked: []string{"Find renewals"}})
	if task := w.HeadlessTask(); !strings.HasSuffix(task.Prompt, "The user answered \"What first?\": Find renewals") {
		t.Fatalf("after the answer the bot was given %q, want the answer", task.Prompt)
	}
}

// routineAsks has a run of the routine open a question and end with no words.
func (r *routineWorld) routineAsks(routine protocol.Routine) (chat protocol.SessionID, asked protocol.Ask) {
	r.t.Helper()
	r.run(routine.Name)
	task := r.HeadlessTask()
	chat = r.chatOf(routine.ID)
	asked = askFrom(r.t, r.cli, chat, "", firstJobAsk, "What first?", r.Path("shop"))
	task.Answer(noWords)
	r.awaitOutcome(routine.ID, "no_reply")
	return chat, asked
}

func TestARoutinesQuestionIsACardInTheBotsChatAndItsAnswerGoesToTheRoutine(t *testing.T) {
	r, phone := askingBot(t)
	r.talk("hello", "Two renew this month.")
	phone.expect("waiting", "Two renew this month.")
	r.settles()
	phone.expectClear(r.app.SelectedProfile(), "s:"+string(r.bot.SessionID))
	r.advance(time.Minute)
	rent := r.hourly("Rent check", "Check the rent.")
	chat, asked := r.routineAsks(rent)
	r.awaitOwed("after the routine asked", askedFirst)
	phone.expect("ask", "What first?")
	viewer := connectPhone(t, r.world, "viewer", r.app.SelectedProfile())
	viewer.welcomed()
	if shown := viewer.showsAsks(func(asks []homegateway.HomeGatewayAsk) bool { return len(asks) == 1 })[0]; protocol.Deref(shown.Bot) != r.bot.ID || protocol.Deref(shown.Routine) != "Rent check" {
		t.Errorf("the phone has the question as that of the bot %q and the routine %q, want %s and Rent check", protocol.Deref(shown.Bot), protocol.Deref(shown.Routine), r.bot.ID)
	}
	want := []string{"bots/change  Made the routine Rent check", "bots/question " + asked.ID + " Asked you: What first?"}
	if cards := cardsOf(t, r.app, r.bot.SessionID); !slices.Equal(cards, want) {
		t.Errorf("the bot's chat has the cards %q, want %q", cards, want)
	}

	requireAnswered(t, r.app, asked.ID, protocol.AskAnswer{Key: "q1", Picked: []string{"Find renewals"}})
	told := r.HeadlessTask()
	told.Answer(noWords)
	r.awaitRow(chat, func(row chatRow) bool { return row.Text == told.Prompt && strings.Contains(row.Text, "Find renewals") })
	r.awaitSettled("after the user answered the routine", "Two renew this month.")
	for _, row := range r.rows(r.bot.SessionID) {
		if strings.Contains(row.Text, "Find renewals") {
			t.Errorf("the bot's chat holds %q, want the answer only in the routine's chat", row.Text)
		}
	}
}

func TestARoutinesQuestionLeavesTheReplyThatTheBotIsWritingToTheUser(t *testing.T) {
	r, _ := askingBot(t)
	rent := r.hourly("Rent check", "Check the rent.")
	r.say(r.bot.SessionID, "hello")
	reply := r.HeadlessTask()
	_, asked := r.routineAsks(rent)
	r.awaitRow(r.bot.SessionID, isQuestionCard)
	reply.Answer("Two renew this month.")
	r.awaitOwed("after the bot replied", "Two renew this month.")
	r.awaitRow(r.bot.SessionID, func(row chatRow) bool { return row.Tag == "assistant" && row.Text == "Two renew this month." })
	requireAnswered(t, r.app, asked.ID, protocol.AskAnswer{Key: "q1", Picked: []string{"Find renewals"}})
	r.HeadlessTask().Answer(noWords)
}
