package daemon_test

import (
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

type routineCard struct {
	Bot        string  `json:"bot"`
	What       string  `json:"what"`
	Routine    int     `json:"routine"`
	Name       string  `json:"name"`
	Change     string  `json:"change"`
	Version    int     `json:"version"`
	Run        string  `json:"run"`
	At         string  `json:"at"`
	Line       string  `json:"line"`
	Session    *string `json:"session"`
	NotStarted bool    `json:"not_started"`
	Error      string  `json:"error"`
}

// routineCards are the cards of the bot's chat that one screen of the bots module draws, oldest first.
func routineCards(t *testing.T, app *testworld.Peer, b protocol.Bot, screen string) (texts []string, subjects []routineCard) {
	t.Helper()
	for _, r := range readChatRows(t, app, protocol.ChatRowsMessage{SessionID: b.SessionID}).Rows {
		if r.Tag != "card" || r.Module != "bots" || r.Screen != screen {
			continue
		}
		var subject routineCard
		if err := json.Unmarshal(r.CardSubject, &subject); err != nil {
			t.Fatalf("the card's subject %s: %v", r.CardSubject, err)
		}
		if subject.Bot != b.ID {
			t.Fatalf("the card %q names the bot %q, want %s", r.Text, subject.Bot, b.ID)
		}
		texts, subjects = append(texts, r.Text), append(subjects, subject)
	}
	return texts, subjects
}

func TestEachChangeOfARoutineByTheBotOrTheUserPlacesOneCardInTheBotChat(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli, ledger := idleBot(t, w, fakeagent.Codex)
	fromPage := func(request string, msg any) {
		t.Helper()
		if answer := outcomeOf(app, msg, request); answer.Outcome != protocol.CommandOutcomeOk {
			t.Fatalf("the page's change %s = %+v, want ok", request, answer)
		}
	}
	var changes []string
	var routine int
	requireChange := func(step, change, title string, version int) {
		t.Helper()
		texts, subjects := routineCards(t, app, ledger, "change")
		changes = append(changes, title)
		if !slices.Equal(texts, changes) {
			t.Fatalf("%s: the bot chat's cards are %q, want %q", step, texts, changes)
		}
		name := title[strings.LastIndex(title, "routine ")+len("routine "):]
		want := routineCard{Bot: ledger.ID, What: "routine", Routine: routine, Name: name, Change: change, Version: version}
		if got := subjects[len(subjects)-1]; got != want {
			t.Fatalf("%s: the card's subject is %+v, want %+v", step, got, want)
		}
	}
	shown := func() protocol.Routine {
		t.Helper()
		return runBot[protocol.Routine](t, cli, "routine show", command.RoutineShowArgs{Bot: ledger.ID, Routine: strconv.Itoa(routine)})
	}

	talkUntilIdle(t, app, string(ledger.SessionID), "words-1", "run attn routine new --name Rent --cron '0 9 * * 1' --prompt 'Check the rent.'")
	routine = runBot[protocol.RoutineListResult](t, cli, "routine ls", command.RoutineLsArgs{Bot: ledger.ID}).Routines[0].ID
	requireChange("the bot made a routine", "made", "Made the routine Rent", 1)

	fromPage("page-1", protocol.RoutineSetMessage{Cmd: protocol.CmdRoutineSet, RequestID: "page-1", Routine: routine, Name: protocol.Ptr("Rent check"), Prompt: protocol.Ptr("Check the rent and the water.")})
	requireChange("the user changed it on the page", "changed", "Changed the routine Rent check", 2)

	talkUntilIdle(t, app, string(ledger.SessionID), "words-2", "run attn routine set 'Rent check' --cron '0 10 * * 1'")
	requireChange("the bot changed it", "changed", "Changed the routine Rent check", 3)

	fromPage("page-off", protocol.RoutineSetMessage{Cmd: protocol.CmdRoutineSet, RequestID: "page-off", Routine: routine, Enabled: protocol.Ptr(false)})
	fromPage("page-on", protocol.RoutineSetMessage{Cmd: protocol.CmdRoutineSet, RequestID: "page-on", Routine: routine, Enabled: protocol.Ptr(true)})
	fromPage("page-same", protocol.RoutineSetMessage{Cmd: protocol.CmdRoutineSet, RequestID: "page-same", Routine: routine, Name: protocol.Ptr("Rent check")})
	if texts, _ := routineCards(t, app, ledger, "change"); !slices.Equal(texts, changes) {
		t.Fatalf("switching the routine off and on and saving it unchanged left the cards %q, want %q", texts, changes)
	}

	fromPage("revert-1", protocol.RoutineRevertMessage{Cmd: protocol.CmdRoutineRevert, RequestID: "revert-1", Routine: routine, Revision: protocol.Ptr(shown().Revision)})
	requireChange("the user reverted the bot's change", "changed", "Changed the routine Rent check", 4)
	if now := shown(); protocol.Deref(now.Cron) != "0 9 * * 1" {
		t.Errorf("after Revert the routine runs at %q, want 0 9 * * 1", protocol.Deref(now.Cron))
	}

	fromPage("remove-1", protocol.RoutineRemoveMessage{Cmd: protocol.CmdRoutineRemove, RequestID: "remove-1", Routine: routine})
	requireChange("the user removed it", "removed", "Removed the routine Rent check", 5)
	fromPage("revert-2", protocol.RoutineRevertMessage{Cmd: protocol.CmdRoutineRevert, RequestID: "revert-2", Routine: routine, Revision: protocol.Ptr(5)})
	requireChange("the user reverted the removal", "restored", "Restored the routine Rent check", 6)
}

func TestAOneTimeRoutineLeavesNoCardWhenItsTimeHasPassed(t *testing.T) {
	r := newRoutineWorld(t)
	at := r.now().In(time.UTC).Add(time.Hour).Truncate(time.Hour)
	made := runBot[protocol.Routine](t, r.cli, "routine new", command.RoutineNewArgs{Bot: r.bot.ID, Name: "Call the bank", Prompt: "Remind me.", At: at.Format("2006-01-02T15:04"), TimeZone: "UTC"})
	r.nextHour()
	r.reports(made.ID, "Call the bank.")
	r.takesNote("Call the bank.")
	for !r.routine(made.ID).Removed {
		awaitAutomationChanged(r.app, made.ID)
	}
	if texts, _ := routineCards(t, r.app, r.bot, "change"); !slices.Equal(texts, []string{"Made the routine Call the bank"}) {
		t.Errorf("after its time the bot chat's cards are %q, want only the one that made it", texts)
	}
}

func (r *routineWorld) requireRunCards(step string, want ...string) []routineCard {
	r.t.Helper()
	texts, subjects := routineCards(r.t, r.app, r.bot, "run")
	if !slices.Equal(texts, want) {
		r.t.Fatalf("%s: the bot chat's cards of runs are %q, want %q", step, texts, want)
	}
	return subjects
}

func (r *routineWorld) dueClock(run protocol.RoutineRun) string {
	r.t.Helper()
	due, err := time.Parse(time.RFC3339, run.At)
	if err != nil {
		r.t.Fatal(err)
	}
	return due.Format("15:04")
}

func (r *routineWorld) awaitOwed(step, line string) {
	r.t.Helper()
	testworld.AwaitSessionFromConnect(r.App(), string(r.bot.SessionID), func(s protocol.Session) bool {
		return s.State == protocol.SessionStateIdle && protocol.Deref(s.TurnOwed)
	})
	r.awaitLine(step, line)
}

func (r *routineWorld) awaitWaiting(step, line string) {
	r.t.Helper()
	r.awaitState(r.bot.SessionID, protocol.SessionStateWaitingInput)
	r.awaitLine(step, line)
}

func (r *routineWorld) awaitState(session protocol.SessionID, state protocol.SessionState) {
	r.t.Helper()
	r.t.Logf("the session %s becomes %s", session, state)
	testworld.AwaitSessionFromConnect(r.App(), string(session), func(s protocol.Session) bool {
		return s.State == state && (state != protocol.SessionStateWaitingInput || protocol.Deref(s.TurnOwed))
	})
}

func (r *routineWorld) awaitLine(step, line string) {
	r.t.Helper()
	r.t.Logf("%s: the bot's last line becomes %q", step, line)
	shown := func(bots []protocol.Bot) bool {
		return slices.ContainsFunc(bots, func(b protocol.Bot) bool { return b.ID == r.bot.ID && protocol.Deref(b.LastLine) == line })
	}
	app := r.App()
	if !shown(app.Initial.Bots) {
		testworld.Await(app, protocol.EventBotsUpdated, func(m protocol.BotsUpdatedMessage) bool { return shown(m.Bots) })
	}
}

func TestARoutineRunThatCouldNotFinishIsShownOnceAndStaysTheBotsLastLine(t *testing.T) {
	w, app, cli, phone := phonePushWorldRunning(t, true, true, pairHybrid, fakeagent.Claude)
	r := &routineWorld{world: w, t: t, app: app, cli: cli}
	turnBotsOn(t, app)
	r.bot = runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Ledger"})
	testworld.AwaitSession(app, string(r.bot.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	rent, gas := r.hourly("Rent check", "Check the rent."), r.hourly("Gas check", "Check the gas.")

	r.run("Rent check")
	r.HeadlessTask().FailAtUsageLimit(time.Date(2026, 12, 22, 13, 0, 0, 0, time.UTC))
	limited := r.awaitOutcome(rent.ID, "failed")
	line := "Rent check · " + r.dueClock(limited) + " · " + protocol.Deref(limited.Line)
	phone.expect("waiting", line)
	r.awaitOwed("after the failed run", line)
	chat := string(r.chatOf(rent.ID))
	card := r.requireRunCards("after the failed run", line)[0]
	if want := (routineCard{Bot: r.bot.ID, Routine: rent.ID, Name: "Rent check", Run: limited.ID, At: limited.At, Line: protocol.Deref(limited.Line)}); card.Session == nil || *card.Session != chat {
		t.Errorf("the card opens %v, want the routine chat %s", card.Session, chat)
	} else if card.Session = nil; card != want {
		t.Errorf("the card's subject is %+v, want %+v", card, want)
	}

	r.run("Gas check")
	mark := len(r.app.Log())
	r.reports(gas.ID, "Nothing new.")
	r.HeadlessTask().Answer(noWords)
	r.awaitOutcome(gas.ID, "answered")
	turnEnded(r.app, string(r.bot.SessionID), mark)
	r.awaitOwed("after a run of the bot that said nothing", line)

	requireTalked(t, "continue", talkToChat(r.app, "continue-1", protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: "continue-1", SessionID: protocol.SessionID(chat)}))
	r.HeadlessTask().Fail("the network is down")
	r.awaitRun(rent.ID, "failed again", func(run protocol.RoutineRun) bool {
		return strings.Contains(protocol.Deref(run.Line), "the network is down")
	})
	r.requireRunCards("after Continue failed again", line)

	r.run("Gas check")
	r.HeadlessTask().Die()
	second := r.awaitOutcome(gas.ID, "cut_short")
	next := "Gas check · " + r.dueClock(second) + " · " + protocol.Deref(second.Line)
	phone.expect("waiting", next)
	r.awaitOwed("after another routine's agent died", next)

	r.run("Gas check")
	r.HeadlessTask()
	r.stop(r.chatOf(gas.ID))
	r.awaitOutcome(gas.ID, "interrupted")
	r.requireRunCards("after the user stopped a run", line, next)

	power := r.hourly("Power check", "Check the power.")
	gone := filepath.Join(t.TempDir(), "claude")
	if err := fakeagent.WriteExecutable(gone, []byte("#!/bin/sh\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	setSetting(t, r.app, "claude_chat_executable", gone)
	if err := os.Remove(gone); err != nil {
		t.Fatal(err)
	}
	_ = r.cli.RunCommand("routine run", "", command.RoutineRunArgs{Bot: r.bot.ID, Routine: "Power check"}, &protocol.RoutineRun{})
	unstarted := r.awaitOutcome(power.ID, "failed")
	notStarted := "Power check · " + r.dueClock(unstarted) + " · did not start: "
	texts, _ := routineCards(t, r.app, r.bot, "run")
	if len(texts) != 3 || !strings.HasPrefix(texts[2], notStarted) {
		t.Fatalf("after a run whose agent did not start: the bot chat's cards of runs are %q, want a third that starts with %q", texts, notStarted)
	}
	phone.expect("waiting", texts[2])
	r.awaitWaiting("after a run whose agent did not start", next)
	setSetting(t, r.app, "claude_chat_executable", "")

	water := r.hourly("Water check", "Check the water.")
	r.run("Water check")
	r.reports(water.ID, "Nothing new.")
	r.HeadlessTask().Fail("the network is down")
	phone.expect("run_failed", "")
}

func TestAFailedRoutineRunsCardRingsThePhoneForNoLaterTurnOfTheBot(t *testing.T) {
	w, app, cli, phone := phonePushWorldRunning(t, true, true, pairHybrid, fakeagent.Claude)
	r := &routineWorld{world: w, t: t, app: app, cli: cli}
	turnBotsOn(t, app)
	r.bot = runBot[protocol.Bot](t, cli, "bot new", command.BotNewArgs{Name: "Ledger"})
	testworld.AwaitSession(app, string(r.bot.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	rent := r.hourly("Rent check", "Check the rent.")
	fails := func(reason string) (line string) {
		r.run("Rent check")
		r.HeadlessTask().Fail(reason)
		failed := r.awaitRun(rent.ID, reason, func(run protocol.RoutineRun) bool { return strings.Contains(protocol.Deref(run.Line), reason) })
		return "Rent check · " + r.dueClock(failed) + " · " + protocol.Deref(failed.Line)
	}
	settle := func() {
		settleFromApp(r.app, queriedSession(t, r.cli, string(r.bot.SessionID)))
	}

	phone.expect("waiting", fails("the network is down"))
	settle()
	r.talk("thanks, nothing to do", noWords)
	r.talk("is the rent paid?", "It is paid.")
	phone.expectLoud("waiting", "It is paid.")

	settle()
	mark := len(r.app.Log())
	r.say(r.bot.SessionID, "keep an eye on it")
	turn := r.HeadlessTask()
	line := fails("the bank is closed")
	r.requireNewestRunCard(line)
	turn.Answer(noWords)
	turnEnded(r.app, string(r.bot.SessionID), mark)
	phone.expectLoud("waiting", line)
}

func (r *routineWorld) requireNewestRunCard(line string) {
	r.t.Helper()
	if texts, _ := routineCards(r.t, r.app, r.bot, "run"); len(texts) == 0 || texts[len(texts)-1] != line {
		r.t.Fatalf("the bot chat's cards of runs are %q, want %q last", texts, line)
	}
}

func TestAFailedRoutineRunIsShownOnceThroughARestart(t *testing.T) {
	for _, point := range []string{pausepoint.RoutineRunFailing, pausepoint.RoutineRunAnnounced} {
		t.Run(point, func(t *testing.T) {
			r := newRoutineWorld(t)
			rent := r.hourly("Rent check", "Check the rent.")
			held := r.PauseAt(point)
			r.run("Rent check")
			r.HeadlessTask().Fail("the network is down")
			r.crashAt(held)
			held.Await()
			held.Release()
			failed := r.awaitOutcome(rent.ID, "failed")
			line := "Rent check · " + r.dueClock(failed) + " · " + protocol.Deref(failed.Line)
			r.awaitOwed("after the restart", line)
			r.requireRunCards("after the restart", line)
			r.restart()
			r.reconnect()
			r.advance(daemon.AutomationScheduleTick)
			r.requireRunCards("after a second restart", line)
		})
	}
}

func TestARoutineThatStartsLeavesABotThatAskedAQuestionWaiting(t *testing.T) {
	asks := func(r *routineWorld) {
		r.say(r.bot.SessionID, "start the server")
		r.awaitState(r.bot.SessionID, protocol.SessionStateWaitingInput)
	}
	for name, waits := range map[string]func(*routineWorld){
		"at once": asks,
		"after a restart": func(r *routineWorld) {
			asks(r)
			r.restart()
			r.reconnect()
		},
		"asked since a run did not start": func(r *routineWorld) {
			r.runWithoutAgent("Rent check")
			r.awaitState(r.bot.SessionID, protocol.SessionStateWaitingInput)
			r.run("Rent check")
			r.awaitState(r.bot.SessionID, protocol.SessionStateIdle)
			asks(r)
		},
		"after a restart and a run that did not start": func(r *routineWorld) {
			asks(r)
			r.runWithoutAgent("Rent check")
			r.restart()
			r.reconnect()
		},
	} {
		t.Run(name, func(t *testing.T) {
			r := botWithAQuestion(t)
			rent := r.hourly("Rent check", "Check the rent.")
			waits(r)
			r.awaitState(r.bot.SessionID, protocol.SessionStateWaitingInput)
			mark := len(r.app.Log())
			r.run("Rent check")
			r.settle()
			r.awaitOutcome(rent.ID, "no_reply")
			for _, state := range sessionStatesSince(t, r.app, r.bot.SessionID, mark) {
				if state != protocol.SessionStateWaitingInput {
					t.Errorf("as the routine ran, the bot that asked a question became %s, want %s", state, protocol.SessionStateWaitingInput)
				}
			}
		})
	}
}

// botWithAQuestion is a bot whose answer to "start the server" ends in a question that attn's classifier finds.
func botWithAQuestion(t *testing.T) *routineWorld {
	t.Helper()
	w := newTitlingWorld(t, fakeagent.Claude)
	w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
		switch {
		case task.Prompt == "start the server":
			task.AnswerWithCacheThenIdle("The server runs. Which page first?", 1000, 5*time.Minute, "serve")
		case task.Prompt == fakeagent.IdlePrompt:
			task.SetBackgroundTasks("serve")
		case task.JudgesATurn():
			task.Answer(`{"verdict":"WAITING"}`)
		case strings.Contains(task.Prompt, "Check the rent."):
			task.Answer(noWords)
		default:
			task.Answer("Serve the pages")
		}
	})
	r := &routineWorld{world: w, t: t, app: w.App(), cli: w.Client()}
	turnBotsOn(t, r.app)
	r.bot = runBot[protocol.Bot](t, r.cli, "bot new", command.BotNewArgs{Name: "Ledger"})
	r.awaitState(r.bot.SessionID, protocol.SessionStateIdle)
	return r
}

// runWithoutAgent runs the routine once while its bot's agent is missing, so the run does not start.
func (r *routineWorld) runWithoutAgent(name string) {
	r.t.Helper()
	gone := filepath.Join(r.t.TempDir(), "claude")
	if err := fakeagent.WriteExecutable(gone, []byte("#!/bin/sh\n"), 0o755); err != nil {
		r.t.Fatal(err)
	}
	setSetting(r.t, r.app, "claude_chat_executable", gone)
	if err := os.Remove(gone); err != nil {
		r.t.Fatal(err)
	}
	_ = r.cli.RunCommand("routine run", "", command.RoutineRunArgs{Bot: r.bot.ID, Routine: name}, &protocol.RoutineRun{})
	r.awaitOutcome(r.routine(name).ID, "failed")
	setSetting(r.t, r.app, "claude_chat_executable", "")
}

func sessionStatesSince(t *testing.T, app *testworld.Peer, id protocol.SessionID, mark int) []protocol.SessionState {
	t.Helper()
	var states []protocol.SessionState
	for _, raw := range app.Log()[mark:] {
		var sent struct {
			Session  *protocol.Session  `json:"session"`
			Sessions []protocol.Session `json:"sessions"`
		}
		if err := json.Unmarshal(raw, &sent); err != nil {
			t.Fatal(err)
		}
		if sent.Session != nil {
			sent.Sessions = append(sent.Sessions, *sent.Session)
		}
		for _, session := range sent.Sessions {
			if session.ID == id {
				states = append(states, session.State)
			}
		}
	}
	return states
}

func TestABotThatWaitsSinceARunDidNotStartRestsOnceARoutineStartsAfterARestart(t *testing.T) {
	r := newRoutineWorld(t)
	r.hourly("Rent check", "Check the rent.")
	r.talk("which receipts came in?", "Two receipts.")
	r.runWithoutAgent("Rent check")
	r.awaitState(r.bot.SessionID, protocol.SessionStateWaitingInput)
	r.runWithoutAgent("Rent check")
	r.restart()
	r.reconnect()
	r.awaitState(r.bot.SessionID, protocol.SessionStateWaitingInput)
	r.run("Rent check")
	started := r.HeadlessTask()
	r.awaitState(r.bot.SessionID, protocol.SessionStateIdle)
	started.Answer(noWords)
}

func TestABotWhoseFirstStartWasRetriedRestsOnceARoutineStartsAfterARunThatDidNot(t *testing.T) {
	r := newRoutineWorld(t)
	_, readable := r.losesItsKey()
	r.bot = runBot[protocol.Bot](t, r.cli, "bot new", command.BotNewArgs{Name: "Quill"})
	r.hourly("Rent check", "Check the rent.")
	r.runWithoutAgent("Rent check")
	r.awaitState(r.bot.SessionID, protocol.SessionStateWaitingInput)
	readable()
	for range 2 {
		r.run("Rent check")
		r.HeadlessTask().Answer(noWords)
		r.settle()
		r.awaitState(r.bot.SessionID, protocol.SessionStateWaitingInput)
		r.restart()
		r.reconnect()
	}

	requireTalked(t, "a retry once the key is readable", r.retry(r.bot.SessionID))
	r.awaitState(r.bot.SessionID, protocol.SessionStateIdle)
	r.runWithoutAgent("Rent check")
	r.awaitState(r.bot.SessionID, protocol.SessionStateWaitingInput)
	r.run("Rent check")
	r.HeadlessTask().Answer(noWords)
	r.awaitState(r.bot.SessionID, protocol.SessionStateIdle)
}

func TestABotThatCompactsWhileItWaitsSinceARunDidNotStartRestsOnceARoutineStarts(t *testing.T) {
	r := newRoutineWorld(t)
	setSetting(t, r.app, "chat_idle_compaction_enabled", "true")
	r.hourly("Rent check", "Check the rent.")
	r.set("Rent check", command.RoutineSetArgs{Cron: "0 0 1 1 *"})
	mark := len(r.app.Log())
	r.say(r.bot.SessionID, "which receipts came in?")
	r.HeadlessTask().AnswerWithCache("Two receipts.", 200_000, time.Hour)
	turnEnded(r.app, string(r.bot.SessionID), mark)
	r.awaitArmed(harness.ChatCompactTimer)
	r.runWithoutAgent("Rent check")
	r.awaitState(r.bot.SessionID, protocol.SessionStateWaitingInput)

	r.advance(58 * time.Minute)
	compacting := r.HeadlessTask()
	if compacting.Prompt != "/compact" {
		t.Fatalf("the waiting bot's agent reads %q, want the idle compaction", compacting.Prompt)
	}
	screen := watchChat(t, r.app, string(r.bot.SessionID), "compacting", nil)
	compacting.StartCompacting()
	screen.awaitState(statusIs(protocol.ChatStatusCompacting))
	r.HeadlessTask().Compacted(200_000, 15_000)
	r.HeadlessTask().Answer("")
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	r.awaitState(r.bot.SessionID, protocol.SessionStateWaitingInput)
	r.run("Rent check")
	r.HeadlessTask().Answer(noWords)
	r.awaitState(r.bot.SessionID, protocol.SessionStateIdle)
}
