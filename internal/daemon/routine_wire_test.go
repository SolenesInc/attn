package daemon_test

import (
	"context"
	"fmt"
	"os"
	"reflect"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

type routineWorld struct {
	*world
	t       *testing.T
	app     *testworld.Peer
	cli     *client.Client
	bot     protocol.Bot
	request int
}

func newRoutineWorld(t *testing.T) *routineWorld {
	t.Helper()
	w := &world{World: prepareWorld(t, fakeagent.Claude)}
	if markOf(t, &startingIn2000) == nil {
		pastTheHour := time.Now().Truncate(time.Hour).Add(time.Hour + time.Minute)
		if err := w.program().Clock().Hub.Advance(context.Background(), time.Until(pastTheHour)); err != nil {
			t.Fatalf("start the stepped clock past the hour: %v", err)
		}
	}
	w.start()
	r := &routineWorld{world: w, t: t, app: w.App(), cli: w.Client()}
	turnBotsOn(t, r.app)
	r.bot = runBot[protocol.Bot](t, r.cli, "bot new", command.BotNewArgs{Name: "Ledger"})
	testworld.AwaitSession(r.app, string(r.bot.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	w.stack.AwaitArmed(harness.ChatIdleTimer)
	return r
}

func (r *routineWorld) crashAt(pause *testworld.Pause) {
	r.t.Helper()
	pause.Await()
	r.stack.Kill()
	r.start()
	r.reconnect()
}

func (r *routineWorld) reconnect() {
	r.t.Helper()
	r.app, r.cli = r.App(), r.Client()
}

func (r *routineWorld) hourly(name, prompt string) protocol.Routine {
	r.t.Helper()
	return runBot[protocol.Routine](r.t, r.cli, "routine new", command.RoutineNewArgs{Bot: r.bot.ID, Name: name, Prompt: prompt, Cron: "0 * * * *", TimeZone: "Europe/Stockholm"})
}

func (r *routineWorld) set(name string, change command.RoutineSetArgs) protocol.Routine {
	r.t.Helper()
	change.Bot, change.Routine = r.bot.ID, name
	return runBot[protocol.Routine](r.t, r.cli, "routine set", change)
}

func (r *routineWorld) routine(ref any) protocol.Routine {
	r.t.Helper()
	return runBot[protocol.Routine](r.t, r.cli, "routine show", command.RoutineShowArgs{Bot: r.bot.ID, Routine: fmt.Sprint(ref)})
}

func (r *routineWorld) untilNextHour() time.Duration {
	return r.now().Truncate(time.Hour).Add(time.Hour).Sub(r.now()) + daemon.AutomationScheduleTick
}

func (r *routineWorld) nextHour() {
	r.t.Helper()
	r.advance(r.untilNextHour())
}

func (r *routineWorld) say(session protocol.SessionID, words string) {
	r.t.Helper()
	r.request++
	sendToChat(r.t, r.app, string(session), "said-"+strconv.Itoa(r.request), words)
}

func (r *routineWorld) talk(words, answer string) {
	r.t.Helper()
	mark := len(r.app.Log())
	r.say(r.bot.SessionID, words)
	r.HeadlessTask().Answer(answer)
	turnEnded(r.app, string(r.bot.SessionID), mark)
}

func (r *routineWorld) awaitRun(routine int, what string, done func(protocol.RoutineRun) bool) protocol.RoutineRun {
	r.t.Helper()
	for {
		runs := r.routine(routine).Runs
		newest := slices.IndexFunc(runs, func(run protocol.RoutineRun) bool { return run.State != "skipped" })
		if newest >= 0 && done(runs[newest]) {
			return runs[newest]
		}
		awaitAutomationChanged(r.app, routine)
	}
}

func (r *routineWorld) awaitOutcome(routine int, outcome string) protocol.RoutineRun {
	r.t.Helper()
	return r.awaitRun(routine, outcome, func(run protocol.RoutineRun) bool { return protocol.Deref(run.Outcome) == outcome })
}

func (r *routineWorld) rows(session protocol.SessionID) []chatRow {
	r.t.Helper()
	return readChatRows(r.t, r.app, protocol.ChatRowsMessage{SessionID: session}).Rows
}

// notes are the notes of routines that the bot took, oldest first, as another agent reads them. Its chat shows none.
func (r *routineWorld) notes() []string {
	r.t.Helper()
	read, err := r.cli.SessionTranscript(string(r.bot.SessionID), "")
	if err != nil {
		r.t.Fatal(err)
	}
	var notes []string
	for _, event := range slices.Backward(read.Events) {
		if text := protocol.Deref(event.Text); event.Kind == "attn" && strings.Contains(text, "<attn-note kind=\"routine\"") {
			notes = append(notes, text)
		}
	}
	if shown := attnRows(r.rows(r.bot.SessionID)); len(shown) != 0 {
		r.t.Fatalf("the bot's chat shows what attn handed it: %q", cardTexts(shown))
	}
	return notes
}

func (r *routineWorld) run(name string) {
	r.t.Helper()
	runBot[protocol.RoutineRun](r.t, r.cli, "routine run", command.RoutineRunArgs{Bot: r.bot.ID, Routine: name})
}

func (r *routineWorld) stop(session protocol.SessionID) {
	r.t.Helper()
	r.request++
	id := "stop-" + strconv.Itoa(r.request)
	requireTalked(r.t, "stop", talkToChat(r.app, id, protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: id, SessionID: session}))
}

func (r *routineWorld) chatOf(routine int) protocol.SessionID {
	r.t.Helper()
	session := r.routine(routine).Session
	if session == nil {
		r.t.Fatalf("routine %d has no routine chat", routine)
	}
	return *session
}

// report is what the agent of the routine chat reports from its open run.
func (r *routineWorld) report(chat protocol.SessionID, report string) {
	r.t.Helper()
	var out protocol.RoutineReportResult
	if err := r.cli.RunCommand("routine report", chat, command.RoutineReportArgs{Report: report}, &out); err != nil {
		r.t.Fatalf("report %q: %v", report, err)
	}
}

// reports has the routine's run, which was asked already, report and end.
func (r *routineWorld) reports(routine int, report string) {
	r.t.Helper()
	asked := r.HeadlessTask()
	r.report(r.chatOf(routine), report)
	asked.Answer("Done.")
}

func (r *routineWorld) takesNote(report string) {
	r.t.Helper()
	note := r.HeadlessTask()
	if !strings.HasPrefix(note.Prompt, "<attn-note kind=\"routine\"") || !strings.Contains(note.Prompt, report) {
		r.t.Fatalf("the bot was handed %q, want the routine's note with %q", note.Prompt, report)
	}
	note.Answer("Told: " + report)
	r.awaitRow(r.bot.SessionID, func(row chatRow) bool { return row.Tag == "assistant" && row.Text == "Told: "+report })
}

func (r *routineWorld) awaitRow(session protocol.SessionID, match func(chatRow) bool) {
	r.t.Helper()
	r.request++
	watchChat(r.t, r.app, string(session), "screen-"+strconv.Itoa(r.request), nil).awaitRow(match)
}

func (r *routineWorld) requireNotes(reports ...string) {
	r.t.Helper()
	notes := r.notes()
	ok := len(notes) == len(reports)
	for i := 0; ok && i < len(notes); i++ {
		ok = strings.Contains(notes[i], reports[i])
	}
	if !ok {
		r.t.Fatalf("the bot took the notes %q, want one each for %q", notes, reports)
	}
}

func TestADueRoutineRunsInItsOwnChatAndItsReportReachesTheBotsChat(t *testing.T) {
	r := newRoutineWorld(t)
	rent := r.hourly("Rent check", "Check whether the rent was paid.")

	r.nextHour()
	first := r.HeadlessTask()
	if !strings.HasPrefix(first.Prompt, "Run your routine \"Rent check\" (due ") || !strings.HasSuffix(first.Prompt, "The routine:\nCheck whether the rent was paid.") || strings.Contains(first.Prompt, "The newest part of your chat") {
		t.Fatalf("with nothing said to the bot, its run was asked %q, want the approved prompt with no excerpt", first.Prompt)
	}
	chat := r.chatOf(rent.ID)
	r.report(chat, "**Paid** on the first.\nThe receipt is in the folder.")
	first.Answer("I reported it.")
	r.awaitRow(chat, func(row chatRow) bool {
		return row.Tag == "attn" && row.Text == first.Prompt && row.Source.Kind == protocol.ChatFromKindAutomation && row.Source.Name == "Rent check"
	})
	r.takesNote("**Paid** on the first.\nThe receipt is in the folder.")
	answered := r.awaitOutcome(rent.ID, "answered")
	if due, err := time.Parse(time.RFC3339, answered.At); protocol.Deref(answered.Line) != "Paid on the first." || err != nil || due.Minute() != 0 {
		t.Errorf("the run reads %+v (%v), want its due hour and its report's first line", answered, err)
	}

	r.advance(time.Minute)
	r.talk("and the water bill?", "Not due yet.")
	runBot[protocol.Bot](t, r.cli, "bot set", command.BotSetArgs{Bot: r.bot.ID, Instructions: protocol.Ptr("Answer in rhymes."), Model: "claude-sonnet-fake", Effort: "medium"})
	r.nextHour()
	second := r.HeadlessTask()
	if !strings.Contains(second.Prompt, "oldest first:\nYou: Told: **Paid** on the first.\nThe receipt is in the folder.\nUser: and the water bill?\nYou: Not due yet.\n"+changedNote("", "Answer in rhymes.")+"\n\nThe routine:") {
		t.Errorf("the second run was asked %q, want what was said in the bot's chat since the first, and its new instructions", second.Prompt)
	}
	if second.Model != "claude-sonnet-fake" || second.Effort != "medium" || !strings.Contains(second.Instructions, "Answer in rhymes.") {
		t.Errorf("the second run is on %s at %s with the instructions %q, want the bot's new model, effort and instructions", second.Model, second.Effort, second.Instructions)
	}
	second.Answer(noWords)
	r.awaitOutcome(rent.ID, "no_reply")
	if again := r.chatOf(rent.ID); again != chat {
		t.Errorf("the second run went to the chat %s, want the first's %s", again, chat)
	}
	r.requireNotes("**Paid**")
	testworld.AwaitSession(r.app, string(chat), func(s protocol.Session) bool {
		return s.State == protocol.SessionStateIdle && protocol.Deref(s.Routine) == rent.ID && s.Bot == nil && !protocol.Deref(s.TurnOwed)
	})
}

func TestARoutinesScheduleCountsFromTheMomentItIsSet(t *testing.T) {
	r := newRoutineWorld(t)
	r.advance(time.Hour + r.untilNextHour() - daemon.AutomationScheduleTick - 10*time.Second)
	rent := r.hourly("Rent check", "Check the rent.")
	r.advance(daemon.AutomationScheduleTick)
	r.HeadlessTask().Answer(noWords)
	first := r.awaitOutcome(rent.ID, "no_reply")
	if due, err := time.Parse(time.RFC3339, first.At); err != nil || due.Minute() != 0 {
		t.Errorf("made ten seconds before the hour, the routine ran for %s (%v), want that hour", first.At, err)
	}

	r.advance(44 * time.Minute)
	runBot[protocol.Routine](t, r.cli, "routine set", command.RoutineSetArgs{Bot: r.bot.ID, Routine: "Rent check", Cron: "30 * * * *"})
	r.advance(2 * daemon.AutomationScheduleTick)
	if runs := r.routine(rent.ID).Runs; len(runs) != 1 {
		t.Errorf("moved to half past at a quarter to, the routine ran for a time already past: %+v", runs)
	}
	r.advance(45 * time.Minute)
	r.HeadlessTask().Answer(noWords)
	next := r.awaitRun(rent.ID, "no_reply", func(run protocol.RoutineRun) bool {
		return run.ID != first.ID && protocol.Deref(run.Outcome) == "no_reply"
	})
	if due, err := time.Parse(time.RFC3339, next.At); err != nil || due.Minute() != 30 {
		t.Errorf("the moved routine ran for %s (%v), want half past", next.At, err)
	}
}

func TestARoutineSwitchedOffOverItsTimeRunsNextAtItsNextTime(t *testing.T) {
	r := newRoutineWorld(t)
	rent := r.hourly("Rent check", "Check the rent.")
	r.set("Rent check", command.RoutineSetArgs{Enabled: protocol.Ptr(false)})
	r.nextHour()
	r.advance(10 * time.Minute)
	on := r.set("Rent check", command.RoutineSetArgs{Enabled: protocol.Ptr(true)})
	r.advance(2 * daemon.AutomationScheduleTick)
	if runs := r.routine(rent.ID).Runs; len(runs) != 0 {
		t.Fatalf("switched on after its hour had passed, the routine ran for %+v", runs)
	}
	r.nextHour()
	r.HeadlessTask().Answer(noWords)
	run := r.awaitOutcome(rent.ID, "no_reply")
	ran, ranErr := time.Parse(time.RFC3339, run.At)
	next, nextErr := time.Parse(time.RFC3339, protocol.Deref(on.NextRunAt))
	if ranErr != nil || nextErr != nil || !ran.Equal(next) {
		t.Errorf("the routine ran next for %s, want the %s it showed when it was switched on", run.At, protocol.Deref(on.NextRunAt))
	}
}

func TestARoutineRunGetsOnlyTheNewestPartOfALongBotChat(t *testing.T) {
	excerpt := func(t *testing.T, r *routineWorld) []string {
		t.Helper()
		r.run("Rent check")
		asked := r.HeadlessTask()
		_, talk, _ := strings.Cut(asked.Prompt, "oldest first:\n")
		talk, _, _ = strings.Cut(talk, "\n\nThe routine:")
		asked.Answer(noWords)
		return strings.Split(talk, "\n")
	}
	t.Run("at most forty messages", func(t *testing.T) {
		r := newRoutineWorld(t)
		r.hourly("Rent check", "Check the rent.")
		for i := range 22 {
			r.talk("question "+strconv.Itoa(i), "answer "+strconv.Itoa(i))
		}
		if lines := excerpt(t, r); len(lines) != 40 || lines[0] != "User: question 2" || lines[39] != "You: answer 21" {
			t.Errorf("the run was given %d messages, %q to %q, want the newest 40", len(lines), lines[0], lines[len(lines)-1])
		}
	})
	t.Run("at most two thousand characters of one and eight thousand of all", func(t *testing.T) {
		r := newRoutineWorld(t)
		r.hourly("Rent check", "Check the rent.")
		for i := range 5 {
			r.talk("question "+strconv.Itoa(i), strings.Repeat(strconv.Itoa(i), 3000))
		}
		lines := excerpt(t, r)
		if total := len([]rune(strings.Join(lines, "\n"))); total > 8000 || total < 5000 || lines[len(lines)-1] != "You: "+strings.Repeat("4", 1999)+"…" {
			t.Errorf("the run was given %d characters in %d messages, want at most 8000, each cut to 2000", total, len(lines))
		}
	})
}

func TestARoutinesResultIsHandedOnceThroughARestartAndAStop(t *testing.T) {
	const report = "Rent is overdue."
	t.Run("the home stops after the run ended and before the note is in the bot's chat", func(t *testing.T) {
		r := newRoutineWorld(t)
		rent := r.hourly("Rent check", "Check the rent.")
		handing := r.PauseAt(pausepoint.RoutineResultHanding)
		r.run("Rent check")
		r.reports(rent.ID, report)
		r.crashAt(handing)
		handing.Await()
		handing.Release()
		r.takesNote(report)
		r.awaitOutcome(rent.ID, "answered")
		r.restart()
		r.reconnect()
		r.requireNotes(report)
	})
	t.Run("the home stops after the prompt was placed and before the run reads delivered", func(t *testing.T) {
		r := newRoutineWorld(t)
		rent := r.hourly("Rent check", "Check the rent.")
		placed := r.PauseAt(pausepoint.RoutinePromptPlaced)
		r.elapse(r.untilNextHour())
		asked := r.HeadlessTask()
		r.crashAt(placed)
		run := r.awaitRun(rent.ID, "delivered", func(run protocol.RoutineRun) bool { return run.State == "delivered" })
		r.report(r.chatOf(rent.ID), report)
		asked.Answer("Done.")
		r.takesNote(report)
		r.requireNotes(report)
		if ended := r.awaitOutcome(rent.ID, "answered"); ended.ID != run.ID {
			t.Errorf("the run that reported is %s, want the one before the restart, %s", ended.ID, run.ID)
		}
		if prompts := attnRows(r.rows(r.chatOf(rent.ID))); len(prompts) != 1 {
			t.Errorf("the routine chat holds the prompts %q, want it once", cardTexts(prompts))
		}
	})
	t.Run("the person stops the bot while the note waits", func(t *testing.T) {
		r := newRoutineWorld(t)
		rent := r.hourly("Rent check", "Check the rent.")
		placed := r.PassesOf(pausepoint.RoutineResultPlaced)
		r.say(r.bot.SessionID, "sort the receipts")
		r.HeadlessTask()
		r.run("Rent check")
		r.reports(rent.ID, report)
		<-placed
		r.awaitOutcome(rent.ID, "answered")
		r.stop(r.bot.SessionID)
		r.requireNotes()
		r.say(r.bot.SessionID, "carry on")
		words := r.HeadlessTask()
		words.Answer("Carrying on.")
		r.takesNote(report)
		r.requireNotes(report)
	})
	t.Run("the bot waits for an approval", func(t *testing.T) {
		r := newRoutineWorld(t)
		rent := r.hourly("Rent check", "Check the rent.")
		requireTalked(t, "ask before each call", talkToChat(r.app, "mode-1", protocol.ChatPermissionModeMessage{Cmd: protocol.CmdChatPermissionMode, RequestID: "mode-1", SessionID: r.bot.SessionID, Mode: protocol.ChatPermissionModeAcceptEdits}))
		r.say(r.bot.SessionID, "clear the build folder")
		r.HeadlessTask().AskToUse(fakeagent.ToolAsk{Name: "Bash", Input: map[string]any{"command": "rm -rf build"}})
		screen := watchChat(t, r.app, string(r.bot.SessionID), "approvals", nil)
		waiting := screen.awaitRow(func(row chatRow) bool {
			return row.Tag == "call" && row.Approval != nil && row.Approval.State == "waiting"
		})
		r.run("Rent check")
		r.reports(rent.ID, report)
		r.awaitOutcome(rent.ID, "answered")
		r.requireNotes()
		if result := approve(t, r.app, string(r.bot.SessionID), waiting.ID, "approve-1", "now", ""); !result.Success {
			t.Fatalf("approve: %s", testworld.Refusal(result))
		}
		r.HeadlessTask().Answer("Cleared.")
		r.takesNote(report)
		r.requireNotes(report)
	})
	t.Run("the next run ends with no reply while the note waits", func(t *testing.T) {
		r := newRoutineWorld(t)
		rent := r.hourly("Rent check", "Check the rent.")
		r.say(r.bot.SessionID, "sort the receipts")
		sorting := r.HeadlessTask()
		r.run("Rent check")
		r.reports(rent.ID, report)
		r.awaitOutcome(rent.ID, "answered")
		r.run("Rent check")
		r.HeadlessTask().Answer(noWords)
		r.awaitOutcome(rent.ID, "no_reply")
		r.requireNotes()
		sorting.Answer("Sorted.")
		r.takesNote(report)
		r.requireNotes(report)
	})
}

func TestARoutineRunTellsTheBotOnlyWhatItLastReportedAndOnlyOnceItEnds(t *testing.T) {
	r := newRoutineWorld(t)
	rent := r.hourly("Rent check", "Check the rent.")
	r.run("Rent check")
	r.HeadlessTask().AskToUse(fakeagent.ToolAsk{Name: "Bash", Input: map[string]any{"command": "cat rent.md"}, Says: "I will read the ledger first."})
	reading := r.HeadlessTask()
	r.report(r.chatOf(rent.ID), "The rent may be due.")
	r.report(r.chatOf(rent.ID), "The rent is due\nPay it by Friday.")
	r.requireNotes()
	reading.Answer("I told the bot.")
	r.takesNote("The rent is due\nPay it by Friday.")
	if told := r.awaitOutcome(rent.ID, "answered"); protocol.Deref(told.Line) != "The rent is due" {
		t.Errorf("the run that reported reads %+v, want its last report's first line", told)
	}

	for _, quiet := range []struct{ says, line string }{{"**No news** on the rent.\nI checked rent.md.", "No news on the rent."}, {"", ""}, {"NO_REPLY", ""}} {
		before := r.routine(rent.ID).Runs[0].ID
		r.run("Rent check")
		r.HeadlessTask().Answer(quiet.says)
		ended := r.awaitRun(rent.ID, "no_reply", func(run protocol.RoutineRun) bool {
			return run.ID != before && protocol.Deref(run.Outcome) == "no_reply"
		})
		if protocol.Deref(ended.Line) != quiet.line {
			t.Errorf("the run that wrote %q and reported nothing reads %+v, want the line %q", quiet.says, ended, quiet.line)
		}
	}
	r.requireNotes("The rent is due\nPay it by Friday.")

	before := r.routine(rent.ID).Runs
	r.restart()
	r.reconnect()
	if after := r.routine(rent.ID).Runs; !reflect.DeepEqual(after, before) {
		t.Errorf("after a restart the runs read %+v, want %+v", after, before)
	}
}

func TestARunThatReportedAndThenFailedOrWasStoppedStillTellsTheBot(t *testing.T) {
	for name, ending := range map[string]struct {
		outcome string
		end     func(r *routineWorld, asked *fakeagent.HeadlessTask, chat protocol.SessionID)
	}{
		"failed": {"failed", func(r *routineWorld, asked *fakeagent.HeadlessTask, _ protocol.SessionID) {
			asked.Fail("the network is down")
		}},
		"died":    {"cut_short", func(r *routineWorld, asked *fakeagent.HeadlessTask, _ protocol.SessionID) { asked.Die() }},
		"stopped": {"interrupted", func(r *routineWorld, _ *fakeagent.HeadlessTask, chat protocol.SessionID) { r.stop(chat) }},
	} {
		t.Run(name, func(t *testing.T) {
			r := newRoutineWorld(t)
			rent := r.hourly("Rent check", "Check the rent.")
			r.run("Rent check")
			asked := r.HeadlessTask()
			r.report(r.chatOf(rent.ID), "The rent is due.")
			ending.end(r, asked, r.chatOf(rent.ID))
			r.takesNote("The rent is due.")
			r.awaitOutcome(rent.ID, ending.outcome)
			r.requireNotes("The rent is due.")
		})
	}
}

func TestWhatThePersonAsksInARoutineChatReachesTheBotOnlyWhenTheRunReportsIt(t *testing.T) {
	r := newRoutineWorld(t)
	rent := r.hourly("Rent check", "Check the rent.")
	r.run("Rent check")
	r.HeadlessTask().Fail("the network is down")
	if failed := r.awaitOutcome(rent.ID, "failed"); !strings.Contains(protocol.Deref(failed.Line), "the network is down") {
		t.Errorf("the failed run reads %+v, want why it failed", failed)
	}
	r.requireNotes()
	chat := r.chatOf(rent.ID)

	requireTalked(t, "continue", talkToChat(r.app, "continue-1", protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: "continue-1", SessionID: chat}))
	r.reports(rent.ID, "Paid after all.")
	r.takesNote("Paid after all.")
	r.awaitOutcome(rent.ID, "answered")

	r.say(chat, "and the water?")
	r.HeadlessTask().Answer("The water is paid too.")
	r.awaitRow(chat, func(row chatRow) bool { return row.Tag == "assistant" && row.Text == "The water is paid too." })
	r.say(chat, "and the deposit?")
	r.reports(rent.ID, "The deposit is back.")
	r.takesNote("The deposit is back.")

	r.run("Rent check")
	last := r.HeadlessTask()
	r.report(chat, "Paid again.")
	r.asBot("routine remove", command.RoutineRemoveArgs{Routine: "Rent check"})
	last.Answer("Done.")
	r.takesNote("Paid again.")
	r.awaitOutcome(rent.ID, "answered")
	r.requireNotes("Paid after all.", "The deposit is back.", "Paid again.")
}

func TestOnlyARoutinesRunReports(t *testing.T) {
	r := newRoutineWorld(t)
	rent := r.hourly("Rent check", "Check the rent.")
	r.run("Rent check")
	r.HeadlessTask().Answer("")
	r.awaitOutcome(rent.ID, "no_reply")
	r.say(r.bot.SessionID, "how is the rent?")
	r.HeadlessTask()
	plain := chatAtRest(t, r.world, r.app, fakeagent.Claude)
	for who, session := range map[string]protocol.SessionID{
		"the bot in its own chat": r.bot.SessionID, "a routine chat between runs": r.chatOf(rent.ID), "an ordinary chat": protocol.SessionID(plain),
	} {
		if read := r.refusal(session, `routine_report({report: "The rent is due."})`); read != reportElsewhere {
			t.Errorf("a report from %s answers %q, want %q", who, read, reportElsewhere)
		}
	}
	r.requireNotes()
}

func TestARoutineRunThatCannotFinishReadsWhy(t *testing.T) {
	homeIn(t, newYork)
	r := newRoutineWorld(t)
	rent := r.hourly("Rent check", "Check the rent.")
	r.run("Rent check")
	r.HeadlessTask().FailAtUsageLimit(time.Date(2026, 12, 22, 13, 0, 0, 0, time.UTC))
	limited := r.awaitOutcome(rent.ID, "failed")
	if got := protocol.Deref(limited.Line); !strings.HasSuffix(got, "Usage limit reached · Five-hour limit resets at Tue, Dec 22 08:00") {
		t.Errorf("the run a usage limit stopped reads %q", got)
	}

	r.run("Rent check")
	r.HeadlessTask()
	if code, message := refusedBot(t, r.cli, "routine run", command.RoutineRunArgs{Bot: r.bot.ID, Routine: "Rent check"}); code != "working" {
		t.Errorf("a second run beside a working one = %s %q, want working", code, message)
	}
	r.nextHour()
	cancelled := func() bool {
		return slices.ContainsFunc(automationRuns(t, r.cli, rent.ID), func(run protocol.AutomationRunSummary) bool {
			return run.State == "cancelled" && strings.HasPrefix(protocol.Deref(run.OccurrenceKey), "scheduled:")
		})
	}
	for !cancelled() {
		awaitAutomationChanged(r.app, rent.ID)
	}
	r.stop(r.chatOf(rent.ID))
	r.awaitOutcome(rent.ID, "interrupted")
	r.requireNotes()
	var listed []string
	for _, run := range r.routine(rent.ID).Runs {
		listed = append(listed, run.State+": "+protocol.Deref(run.Outcome))
	}
	if want := []string{"skipped: ", "delivered: interrupted", "delivered: failed"}; !slices.Equal(listed, want) {
		t.Errorf("the routine lists %q, want %q", listed, want)
	}
}

func TestARoutineRunCanRemoveOrSwitchOffItsOwnRoutineAndItsResultIsHandedOnce(t *testing.T) {
	for name, act := range map[string]func(r *routineWorld, chat protocol.SessionID) protocol.Routine{
		"routine_remove": func(r *routineWorld, chat protocol.SessionID) (out protocol.Routine) {
			if err := r.cli.RunCommand("routine remove", chat, command.RoutineRemoveArgs{Routine: "Rent check"}, &out); err != nil {
				r.t.Fatal(err)
			}
			return out
		},
		"routine_set": func(r *routineWorld, chat protocol.SessionID) (out protocol.Routine) {
			if err := r.cli.RunCommand("routine set", chat, command.RoutineSetArgs{Routine: "Rent check", Enabled: protocol.Ptr(false)}, &out); err != nil {
				r.t.Fatal(err)
			}
			return out
		},
	} {
		t.Run(name, func(t *testing.T) {
			r := newRoutineWorld(t)
			rent := r.hourly("Rent check", "Check the rent once.")
			r.run("Rent check")
			asked := r.HeadlessTask()
			if after := act(r, r.chatOf(rent.ID)); after.ID != rent.ID || after.Enabled && !after.Removed {
				t.Fatalf("%s from the run left %+v", name, after)
			}
			r.report(r.chatOf(rent.ID), "Paid, so I stopped checking.")
			asked.Answer("Done.")
			r.takesNote("Paid, so I stopped checking.")
			r.awaitOutcome(rent.ID, "answered")
			r.requireNotes("Paid, so I stopped checking.")
		})
	}
}

func TestWhatAttnsInboxRingsInABotsChatIsWrappedAsANoteAndNowhereElse(t *testing.T) {
	r := newRoutineWorld(t)
	registerSessions(t, r.world, r.cli, "lead")
	session := chatAtRest(t, r.world, r.app, fakeagent.Claude)
	sendAgentMessage(t, r.cli, "lead", session, "the build is red")
	plain := r.HeadlessTask()
	plain.Answer("Seen.")
	sendAgentMessage(t, r.cli, "lead", string(r.bot.SessionID), "the build is red")
	rung := r.HeadlessTask()
	rung.Answer(noWords)
	if strings.Contains(plain.Prompt, "attn-note") || !strings.Contains(plain.Prompt, "attn inbox") {
		t.Errorf("an ordinary chat was rung with %q", plain.Prompt)
	}
	if want := "<attn-note kind=\"inbox\">\n" + plain.Prompt + "\n</attn-note>"; rung.Prompt != want {
		t.Errorf("the bot's chat was rung with %q, want %q", rung.Prompt, want)
	}
}

func (r *routineWorld) refused(name string, args any, want ...string) {
	r.t.Helper()
	code, message := refusedBot(r.t, r.cli, name, args)
	if code != want[0] {
		r.t.Errorf("%s %+v = %s %q, want %s", name, args, code, message, want[0])
	}
	for _, words := range want[1:] {
		if !strings.Contains(message, words) {
			r.t.Errorf("%s %+v = %q, want it to say %q", name, args, message, words)
		}
	}
}

func (r *routineWorld) automations() []protocol.AutomationDefinitionSummary {
	r.t.Helper()
	listed, err := r.cli.AutomationDefinitions()
	if err != nil {
		r.t.Fatal(err)
	}
	return listed.Definitions
}

func TestTheRoutineCommandsMakeChangeRunRevertAndRemoveABotsRoutines(t *testing.T) {
	r := newRoutineWorld(t)
	made := runBot[protocol.Routine](t, r.cli, "routine new", command.RoutineNewArgs{Bot: "ledger", Name: "Morning check-in", Cron: "30 8 * * 1-5", Prompt: "Read the renewals."})
	id := strconv.Itoa(made.ID)
	if made.TimeZone != nil || made.CatchUp != protocol.RoutineCatchUpLatest || made.When != "Weekdays at 08:30" || !made.Enabled || made.Bot != r.bot.ID || made.NextRunAt == nil {
		t.Errorf("a routine made with only a schedule = %+v, want it on, naming no time zone, catching up the latest", made)
	}
	own := func(name string, args any) (out protocol.Routine) {
		t.Helper()
		if err := r.cli.RunCommand(name, r.bot.SessionID, args, &out); err != nil {
			t.Fatalf("%s from the bot's own agent: %v", name, err)
		}
		return out
	}
	if second := own("routine new", command.RoutineNewArgs{Name: "Deposit", At: "2099-01-05T09:00", TimeZone: "Europe/Stockholm", Prompt: "Ask about the deposit."}); second.Bot != r.bot.ID || second.CatchUp != protocol.RoutineCatchUpLatest || protocol.Deref(second.At) != "2099-01-05T09:00" {
		t.Errorf("the bot's own agent made %+v, want a one-time routine of its bot", second)
	}
	var listed protocol.RoutineListResult
	if err := r.cli.RunCommand("routine ls", r.bot.SessionID, command.RoutineLsArgs{}, &listed); err != nil || len(listed.Routines) != 2 {
		t.Errorf("routine ls from the bot's own agent = %+v (%v), want both routines", listed, err)
	}
	if all := r.automations(); len(all) != 2 || protocol.Deref(all[0].Bot) == "" || protocol.Deref(all[0].Bot) != protocol.Deref(all[1].Bot) {
		t.Errorf("automation list = %+v, want both routines with their bot", all)
	}

	if set := runBot[protocol.Routine](t, r.cli, "routine set", command.RoutineSetArgs{Bot: "Ledger", Routine: "MORNING check-in", At: "2099-02-01T10:00"}); set.Cron != nil || protocol.Deref(set.At) != "2099-02-01T10:00" || set.Prompt != made.Prompt || set.ID != made.ID {
		t.Errorf("giving the routine one time left %+v, want its cron replaced and the rest kept", set)
	}
	if set := own("routine set", command.RoutineSetArgs{Routine: id, Cron: "0 9 * * *"}); set.At != nil || set.When != "Every day at 09:00" {
		t.Errorf("giving the routine a cron left %+v, want its one time replaced", set)
	}
	if back := own("routine revert", command.RoutineRevertArgs{Routine: "Morning check-in"}); protocol.Deref(back.At) != "2099-02-01T10:00" {
		t.Errorf("reverting the change left %+v, want its one time back", back)
	}
	if again := own("routine revert", command.RoutineRevertArgs{Routine: id}); again.When != "Every day at 09:00" {
		t.Errorf("a second revert left %+v, want the change back", again)
	}

	run := runBot[protocol.RoutineRun](t, r.cli, "routine run", command.RoutineRunArgs{Routine: id})
	r.HeadlessTask().Answer(noWords)
	if ended := r.awaitOutcome(made.ID, "no_reply"); ended.ID != run.ID {
		t.Errorf("the run that ended is %s, want the one routine run started, %s", ended.ID, run.ID)
	}
	chat := r.chatOf(made.ID)
	own("routine set", command.RoutineSetArgs{Routine: "Morning check-in", Name: "Renewals"})
	testworld.AwaitSessionFromConnect(r.App(), string(chat), func(s protocol.Session) bool { return s.Label == "Renewals" })

	if removed := own("routine remove", command.RoutineRemoveArgs{Routine: "Renewals"}); !removed.Removed {
		t.Errorf("routine remove = %+v, want it removed", removed)
	}
	r.refused("routine show", command.RoutineShowArgs{Bot: "Ledger", Routine: "Renewals"}, "not_found")
	if shown := r.routine(id); !shown.Removed || len(shown.Runs) != 1 {
		t.Errorf("the removed routine reads %+v by id, want it removed with its run", shown)
	}
	if back := own("routine revert", command.RoutineRevertArgs{Routine: id}); back.Removed || back.Name != "Renewals" || r.chatOf(made.ID) != chat {
		t.Errorf("reverting the removal = %+v, want the routine back with its routine chat", back)
	}
	if gone := own("routine revert", command.RoutineRevertArgs{Routine: "Deposit"}); !gone.Removed {
		t.Errorf("reverting the change that made a routine = %+v, want it removed", gone)
	}
}

func TestABotNamesARoutineByTheIDRoutineLsPrints(t *testing.T) {
	r := newRoutineWorld(t)
	rent := r.hourly("Rent check", "Check the rent.")
	bot := agentToolsCaller{w: r.world, bearer: agentCredential(t, r.world, "c."+string(r.bot.SessionID))}
	text, failed := bot.script(t, "attn_do", `const id = routine_ls({}).routines[0].id;
routine_set({routine: id, name: "Renewals"});
const shown = routine_show({routine: id}).name;
routine_remove({routine: id});
const removed = routine_show({routine: id}).removed;
routine_revert({routine: id});
routine_run({routine: id});
return JSON.stringify([id, shown, removed]);`)
	if said, _ := scriptAnswer(t, text); failed || said != fmt.Sprintf(`[%d,"Renewals",true]`, rent.ID) {
		t.Fatalf("the routine commands given the id routine_ls prints answered %q, want each to take it", text)
	}
	r.HeadlessTask().Answer(noWords)
	if back := r.routine(rent.ID); back.Removed || back.Name != "Renewals" {
		t.Errorf("the routine reads %+v, want it renamed and back", back)
	}
	r.awaitOutcome(rent.ID, "no_reply")
}

func TestABotsChatAndItsRoutineChatsReadEachOthersAsksAndNobodyElseDoes(t *testing.T) {
	r := newRoutineWorld(t)
	rent := r.hourly("Rent check", "Check the rent.")
	r.run("Rent check")
	run := r.HeadlessTask()
	chat := r.chatOf(rent.ID)
	other := runBot[protocol.Bot](t, r.cli, "bot new", command.BotNewArgs{Name: "Porter"})
	registerSessions(t, r.world, r.cli, "ordinary")
	open := func(asker protocol.SessionID) string {
		t.Helper()
		asked, err := r.cli.AskOpen(asker, "", cacheAsk, "", r.Path("shop"))
		if err != nil {
			t.Fatalf("%s asks: %v", asker, err)
		}
		return asked.ID
	}
	fromRun, fromBot := open(chat), open(r.bot.SessionID)

	for reader, askID := range map[protocol.SessionID]string{r.bot.SessionID: fromRun, chat: fromBot} {
		if shown, err := r.cli.AskShow(reader, askID); err != nil || shown.Held || protocol.Deref(shown.Overseen) || shown.Markdown != cacheAsk {
			t.Errorf("%s reads %s as %+v (%v), want the ask, neither held nor overseen", reader, askID, shown, err)
		}
		if _, err := r.cli.AskAmend(reader, askID, "One more fact.", r.Path("shop")); err == nil {
			t.Errorf("%s amended %s, which another chat of its bot asked", reader, askID)
		}
		if err := r.cli.AskClose(reader, askID, "no longer needed"); err == nil {
			t.Errorf("%s withdrew %s, which another chat of its bot asked", reader, askID)
		}
		var followUp protocol.Ask
		if err := r.cli.RunCommand("ask", reader, command.AskArgs{Markdown: cacheAsk, Re: askID, BaseDir: r.Path("shop")}, &followUp); err == nil {
			t.Errorf("%s followed up %s, which another chat of its bot asked", reader, askID)
		}
	}
	for _, stranger := range []protocol.SessionID{other.SessionID, "ordinary"} {
		for _, askID := range []string{fromRun, fromBot} {
			if shown, err := r.cli.AskShow(stranger, askID); err == nil {
				t.Errorf("%s reads %s as %+v, want it refused", stranger, askID, shown)
			}
		}
	}

	run.Answer(noWords)
	r.awaitOutcome(rent.ID, "no_reply")
	answerCacheAsk(t, r.app, fromRun)
	told := r.HeadlessTask()
	told.Answer(noWords)
	r.awaitRow(chat, func(row chatRow) bool { return row.Text == told.Prompt && strings.Contains(row.Text, fromRun) })
	for _, row := range r.rows(r.bot.SessionID) {
		if strings.Contains(row.Text, fromRun) {
			t.Errorf("the bot's chat holds %q, want the answer only in the routine chat that asked", row.Text)
		}
	}
}

func TestTheRoutineCommandsRefuseWhatTheyCannotDo(t *testing.T) {
	r := newRoutineWorld(t)
	runBot[protocol.Routine](t, r.cli, "routine new", command.RoutineNewArgs{Bot: "Ledger", Name: "Rent check", Cron: "0 9 * * *", Prompt: "Check the rent."})
	other := runBot[protocol.Routine](t, r.cli, "routine new", command.RoutineNewArgs{Bot: "Ledger", Name: "Deposit", Cron: "0 9 * * *", Prompt: "Check the deposit."})

	r.refused("routine ls", command.RoutineLsArgs{}, "no_bot")
	r.refused("routine ls", command.RoutineLsArgs{Bot: "Nobody"}, "bot_not_found")
	r.refused("routine new", command.RoutineNewArgs{Name: "x", Cron: "0 9 * * *", Prompt: "x"}, "no_bot")
	for name, args := range map[string]any{
		"routine show":   command.RoutineShowArgs{Bot: "Ledger", Routine: "Nothing"},
		"routine set":    command.RoutineSetArgs{Bot: "Ledger", Routine: "Nothing", Prompt: "x"},
		"routine remove": command.RoutineRemoveArgs{Bot: "Ledger", Routine: "Nothing"},
		"routine run":    command.RoutineRunArgs{Bot: "Ledger", Routine: "Nothing"},
		"routine revert": command.RoutineRevertArgs{Bot: "Ledger", Routine: "999"},
	} {
		r.refused(name, args, "not_found")
	}
	r.refused("routine new", command.RoutineNewArgs{Bot: "Ledger", Name: "RENT CHECK", Cron: "0 9 * * *", Prompt: "x"}, "exists", "Rent check")
	r.refused("routine set", command.RoutineSetArgs{Bot: "Ledger", Routine: "Deposit", Name: "rent check"}, "exists", "Rent check")
	r.refused("routine set", command.RoutineSetArgs{Bot: "Ledger", Routine: "Deposit"}, "nothing_to_set")
	r.refused("routine new", command.RoutineNewArgs{Bot: "Ledger", Name: "x", Cron: "every day", Prompt: "x"}, "bad_schedule")
	r.refused("routine new", command.RoutineNewArgs{Bot: "Ledger", Name: "x", At: "tomorrow", Prompt: "x"}, "bad_schedule")
	r.refused("routine new", command.RoutineNewArgs{Bot: "Ledger", Name: "x", At: "2020-12-21T09:00", TimeZone: "Europe/Stockholm", Prompt: "x"}, "passed", "2020-12-21T09:00 has passed. It is now ", " CET. Give a time that is still to come.")
	runBot[protocol.Routine](t, r.cli, "routine set", command.RoutineSetArgs{Routine: strconv.Itoa(other.ID), Enabled: protocol.Ptr(false)})
	r.refused("routine run", command.RoutineRunArgs{Bot: "Ledger", Routine: "Deposit"}, "off")
	runBot[protocol.Routine](t, r.cli, "routine remove", command.RoutineRemoveArgs{Bot: "Ledger", Routine: "Deposit"})

	renamed := fmt.Sprintf("api_version: attn.dev/automations/v1alpha1\nname: rent CHECK\nbot: %s\ntrigger: {type: scheduled, schedule: {cron: \"0 9 * * *\", time_zone: UTC}, catch_up: latest}\nprompt: Check.\n", r.bot.ID)
	if _, err := r.cli.AutomationApply(renamed); err == nil || !strings.Contains(err.Error(), "Rent check") {
		t.Errorf("automation apply of a routine named rent CHECK = %v, want it refused for Rent check", err)
	}
	if all := r.automations(); len(all) != 1 {
		t.Errorf("the refusals left the automations %+v, want only Rent check", all)
	}
}

func TestRemovingABotRemovesItsRoutinesAndTheirChats(t *testing.T) {
	r := newRoutineWorld(t)
	rent := r.hourly("Rent check", "Check the rent.")
	r.run("Rent check")
	r.HeadlessTask().Answer(noWords)
	r.awaitOutcome(rent.ID, "no_reply")
	chat := r.chatOf(rent.ID)
	runBot[protocol.Bot](t, r.cli, "bot remove", command.BotRemoveArgs{Bot: "Ledger"})
	awaitClosed(r.app, string(chat))
	if all := r.automations(); len(all) != 0 {
		t.Errorf("with its bot removed automation list = %+v, want none", all)
	}
}

func TestARoutineChatClosesOnceItsRoutineIsRemovedAndItsRunHasEnded(t *testing.T) {
	r := newRoutineWorld(t)
	rent := r.hourly("Rent check", "Check the rent.")
	r.run("Rent check")
	chat := r.chatOf(rent.ID)
	closing := func(request string) protocol.CommandOutcomeEvent {
		return outcomeOf(r.app, protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: chat, RequestID: protocol.Ptr(request)}, request)
	}
	if kept := closing("routine"); kept.Outcome != protocol.CommandOutcomeRefused || !strings.Contains(protocol.Deref(kept.Reason), "attn routine remove") {
		t.Errorf("closing the chat of a routine that is there = %+v, want it refused with the way out", kept)
	}
	testworld.AwaitSessionFromConnect(r.App(), string(chat), func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	runBot[protocol.Routine](t, r.cli, "routine remove", command.RoutineRemoveArgs{Bot: "Ledger", Routine: "Rent check"})
	if working := closing("working"); working.Outcome != protocol.CommandOutcomeRefused || strings.Contains(protocol.Deref(working.Reason), "attn routine remove") {
		t.Errorf("closing the chat while the removed routine's run works = %+v, want it refused until the run ends", working)
	}
	r.reports(rent.ID, "The rent is paid")
	r.takesNote("The rent is paid")
	mustProfileRequest(r.app, protocol.DesktopShowSessionMessage{Cmd: protocol.CmdDesktopShowSession, RequestID: "open-run", SessionID: chat}, "open-run")
	if done := closing("done"); done.Outcome != protocol.CommandOutcomeOk {
		t.Errorf("closing the chat of a removed routine = %+v, want it closed", done)
	}
	awaitClosed(r.app, string(chat))
}

func TestClosingTheTileOfARoutineChatOnlyTakesItOffTheDesktop(t *testing.T) {
	r := newRoutineWorld(t)
	rent := r.hourly("Rent check", "Check the rent.")
	r.run("Rent check")
	r.HeadlessTask().Answer(noWords)
	r.awaitOutcome(rent.ID, "no_reply")
	chat := r.chatOf(rent.ID)
	for _, removed := range []bool{false, true} {
		if removed {
			runBot[protocol.Routine](t, r.cli, "routine remove", command.RoutineRemoveArgs{Bot: "Ledger", Routine: "Rent check"})
		}
		if shown := requestShowSession(r.app, string(chat)); !shown.Success {
			t.Fatalf("Open run with the routine removed=%t: %s", removed, protocol.Deref(shown.Error))
		}
		desktop, pane := placedPane(t, r.world, string(chat))
		if closed := closeTileFromApp(r.app, desktop.ID, pane); !closed.Success || closed.ClosedSessionID != nil {
			t.Fatalf("closing its tile with the routine removed=%t = %+v, want the tile gone and the chat kept", removed, closed)
		}
		now := r.App().Initial
		if slices.ContainsFunc(now.Desktops, func(d protocol.Desktop) bool {
			return slices.ContainsFunc(d.Panes, func(p protocol.DesktopPane) bool { return p.SessionID == chat })
		}) || !slices.ContainsFunc(now.Sessions, func(s protocol.Session) bool { return s.ID == chat }) {
			t.Errorf("with the routine removed=%t the closed tile's chat is still on a desktop, or gone", removed)
		}
	}
}

func TestARoutineRunWhoseAgentCannotStartReadsWhy(t *testing.T) {
	r := newRoutineWorld(t)
	rent := r.hourly("Rent check", "Check the rent.")
	if err := os.Rename(r.bot.Folder, r.bot.Folder+"-moved"); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(r.bot.Folder, nil, 0o600); err != nil {
		t.Fatal(err)
	}
	_ = r.cli.RunCommand("routine run", "", command.RoutineRunArgs{Bot: "Ledger", Routine: "Rent check"}, &protocol.RoutineRun{})
	if failed := r.awaitRun(rent.ID, "failed", func(run protocol.RoutineRun) bool { return run.State == "failed" }); protocol.Deref(failed.Outcome) != "failed" || !strings.Contains(protocol.Deref(failed.Line), "Not a directory") {
		t.Errorf("the run whose agent could not start reads %+v, want failed with the reason", failed)
	} else {
		r.awaitWaiting("after the agent could not start", "")
		line := "Rent check · " + r.dueClock(failed) + " · did not start: " + protocol.Deref(failed.Line)
		if card := r.requireRunCards("after the agent could not start", line)[0]; !card.NotStarted || card.Session != nil {
			t.Errorf("the card's subject is %+v, want a run that did not start and opens no session", card)
		}
	}
	r.requireNotes()
}

func TestAStoppedRoutineRunKeepsItsOpenRunWhenTheAgentCannotStartForLaterWords(t *testing.T) {
	r := newRoutineWorld(t)
	rent := r.hourly("Rent check", "Check the rent.")
	r.run("Rent check")
	r.HeadlessTask()
	chat := r.chatOf(rent.ID)
	r.stop(chat)
	r.awaitOutcome(rent.ID, "interrupted")
	r.stack.KillHarnessHosts()
	if err := os.Rename(r.bot.Folder, r.bot.Folder+"-moved"); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(r.bot.Folder, nil, 0o600); err != nil {
		t.Fatal(err)
	}
	r.say(chat, "carry on")
	failed := r.awaitOutcome(rent.ID, "failed")
	line := "Rent check · " + r.dueClock(failed) + " · " + protocol.Deref(failed.Line)
	if card := r.requireRunCards("after the agent could not start for later words", line)[0]; card.NotStarted || protocol.Deref(card.Session) != string(chat) {
		t.Errorf("the card's subject is %+v, want a run that opens the routine chat %s", card, chat)
	}
}

func TestOldRoutineRunsGoAndARemovedRoutinesChatClosesWithIt(t *testing.T) {
	t.Setenv("ATTN_AUTOMATION_RETENTION_KEEP", "1")
	r := newRoutineWorld(t)
	chats := map[string]protocol.SessionID{}
	ids := map[string]int{}
	for name, runs := range map[string]int{"Kept": 3, "Removed": 1} {
		made := runBot[protocol.Routine](t, r.cli, "routine new", command.RoutineNewArgs{Bot: "Ledger", Name: name, Prompt: "Check.", Cron: "0 9 1 6 *"})
		for n := range runs {
			r.run(name)
			r.reports(made.ID, "Report "+strconv.Itoa(n))
			r.takesNote("Report " + strconv.Itoa(n))
			r.awaitOutcome(made.ID, "answered")
			r.advance(time.Minute)
		}
		ids[name], chats[name] = made.ID, r.chatOf(made.ID)
	}
	newest := r.routine("Kept").Runs[0].ID
	runBot[protocol.Routine](t, r.cli, "routine remove", command.RoutineRemoveArgs{Bot: "Ledger", Routine: "Removed"})
	r.advance(14*24*time.Hour + 2*time.Hour)
	awaitClosed(r.app, string(chats["Removed"]))
	r.advance(2 * time.Hour)
	if kept := r.routine("Kept"); len(kept.Runs) != 1 || kept.Runs[0].ID != newest || protocol.Deref(kept.Session) != chats["Kept"] {
		t.Errorf("after 14 days the routine keeps %+v, want its newest run %s and its routine chat", kept, newest)
	}
	r.refused("routine show", command.RoutineShowArgs{Routine: strconv.Itoa(ids["Removed"])}, "not_found")
}

func TestAFailedRoutineRunOwesNoTurnAndItsRoutineChatIsOnNoPhone(t *testing.T) {
	r := newRoutineWorld(t)
	setSetting(t, r.app, "phone_access_enabled", "true")
	rent := r.hourly("Rent check", "Check the rent.")
	r.run("Rent check")
	r.HeadlessTask().Fail("the network is down")
	r.awaitOutcome(rent.ID, "failed")
	chat := r.chatOf(rent.ID)
	failed := testworld.AwaitSessionFromConnect(r.App(), string(chat), func(s protocol.Session) bool { return s.State != protocol.SessionStateWorking })
	if protocol.Deref(failed.TurnOwed) || protocol.Deref(failed.Routine) != rent.ID || failed.Bot != nil {
		t.Errorf("the routine chat after a failed run is %+v, want it with its routine, no bot and no turn owed", failed)
	}
	phone := connectPhone(t, r.world, "phone", r.app.SelectedProfile())
	phone.hello(homegateway.APIVersion)
	var welcome homegateway.HomeGatewayWelcome
	phone.next("welcome", &welcome)
	if ids := homeGatewaySessionIDs(phone.sessions()); !slices.Equal(ids, []string{string(r.bot.SessionID)}) {
		t.Errorf("the phone lists %v, want only the bot chat %s", ids, r.bot.SessionID)
	}
}
