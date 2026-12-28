package daemon_test

import (
	"os"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

type routinesWorker struct {
	*routineWorld
	routine protocol.Routine
	chat    protocol.SessionID
	session protocol.SessionID
	seed    string
	run     *fakeagent.Run
	opening string
}

// runSendsWorker has a run of the routine hand work to an agent in a terminal, which goes on with it after the run's
// turn ended.
func runSendsWorker(r *routineWorld) *routinesWorker {
	r.t.Helper()
	if err := os.MkdirAll(r.Path("worker"), 0o755); err != nil {
		r.t.Fatal(err)
	}
	w := &routinesWorker{routineWorld: r, routine: r.hourly("Rent check", "Check the rent.")}
	r.run(w.routine.Name)
	asked := r.HeadlessTask()
	w.chat = r.chatOf(w.routine.ID)
	launched := r.NextLaunch()
	sent, err := r.cli.Delegate(delegateFrom(string(w.chat), r.Path("worker"), "Read the bank statement", fakeagent.Claude))
	if err != nil {
		r.t.Fatal(err)
	}
	w.session, w.seed, w.run = sent.SessionID, sent.SeedID, launched()
	w.opening = w.run.Prompted()
	asked.Answer(noWords)
	r.awaitChatRests(w.chat)
	return w
}

func (r *routineWorld) awaitChatRests(chat protocol.SessionID) {
	r.t.Helper()
	testworld.AwaitSessionFromConnect(r.App(), string(chat), func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
}

// wakesRoutineWith is the turn that news of the worker starts in the routine's chat, once the agent has read it.
func (w *routinesWorker) wakesRoutineWith(news string) *fakeagent.HeadlessTask {
	w.t.Helper()
	woken := w.HeadlessTask()
	if read := inboxContents(readInbox(w.t, w.cli, string(w.chat), 0).Items); !strings.Contains(woken.Prompt+read, news) {
		w.t.Fatalf("the routine's chat was woken with %q and reads %q, want %q", woken.Prompt, read, news)
	}
	return woken
}

func (w *routinesWorker) requireBotHeardOnly(reports ...string) {
	w.t.Helper()
	w.settle()
	w.requireNotes(reports...)
	if mail := readInbox(w.t, w.cli, string(w.bot.SessionID), 0).Items; len(mail) != 0 {
		w.t.Fatalf("the bot's inbox holds %q, want nothing of the routine's worker", inboxContents(mail))
	}
}

func TestAWorkerThatARoutineStartsBelongsToItsBotAndHasNoTile(t *testing.T) {
	r := newRoutineWorld(t)
	w := runSendsWorker(r)
	if !strings.Contains(w.opening, "You work for Ledger") {
		t.Errorf("the worker was opened with %q, want it to say which bot it works for", w.opening)
	}
	ofBot := func(s protocol.Session) bool {
		return protocol.Deref(s.WorkerOf) == r.bot.ID && protocol.Deref(s.Hidden) && !protocol.Deref(s.TurnOwed)
	}
	testworld.AwaitSessionFromConnect(r.App(), string(w.session), ofBot)
	for _, desktop := range r.App().Initial.Desktops {
		for _, pane := range desktop.Panes {
			if pane.SessionID == w.session {
				t.Errorf("the worker has a tile on %s", desktop.ID)
			}
		}
	}
	if chat := testworld.AwaitSessionFromConnect(r.App(), string(w.chat), func(protocol.Session) bool { return true }); chat.WorkerOf != nil {
		t.Errorf("the routine's chat is a worker of %s", *chat.WorkerOf)
	}
	runBot[protocol.BotRemoveResult](t, r.cli, "bot remove", command.BotRemoveArgs{Bot: r.bot.ID})
	awaitClosed(r.app, string(w.session))
}

func TestWhatARoutinesWorkerBringsWakesTheRoutineAndReachesTheBotOnlyAsItsReport(t *testing.T) {
	harvests := func(w *routinesWorker) {
		moveDelegationSeed(w.t, w.cli, string(w.session), w.seed, "harvest", "The rent went out twice.")
		w.run.Reply("The rent went out twice. <!-- attn:state=idle -->")
	}
	for _, tc := range []struct {
		name, news, report string
		happens            func(*routinesWorker)
	}{
		{"it finishes and the routine reports it", "moved: harvested", "The rent went out twice, ask for one back.", harvests},
		{"it finishes with nothing for the user", "moved: harvested", "", harvests},
		{"it tells the user something", "I read twelve pages.", "", func(w *routinesWorker) {
			askFrom(w.t, w.cli, w.session, "", "I read twelve pages.", "", w.Path("worker"))
		}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			r := newRoutineWorld(t)
			setSetting(t, r.app, "asks_enabled", "true")
			w := runSendsWorker(r)
			tc.happens(w)
			woken := w.wakesRoutineWith(tc.news)
			if tc.report == "" {
				woken.Answer(noWords)
				w.requireBotHeardOnly()
				return
			}
			w.report(w.chat, tc.report)
			woken.Answer(noWords)
			w.takesNote(tc.report)
			w.requireBotHeardOnly(tc.report)
		})
	}
}

func TestARoutinesFinishedWorkerClosesOnceTheRoutineReadItsResult(t *testing.T) {
	startsIn2000(t)
	r := newRoutineWorld(t)
	w := runSendsWorker(r)
	moveDelegationSeed(t, r.cli, string(w.session), w.seed, "harvest", "The rent went out twice.")
	w.run.Reply("The rent went out twice. <!-- attn:state=idle -->")
	woken := r.HeadlessTask()
	r.settle()
	r.advance(attentionStopWait)
	if !slices.Contains(queriedIDs(t, r.cli, ""), string(w.session)) {
		t.Fatal("the worker closed before the routine read its result")
	}
	readInbox(t, r.cli, string(w.chat), 0)
	woken.Answer(noWords)
	r.awaitChatRests(w.chat)
	r.settle()
	r.advance(attentionStopWait)
	awaitClosed(r.app, string(w.session))
	w.requireBotHeardOnly()
}

func TestARoutineHearsOfItsWorkerThatNeverStarts(t *testing.T) {
	r := newRoutineWorld(t)
	if err := os.MkdirAll(r.Path("worker"), 0o755); err != nil {
		t.Fatal(err)
	}
	w := &routinesWorker{routineWorld: r, routine: r.hourly("Rent check", "Check the rent.")}
	r.run("Rent check")
	asked := r.HeadlessTask()
	w.chat = r.chatOf(w.routine.ID)
	launched := r.NextLaunch()
	started, err := r.cli.StartDelegation(delegateFrom(string(w.chat), r.Path("worker"), "Read the bank statement", fakeagent.Claude))
	if err != nil {
		t.Fatal(err)
	}
	launched().Exit(1)
	if failed, err := r.cli.AwaitDelegation(started, func(*protocol.DelegationOperation) {}); err != nil || failed.State != protocol.DelegationOperationStateFailed {
		t.Fatalf("the delegation of a worker that exited ended as %+v, %v; want it failed", failed, err)
	}
	asked.Answer(noWords)
	w.wakesRoutineWith("moved").Answer(noWords)
	w.requireBotHeardOnly()
}
