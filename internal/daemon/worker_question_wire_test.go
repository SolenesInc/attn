package daemon_test

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

const workersCard = "Asked you: What first?"

type botsWorker struct {
	*routineWorld
	phone   *pushedPhone
	session protocol.SessionID
	seed    string
	run     *fakeagent.Run
}

// sendWorker has a new bot hand work to an agent in a terminal, which goes on with it.
func sendWorker(t *testing.T) *botsWorker {
	t.Helper()
	r, phone := askingBot(t)
	if err := os.MkdirAll(r.Path("worker"), 0o755); err != nil {
		t.Fatal(err)
	}
	return r.sendsWorker(phone, delegateFrom(string(r.bot.SessionID), r.Path("worker"), "Sort the subscriptions", fakeagent.Claude))
}

func (r *routineWorld) sendsWorker(phone *pushedPhone, request protocol.DelegateMessage) *botsWorker {
	t := r.t
	t.Helper()
	launched := r.NextLaunch()
	sent, err := r.cli.Delegate(request)
	if err != nil {
		t.Fatal(err)
	}
	b := &botsWorker{routineWorld: r, phone: phone, session: sent.SessionID, seed: sent.SeedID, run: launched()}
	b.run.Prompted()
	return b
}

func (b *botsWorker) question() protocol.Ask {
	b.t.Helper()
	return askFrom(b.t, b.cli, b.session, "", firstJobAsk, "What first?", b.Path("worker"))
}

func (b *botsWorker) takesQuestion(ask string) *fakeagent.HeadlessTask {
	b.t.Helper()
	note := b.HeadlessTask()
	opens, closes := "<attn-note kind=\"question\" ask=\""+ask+"\" worker=", ">\nWhat first?\n- List my subscriptions\n- Find renewals\n</attn-note>"
	if !strings.Contains(note.Prompt, opens) || !strings.HasSuffix(note.Prompt, closes) {
		b.t.Fatalf("the bot was handed %q, want the note of %s with the question and its choices", note.Prompt, ask)
	}
	return note
}

func (b *botsWorker) listed() []string {
	b.t.Helper()
	var ids []string
	for _, ask := range b.App().Initial.Asks {
		ids = append(ids, ask.ID)
	}
	return ids
}

// requirePassedOnce checks that the question is one card in the bot's chat and rang the phone once: the phone hears
// nothing more of it until the user's answer clears it. The bot is then told that answer.
func (b *botsWorker) requirePassedOnce(ask string) {
	b.t.Helper()
	b.phone.expect("ask", "What first?")
	b.requireOneCard(ask)
	b.takesUsersAnswer(ask).Answer(noWords)
}

func (b *botsWorker) takesUsersAnswer(ask string) *fakeagent.HeadlessTask {
	b.t.Helper()
	told := b.HeadlessTask()
	opens, closes := "<attn-note kind=\"answer\" ask=\""+ask+"\" worker=", ">\nThe user answered \"What first?\": Find renewals\n</attn-note>"
	if !strings.Contains(told.Prompt, opens) || !strings.HasSuffix(told.Prompt, closes) {
		b.t.Fatalf("the bot was given %q, want the note of the user's answer to %s", told.Prompt, ask)
	}
	return told
}

func isQuestionCard(row chatRow) bool { return row.Tag == "card" && row.Screen == "question" }

func (b *botsWorker) requireOneCard(ask string) {
	b.t.Helper()
	b.awaitRow(b.bot.SessionID, isQuestionCard)
	b.settle()
	if got, want := questionCards(b.t, b.app, b.bot.SessionID), []string{"bots/question " + ask + " " + workersCard}; !slices.Equal(got, want) {
		b.t.Fatalf("the bot's chat holds the cards %q, want %q", got, want)
	}
	if got := b.listed(); !slices.Equal(got, []string{ask}) {
		b.t.Fatalf("the app lists the asks %q, want %s", got, ask)
	}
	requireAnswered(b.t, b.app, ask, protocol.AskAnswer{Key: "q1", Picked: []string{"Find renewals"}})
	b.phone.expectClear(b.app.SelectedProfile(), "a:"+ask)
}

func TestAWorkersQuestionIsInNoListAndRingsNothingUntilItsBotPassesIt(t *testing.T) {
	b := sendWorker(t)
	viewer := connectPhone(t, b.world, "viewer", b.app.SelectedProfile())
	viewer.welcomed()
	asked := b.question()
	note := b.takesQuestion(asked.ID)
	if got := b.listed(); len(got) != 0 {
		t.Fatalf("the app lists %q while the bot has the question, want none", got)
	}
	if open, err := b.cli.SeedShow(b.bot.SessionID, protocol.Deref(asked.SeedID)); err != nil || len(open.OpenAsks) != 0 {
		t.Fatalf("the worker's seed shows the open asks %+v (%v), want none", open, err)
	}
	if got := questionCards(t, b.app, b.bot.SessionID); len(got) != 0 {
		t.Fatalf("the bot's chat holds the cards %q before the bot passed anything", got)
	}

	bot := agentOf(t, b.world, b.bot.SessionID)
	bot.answers(t, "ask_pass", map[string]any{"ask": asked.ID})
	bot.answers(t, "ask_pass", map[string]any{"ask": asked.ID})
	viewer.showsAsks(func(asks []homegateway.HomeGatewayAsk) bool { return len(asks) == 1 && asks[0].ID == asked.ID })
	note.Answer(noWords)
	b.requirePassedOnce(asked.ID)
}

func TestAQuestionThatItsBotLeavesGoesToTheUser(t *testing.T) {
	t.Run("the bot's turn ends with neither command", func(t *testing.T) {
		b := sendWorker(t)
		asked := b.question()
		b.takesQuestion(asked.ID).Answer(noWords)
		b.requirePassedOnce(asked.ID)
	})
	t.Run("the bot cannot start, and the phone hears it before the card is there", func(t *testing.T) {
		b := sendWorker(t)
		b.breakBot()
		passed := b.PauseAt(pausepoint.WorkerQuestionPassed)
		asked := b.question()
		passed.Await()
		b.requireRingsForFailedStartAndQuestion()
		passed.Release()
		b.requireOneCard(asked.ID)
	})
	t.Run("the bot cannot start, and the phone hears it after the card is there", func(t *testing.T) {
		b := sendWorker(t)
		b.breakBot()
		registerSessions(t, b.world, b.cli, "lead")
		pushing := b.PauseAt(pausepoint.PhonePushSent)
		earlier := askFrom(t, b.cli, "lead", "", firstJobAsk, "Still here?", b.Path("worker"))
		b.phone.expect("ask", "Still here?")
		pushing.Await()
		if err := b.cli.AskClose("lead", earlier.ID, "Nobody was."); err != nil {
			t.Fatal(err)
		}
		asked := b.question()
		b.awaitRow(b.bot.SessionID, isQuestionCard)
		pushing.Release()
		b.phone.expectClear(b.app.SelectedProfile(), "a:"+earlier.ID)
		b.requireRingsForFailedStartAndQuestion()
		b.requireOneCard(asked.ID)
	})
}

func (b *botsWorker) breakBot() {
	b.t.Helper()
	ended := b.PassesOf(pausepoint.ChatAgentEndHandled)
	broken := filepath.Join(b.t.TempDir(), "broken")
	if err := fakeagent.WriteExecutable(broken, []byte("#!/bin/sh\nexit 1\n"), 0o755); err != nil {
		b.t.Fatal(err)
	}
	setSetting(b.t, b.app, "claude_chat_executable", broken)
	<-ended
}

func (b *botsWorker) requireRingsForFailedStartAndQuestion() {
	b.t.Helper()
	var got []string
	for range 2 {
		note := b.phone.next()
		got = append(got, note.Kind+" "+note.Text)
	}
	slices.Sort(got)
	if want := []string{"ask What first?", "run_failed "}; !slices.Equal(got, want) {
		b.t.Fatalf("the phone rang for %q, want %q in either order", got, want)
	}
}

func TestAWorkersQuestionIsNeitherStuckNorRungTwiceThroughARestart(t *testing.T) {
	t.Run("before the bot has the note", func(t *testing.T) {
		b := sendWorker(t)
		handing := b.PauseAt(pausepoint.WorkerQuestionHanding)
		asked := b.question()
		b.crashAt(handing)
		handing.Await()
		handing.Release()
		b.takesQuestion(asked.ID).Answer(noWords)
		b.requirePassedOnce(asked.ID)
	})
	t.Run("while the bot reads the note", func(t *testing.T) {
		b := sendWorker(t)
		asked := b.question()
		note := b.takesQuestion(asked.ID)
		b.stack.Kill()
		b.start()
		b.reconnect()
		if got := b.listed(); len(got) != 0 {
			t.Fatalf("the app lists %q while the bot's turn goes on, want none", got)
		}
		note.Answer(noWords)
		b.requirePassedOnce(asked.ID)
	})
	t.Run("after the question passed and before its card", func(t *testing.T) {
		b := sendWorker(t)
		passed := b.PauseAt(pausepoint.WorkerQuestionPassed)
		handled := b.PassesOf(pausepoint.PhonePushSent)
		asked := b.question()
		b.takesQuestion(asked.ID).Answer(noWords)
		passed.Await()
		awaitEarlierPushesHandled(t, b.world, b.app, b.cli, handled)
		b.stack.Kill()
		b.start()
		b.reconnect()
		b.requirePassedOnce(asked.ID)
	})
}

func (b *botsWorker) requireWorkerReads(words string) {
	b.t.Helper()
	b.run.Reply("Waiting. <!-- attn:state=waiting_input -->")
	if got := b.run.DeliveredPrompt(); !strings.Contains(got, words) {
		b.t.Fatalf("the worker was given %q, want it to hold %q", got, words)
	}
}

func TestAWorkersDefaultComesDueOnlyAfterTheUserHadItsTime(t *testing.T) {
	b := sendWorker(t)
	withDefault := strings.TrimSuffix(strings.TrimSpace(firstJobAsk), ":::") + "Default: Find renewals after 30m\n:::\n"
	asked := askFrom(t, b.cli, b.session, "", withDefault, "What first?", b.Path("worker"))
	note := b.HeadlessTask()
	b.advance(31 * time.Minute)
	note.Answer(noWords)
	b.phone.expect("ask", "What first?")

	shown := readAsk(b.app, asked.ID).Parts[0].Question.Default
	due, err := time.Parse(time.RFC3339, shown.DueAt)
	if left := due.Sub(b.wall()); err != nil || left < 29*time.Minute || left > 30*time.Minute {
		t.Fatalf("the default of a question that just reached the user is due in %s (%v), want its 30 minutes", left, err)
	}
	b.run.Reply("Waiting. <!-- attn:state=waiting_input -->")
	b.advance(31 * time.Minute)
	b.run.DeliveredPrompt()
	if got := inboxContents(readInbox(t, b.cli, string(b.session), 1).Items); !strings.Contains(got, "The user has not answered the ask \"What first?\"") {
		t.Errorf("the worker was given %q, want its default once the time is up", got)
	}
}

func TestTheSupervisorTellsABotNothingOfTheOpenQuestionOfItsWorkerAndKeepsTheWorkerOpen(t *testing.T) {
	for name, tc := range map[string]struct {
		passed, finished bool
	}{
		"while the bot holds it":                      {},
		"while the user has it":                       {passed: true},
		"while the user has it, and the work is done": {passed: true, finished: true},
	} {
		t.Run(name, func(t *testing.T) {
			b := sendWorker(t)
			if tc.finished {
				moveDelegationSeed(t, b.cli, string(b.session), b.seed, "harvest", "The subscriptions are sorted.")
				b.HeadlessTask().Answer(noWords)
				readInbox(t, b.cli, string(b.bot.SessionID), 0)
			}
			asked := b.question()
			note := b.takesQuestion(asked.ID)
			if tc.passed {
				note.Answer(noWords)
				b.phone.expect("ask", "What first?")
			}
			b.run.Reply("I wait for the answer. <!-- attn:state=idle -->")
			b.settle()
			b.advance(attentionStopWait)
			b.settle()
			b.advance(attentionStopWait)
			b.settle()
			if notices := supervisorNotices(t, b.cli, string(b.bot.SessionID)); len(notices) != 0 {
				t.Errorf("the supervisor told the bot %q, want nothing about a question that is open", notices)
			}
			if !slices.Contains(queriedIDs(t, b.cli, ""), string(b.session)) {
				t.Error("the worker closed while its question was open")
			}
			if got := explainedVerdict(t, b.world, string(b.session)); !strings.Contains(got, "by rule:wake_registered") {
				t.Errorf("the worker was judged %q, want it to rest until the answer", got)
			}
			if !tc.passed {
				note.Answer(noWords)
				b.phone.expect("ask", "What first?")
			}
		})
	}
}

func TestABotAnswersItsWorkerInItsOwnNameWithAReasonAndNobodyElseCan(t *testing.T) {
	const reason = "Renewals cost money first."
	b := sendWorker(t)
	other := runBot[protocol.Bot](t, b.cli, "bot new", command.BotNewArgs{Name: "Iris"})
	asked := b.question()
	note := b.takesQuestion(asked.ID)

	answer := map[string]any{"ask": asked.ID, "answer": "Find renewals", "reason": reason}
	worker := agentOf(t, b.world, b.session)
	if got, unknown := worker.answers(t, "ask_answer", answer), worker.answers(t, "nosuch", answer); got != strings.ReplaceAll(unknown, "nosuch", "ask_answer") {
		t.Errorf("ask_answer answers an agent that is no bot %q, want what an unknown tool gets, %q", got, unknown)
	}
	refusal := asked.ID + " is not an open question of one of your workers"
	for tool, args := range map[string]map[string]any{"ask_answer": answer, "ask_pass": {"ask": asked.ID}} {
		if got := agentOf(t, b.world, other.SessionID).answers(t, tool, args); !strings.Contains(got, refusal) {
			t.Errorf("%s about another bot's worker answers %q, want %q", tool, got, refusal)
		}
	}

	bot := agentOf(t, b.world, b.bot.SessionID)
	bot.answers(t, "ask_answer", answer)
	note.Answer(noWords)
	kept := readAsk(b.app, asked.ID)
	if kept == nil || kept.Reply == nil || protocol.Deref(kept.Reply.AnsweredBy) != "Ledger" || protocol.Deref(kept.Reply.Reason) != reason {
		t.Fatalf("the answered ask reads %+v, want Ledger's answer with its reason", kept)
	}
	if got := b.listed(); len(got) != 0 {
		t.Errorf("the app lists %q after the bot answered, want none", got)
	}
	b.requireWorkerReads("🙋 Ledger answered the ask \"What first?\" (" + asked.ID + ") for the user.\n\nFind renewals")
}

func TestABotReadsTheSubjectThatItsWorkerGaveAQuestion(t *testing.T) {
	b := sendWorker(t)
	asked := askFrom(t, b.cli, b.session, "", firstJobAsk, "Unused subscriptions", b.Path("worker"))
	note := b.HeadlessTask()
	if want := "\nUnused subscriptions\n\nWhat first?\n"; !strings.Contains(note.Prompt, want) {
		t.Errorf("the bot was handed %q for %s, want its subject above the question", note.Prompt, asked.ID)
	}
	note.Answer(noWords)
}

func TestABotAnswersAQuestionItPassedWhileTheUserHasNot(t *testing.T) {
	b := sendWorker(t)
	asked := b.question()
	note := b.takesQuestion(asked.ID)
	bot := agentOf(t, b.world, b.bot.SessionID)
	bot.answers(t, "ask_pass", map[string]any{"ask": asked.ID})
	note.Answer(noWords)
	b.phone.expect("ask", "What first?")

	answer := map[string]any{"ask": asked.ID, "answer": "Find renewals", "reason": "The user wrote it in the chat."}
	bot.answers(t, "ask_answer", answer)
	b.phone.expectClear(b.app.SelectedProfile(), "a:"+asked.ID)
	if again := answerQuestions(b.app, asked.ID, protocol.AskAnswer{Key: "q1", Picked: []string{"List my subscriptions"}}); again.Success {
		t.Error("the user's answer was taken after the bot's")
	}
	if got := bot.answers(t, "ask_answer", answer); !strings.Contains(got, "already answered") {
		t.Errorf("a second ask_answer answers %q, want that the ask is closed", got)
	}
	b.requireWorkerReads("Ledger answered the ask")
}

func TestTheUsersAnswerToAPassedQuestionReachesTheWorkerAndItsBot(t *testing.T) {
	b := sendWorker(t)
	asked := b.question()
	b.takesQuestion(asked.ID).Answer(noWords)
	b.requirePassedOnce(asked.ID)
	b.requireWorkerReads("Answer: Find renewals")
}

func TestWhatAWorkerTellsTheUserGoesToItsBot(t *testing.T) {
	b := sendWorker(t)
	askFrom(t, b.cli, b.session, "", "I sorted twelve of them.", "", b.Path("worker"))
	ring := b.HeadlessTask()
	ring.Answer(noWords)
	if read := inboxContents(readInbox(t, b.cli, string(b.bot.SessionID), 0).Items); !strings.Contains(ring.Prompt+read, "I sorted twelve of them.") {
		t.Errorf("the bot was rung with %q and reads %q, want what its worker told", ring.Prompt, read)
	}
	if got := b.listed(); len(got) != 0 {
		t.Errorf("the app lists %q, want nothing a worker told", got)
	}
}

func TestClosingAWorkerEndsTheQuestionThatItsBotHolds(t *testing.T) {
	for name, closes := range map[string]func(b *botsWorker, close func()){
		"before the bot has the note": func(b *botsWorker, close func()) {
			handing := b.PauseAt(pausepoint.WorkerQuestionHanding)
			asked := b.question()
			handing.Await()
			close()
			b.hearsOfClose()
			handing.Release()
			b.takesQuestion(asked.ID).Answer(noWords)
		},
		"while the bot reads the note": func(b *botsWorker, close func()) {
			note := b.takesQuestion(b.question().ID)
			close()
			note.Answer(noWords)
			b.hearsOfClose()
		},
	} {
		t.Run(name, func(t *testing.T) {
			b := sendWorker(t)
			registerSessions(t, b.world, b.cli, "lead")
			closes(b, func() { closeFromApp(b.app, string(b.session)) })
			b.settle()
			if got := questionCards(t, b.app, b.bot.SessionID); len(got) != 0 {
				t.Errorf("the bot's chat holds the cards %q, want none of a closed worker", got)
			}
			if got := b.listed(); len(got) != 0 {
				t.Errorf("the app lists the asks %q, want none of a closed worker", got)
			}
			askFrom(t, b.cli, "lead", "", firstJobAsk, "Still here?", b.Path("worker"))
			b.phone.expect("ask", "Still here?")
		})
	}
}

func (b *botsWorker) cardPhoneOnItsBot() cardPhone {
	b.t.Helper()
	profile := testworld.AwaitSessionFromConnect(b.App(), string(b.bot.SessionID), func(protocol.Session) bool { return true }).ProfileID
	phone := cardPhone{testPhone: connectPhone(b.t, b.world, "phone", string(profile)), held: map[string]map[string]any{}}
	phone.welcomed()
	phone.watches("bots", map[string]any{"bot": b.bot.ID})
	phone.told("attn")
	return phone
}

func TestAPassedQuestionCountsForItsBotUntilItIsAnswered(t *testing.T) {
	b := sendWorker(t)
	ask := b.question()
	phone := b.cardPhoneOnItsBot()
	phone.holds(0.0, "attn", "bots", b.bot.ID, "open_asks")
	b.takesQuestion(ask.ID).Answer(noWords)
	b.awaitRow(b.bot.SessionID, isQuestionCard)
	b.settle()
	phone.holds(1.0, "attn", "bots", b.bot.ID, "open_asks")
	requireAnswered(t, b.app, ask.ID, protocol.AskAnswer{Key: "q1", Picked: []string{"Find renewals"}})
	phone.holds(0.0, "attn", "bots", b.bot.ID, "open_asks")
	b.HeadlessTask().Answer(noWords)
}

func (b *botsWorker) phoneShowsBot(phone *testPhone, matches func(homegateway.HomeGatewaySession) bool) homegateway.HomeGatewaySession {
	b.t.Helper()
	var shown homegateway.HomeGatewaySession
	phone.sessionsFrameUntil(func(frame homegateway.HomeGatewaySessions) bool {
		at := slices.IndexFunc(frame.Sessions, func(s homegateway.HomeGatewaySession) bool { return protocol.Deref(s.Bot) == b.bot.ID })
		if at < 0 {
			return false
		}
		shown = frame.Sessions[at]
		return matches(shown)
	})
	return shown
}

func TestAPhonesListTellsWhatABotIsForWhatItSaidAndHowMuchRunsForIt(t *testing.T) {
	b := sendWorker(t)
	phone := connectPhone(t, b.world, "viewer", b.app.SelectedProfile())
	phone.welcomed()
	fresh := b.phoneShowsBot(phone, func(s homegateway.HomeGatewaySession) bool { return protocol.Deref(s.Running) == 1 })
	if fresh.Description != nil || fresh.LastLine != nil {
		t.Errorf("a new bot is on the phone as %+v, want no description and no last message", fresh)
	}
	runBot[protocol.Bot](t, b.cli, "bot set", command.BotSetArgs{Bot: "Ledger", Description: protocol.Ptr("Tracks subscriptions")})
	b.phoneShowsBot(phone, func(s homegateway.HomeGatewaySession) bool {
		return protocol.Deref(s.Description) == "Tracks subscriptions"
	})

	asked := b.question()
	b.takesQuestion(asked.ID).Answer(noWords)
	asks := phone.showsAsks(func(asks []homegateway.HomeGatewayAsk) bool { return len(asks) == 1 })
	if protocol.Deref(asks[0].Bot) != b.bot.ID || asks[0].SessionID != string(b.session) {
		t.Errorf("the phone has the worker's question as that of the bot %q in %s, want %s in %s", protocol.Deref(asks[0].Bot), asks[0].SessionID, b.bot.ID, b.session)
	}
	b.phoneShowsBot(phone, func(s homegateway.HomeGatewaySession) bool { return protocol.Deref(s.LastLine) == workersCard })
	if own := askFrom(t, b.cli, b.bot.SessionID, "", "I sorted twelve of them.", "", b.Path("shop")); own.ID == "" {
		t.Fatal("the bot's own ask has no id")
	}
	phone.showsAsks(func(asks []homegateway.HomeGatewayAsk) bool {
		return len(asks) == 2 && !slices.ContainsFunc(asks, func(ask homegateway.HomeGatewayAsk) bool { return protocol.Deref(ask.Bot) != b.bot.ID })
	})
	idle := func(s homegateway.HomeGatewaySession) bool { return s.Running == nil }
	b.run.Reply("I wait for the answer. <!-- attn:state=idle -->")
	b.phoneShowsBot(phone, idle)
	b.hourly("Rent check", "Check the rent.")
	b.routineWorld.run("Rent check")
	run := b.HeadlessTask()
	b.phoneShowsBot(phone, func(s homegateway.HomeGatewaySession) bool { return protocol.Deref(s.Running) == 1 })
	run.Answer("The rent is due.")
	b.phoneShowsBot(phone, idle)
}

func TestAPhoneKnowsHowManyWorkersRunForABot(t *testing.T) {
	b := sendWorker(t)
	phone := b.cardPhoneOnItsBot()
	phone.holds(1.0, "attn", "bots", b.bot.ID, "running")
	b.run.Reply("Sorted. <!-- attn:state=idle -->")
	phone.holds(0.0, "attn", "bots", b.bot.ID, "running")
}
