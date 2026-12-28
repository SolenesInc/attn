package daemon_test

import (
	"os"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
)

const (
	skippedOnce  = "skipped: Skipped: the previous run hadn't finished"
	skippedTwice = "skipped: Skipped 2 times: the previous run hadn't finished"
	stillWorking = "delivered: "
)

// runLines are the runs of the routine as its list shows them, newest first.
func (w *routinesWorker) runLines() []string {
	w.t.Helper()
	var lines []string
	for _, run := range w.routineWorld.routine(w.routine.ID).Runs {
		lines = append(lines, run.State+": "+protocol.Deref(run.Outcome)+protocol.Deref(run.Line))
	}
	return lines
}

func (w *routinesWorker) requireLines(when string, want ...string) {
	w.t.Helper()
	if got := w.runLines(); !slices.Equal(got, want) {
		w.t.Fatalf("%s the routine lists %q, want %q", when, got, want)
	}
}

// awaitLines waits for the change that tells the app to read the routine's runs again.
func (w *routinesWorker) awaitLines(want ...string) {
	w.t.Helper()
	for !slices.Equal(w.runLines(), want) {
		awaitAutomationChanged(w.app, w.routine.ID)
	}
}

func routineWithBusyWorker(t *testing.T) *routinesWorker {
	t.Helper()
	startsIn2000(t)
	r := newRoutineWorld(t)
	setSetting(t, r.app, "attention_supervisor", "false")
	return runSendsWorker(r)
}

func (w *routinesWorker) runsAgain() *fakeagent.HeadlessTask {
	w.t.Helper()
	w.nextHour()
	asked := w.HeadlessTask()
	if !strings.HasPrefix(asked.Prompt, "Run your routine \"Rent check\"") {
		w.t.Fatalf("at its next time the routine was given %q, want its next run", asked.Prompt)
	}
	return asked
}

func TestARoutineSkipsItsTimesWhileItsWorkerWorksAndRunsAgainOnceThatIsOver(t *testing.T) {
	for name, over := range map[string]func(*routinesWorker){
		"the worker finishes": func(w *routinesWorker) {
			moveDelegationSeed(w.t, w.cli, string(w.session), w.seed, "harvest", "The rent went out twice.")
			w.wakesRoutineWith("moved: harvested").Answer(noWords)
		},
		"the worker gives up": func(w *routinesWorker) {
			moveDelegationSeed(w.t, w.cli, string(w.session), w.seed, "wither", "The bank is closed.")
			w.wakesRoutineWith("moved: withered").Answer(noWords)
		},
		"the user closes the worker": func(w *routinesWorker) {
			closeFromApp(w.app, string(w.session))
			w.wakesRoutineWith(closedByUser).Answer(noWords)
		},
	} {
		t.Run(name, func(t *testing.T) {
			w := routineWithBusyWorker(t)
			w.requireLines("while the worker works", stillWorking)
			w.nextHour()
			w.requireLines("after one time came", skippedOnce, stillWorking)
			w.nextHour()
			w.requireLines("after two times came", skippedTwice, stillWorking)
			listed := runBot[protocol.RoutineListResult](t, w.cli, "routine ls", command.RoutineLsArgs{Bot: w.bot.ID}).Routines
			if runs := listed[0].Runs; len(runs) != 1 || runs[0].State != "delivered" || runs[0].Outcome != nil {
				t.Errorf("routine ls shows the last run %+v, want the one that still works", runs)
			}
			w.refused("routine run", command.RoutineRunArgs{Bot: w.bot.ID, Routine: "Rent check"}, "working")
			w.requireLines("after a run by hand was refused", skippedTwice, stillWorking)
			over(w)
			w.awaitLines(skippedTwice, "delivered: no_reply")
			next := w.runsAgain()
			w.requireLines("with the next run", stillWorking, skippedTwice, "delivered: no_reply")
			next.Answer(noWords)
			w.awaitLines("delivered: no_reply", skippedTwice, "delivered: no_reply")
		})
	}
}

func TestARoutineWaitsForTheWorkersOfItsWorkerAndNotForOneThatWaitsForADate(t *testing.T) {
	w := routineWithBusyWorker(t)
	if err := os.MkdirAll(w.Path("deeper"), 0o755); err != nil {
		t.Fatal(err)
	}
	launched := w.NextLaunch()
	deeper, err := w.cli.Delegate(delegateFrom(string(w.session), w.Path("deeper"), "Read the second page", fakeagent.Claude))
	if err != nil {
		t.Fatal(err)
	}
	launched().Prompted()
	waitsForTheBank := func(run *fakeagent.Run) {
		t.Helper()
		if _, err := w.cli.WithGardenProfile("", w.session).SeedWait(w.seed, client.SeedWaitOptions{Note: "Read what the bank answers.", In: "72h"}); err != nil {
			t.Fatal(err)
		}
		run.Reply("I wait for the bank. <!-- attn:state=idle -->")
		awaitClosed(w.app, string(w.session))
	}
	waitsForTheBank(w.run)
	w.wakesRoutineWith("moved: tended").Answer(noWords)
	w.awaitChatRests(w.chat)
	w.nextHour()
	w.requireLines("while the worker's own worker works", skippedOnce, stillWorking)
	resumed := w.NextLaunch()
	closeFromApp(w.app, string(deeper.SessionID))
	woken := resumed()
	woken.Prompted()
	readInbox(t, w.cli, string(w.session), 0)
	waitsForTheBank(woken)
	w.awaitLines(skippedOnce, "delivered: no_reply")
	w.runsAgain().Answer(noWords)
}

func TestARunThatReportedKeepsItsReportWhenItsWorkerBringsNoNews(t *testing.T) {
	r := newRoutineWorld(t)
	w := runSendsWorker(r)
	w.say(w.chat, "What is it doing?")
	asked := w.HeadlessTask()
	w.report(w.chat, "I had the statement read.")
	asked.Answer(noWords)
	w.takesNote("I had the statement read.")
	w.requireLines("while the worker works", stillWorking)
	moveDelegationSeed(t, w.cli, string(w.session), w.seed, "harvest", "Nothing new.")
	w.wakesRoutineWith("moved: harvested").Answer(noWords)
	w.awaitLines("delivered: answeredI had the statement read.")
	w.requireBotHeardOnly("I had the statement read.")
}

func TestTheWorkerOfARoutineRemovedWeeksAgoStillReachesTheBot(t *testing.T) {
	w := routineWithBusyWorker(t)
	w.asBot("routine remove", command.RoutineRemoveArgs{Bot: w.bot.ID, Routine: "Rent check"})
	w.advance(14*24*time.Hour + 2*time.Hour)
	closing := outcomeOf(w.app, protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: w.chat, RequestID: protocol.Ptr("close-chat")}, "close-chat")
	if closing.Outcome == protocol.CommandOutcomeOk {
		t.Error("the chat of the removed routine closed under its worker")
	}
	if kept := w.routineWorld.routine(w.routine.ID); len(kept.Runs) != 1 {
		t.Errorf("the removed routine keeps the runs %+v while its worker works, want the one that started it", kept.Runs)
	}
	moveDelegationSeed(t, w.cli, string(w.session), w.seed, "harvest", "The rent went out twice.")
	woken := w.wakesRoutineWith("moved: harvested")
	w.report(w.chat, "The rent went out twice.")
	woken.Answer(noWords)
	w.takesNote("The rent went out twice.")
	w.requireBotHeardOnly("The rent went out twice.")
	closeFromApp(w.app, string(w.session))
	w.advance(2 * time.Hour)
	awaitClosed(w.app, string(w.chat))
	w.refused("routine show", command.RoutineShowArgs{Routine: strconv.Itoa(w.routine.ID)}, "not_found")
}
