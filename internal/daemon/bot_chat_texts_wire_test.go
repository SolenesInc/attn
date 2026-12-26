package daemon_test

import (
	"encoding/json"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/analytics"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// textsBot is a Codex bot with a phone, which writes "before the gate" and "after the gate" in one turn.
func textsBot(t *testing.T, shows string) (*changedBot, *pushedPhone) {
	t.Helper()
	fake := acpChatFake(fakeagent.Codex)
	w, app, cli, phone := phonePushWorldRunning(t, true, true, pairHybrid, fake.harness)
	b := &changedBot{world: w, t: t, fake: fake, app: app, cli: cli}
	turnBotsOn(t, app)
	setSetting(t, app, "new_chat_harness", string(fake.harness))
	setSetting(t, app, botChatShows, shows)
	b.bot = runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Ledger"})
	testworld.AwaitSession(app, string(b.bot.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	return b, phone
}

func (b *changedBot) writesTwoTexts(request string) protocol.Session {
	b.t.Helper()
	held, release := b.fake.held(b.t)
	mark := sendToChat(b.t, b.app, string(b.bot.SessionID), request, held)
	b.fake.prompted(b.t, b.world, string(b.bot.SessionID))
	release()
	return turnEnded(b.app, string(b.bot.SessionID), mark)
}

func (b *changedBot) awaitLastLine(line string) {
	b.t.Helper()
	testworld.Await(b.app, protocol.EventBotsUpdated, func(m protocol.BotsUpdatedMessage) bool {
		return len(m.Bots) == 1 && protocol.Deref(m.Bots[0].LastLine) == line
	})
}

func (b *changedBot) requireExcerpt(routine string, want ...string) {
	b.t.Helper()
	runBot[protocol.RoutineRun](b.t, b.cli, "routine run", command.RoutineRunArgs{Bot: b.bot.ID, Routine: routine})
	read := b.AwaitACPRead(acpPrompt).Text
	_, talk, _ := strings.Cut(read, "oldest first:\n")
	talk, _, _ = strings.Cut(talk, "\n\nThe routine:")
	said := slices.DeleteFunc(strings.Split(talk, "\n"), func(line string) bool { return !strings.HasPrefix(line, "You: ") })
	if !slices.Equal(said, want) {
		b.t.Fatalf("the routine's run reads that the bot said %q, want %q", said, want)
	}
}

func TestATurnOfTwoTextsUnderLastIsOneMessageEverywhereAPersonOrARoutineReadsIt(t *testing.T) {
	b, phone := textsBot(t, "last")
	b.makesRoutine(b.bot.SessionID, "Mail", mailLine)
	setAnalyticsEnabled(b.app, "true")
	b.writesTwoTexts("words-1")
	phone.expect("waiting", "after the gate")
	b.awaitLastLine("after the gate")

	rows := slices.DeleteFunc(readChatRows(t, b.app, protocol.ChatRowsMessage{SessionID: b.bot.SessionID}).Rows, func(r chatRow) bool { return r.Tag == "card" })
	var tags []string
	for _, row := range rows {
		tags = append(tags, row.Tag)
	}
	if got := strings.Join(tags, " "); got != "user work assistant" || rows[2].Text != "after the gate" {
		t.Fatalf("the turn shows %q, want the words, a work row and the last text", rowTexts(rows))
	}
	b.requireExcerpt("Mail", "You: after the gate")

	var got []string
	for _, record := range streamOutbox(t, b.app, analytics.StreamRun) {
		var run struct {
			BotChat json.RawMessage `json:"bot_chat"`
		}
		if err := json.Unmarshal(record.Props, &run); err != nil {
			t.Fatal(err)
		}
		if run.BotChat != nil {
			got = append(got, string(run.BotChat))
		}
	}
	if want := []string{`{"hidden":1,"sent":0,"shows":"last","texts":2}`}; !slices.Equal(got, want) {
		t.Fatalf("the run records tell of the bot's chat %q, want %q", got, want)
	}
}

func TestATurnUnderSentWithACardAndNothingSentRingsNoPhoneWithAnEarlierTurnsText(t *testing.T) {
	b, phone := textsBot(t, "sent")
	setSetting(t, b.app, "modules_enabled", "true")
	b.makesRoutine("", "Mail", mailLine)
	b.inATurn("words-1", func() { launchedWith(t, b.world, b.bot.SessionID, "?shows=sent").says(t, "The rent is due.") })
	phone.expect("waiting", "The rent is due.")
	b.awaitLastLine("The rent is due.")
	b.requireExcerpt("Mail", "You: The rent is due.")

	session := string(b.bot.SessionID)
	settleFromApp(b.app, testworld.AwaitSession(b.app, session, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) }))
	mark := sendToChat(t, b.app, session, "words-2", "run attn chat place bots/change --subject '{\"bot\":\""+b.bot.ID+"\"}' --text Pinned")
	if rows := turnRows(t, b.app, session, mark); rows[len(rows)-1].Text != "Pinned" {
		t.Fatalf("after a turn that placed a card the chat reads %q, want the card last", rowTexts(rows))
	}
	mark = sendToChat(t, b.app, session, "words-3", `say "All done."`)
	turnEnded(b.app, session, mark)
	phone.expectLoud("waiting", "All done.")
}

func TestABotsAnswerRingsThePhoneAgainAfterASnoozeThroughACompaction(t *testing.T) {
	b, phone := textsBot(t, "all")
	session := b.bot.SessionID
	b.writesTwoTexts("words-1")
	phone.expect("waiting", "after the gate")
	if err := b.cli.SnoozeSession("", session, time.Now().Add(time.Hour)); err != nil {
		t.Fatalf("snooze: %v", err)
	}
	testworld.AwaitSession(b.app, string(session), func(s protocol.Session) bool { return s.TurnSnoozedUntil != nil })
	phone.expectClear(b.app.SelectedProfile(), "s:"+string(session))
	mark := sendToChat(t, b.app, string(session), "compact-1", "/compact")
	compacting := testworld.AwaitSessionSince(b.app, mark, string(session), compactingSession)
	testworld.AwaitStateAfter(b.app, compacting, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	b.app.Send(protocol.WakeTurnMessage{Cmd: protocol.CmdWakeTurn, SessionID: session})
	phone.expectLoud("waiting", "after the gate")
}

func TestWhatABotUnderLastSaidLastIsWhatAttnJudgesItsStopFromWhileItsCommandsRun(t *testing.T) {
	w := newTitlingWorld(t, fakeagent.Claude)
	judged := make(chan string, 1)
	w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
		switch {
		case task.Prompt == "start the server":
			task.AskToUse(fakeagent.ToolAsk{Name: "Bash", Input: map[string]any{"command": "serve"}, Says: "Starting it now."})
		case strings.HasPrefix(task.Prompt, fakeagent.PermissionPrompt):
			task.AnswerWithCacheThenIdle("The server runs. Which page first?", 1000, 5*time.Minute, "serve")
		case task.Prompt == fakeagent.IdlePrompt:
			task.SetBackgroundTasks("serve")
		case strings.Contains(task.Prompt, "Classify how this assistant message ends"):
			judged <- task.Prompt
			task.Answer(`{"verdict":"WAITING"}`)
		default:
			task.Answer("Serve the pages")
		}
	})
	setSetting(t, w.App(), botChatShows, "last")
	app, _, made := idleBot(t, w, fakeagent.Claude)
	session := string(made.SessionID)
	mark := sendToChat(t, app, session, "work", "start the server")
	testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
	if prompt := <-judged; !strings.Contains(prompt, "Which page first?") || strings.Contains(prompt, "Starting it now.") {
		t.Fatalf("attn judges the stop from %q, want the text that shows alone", prompt)
	}
}
