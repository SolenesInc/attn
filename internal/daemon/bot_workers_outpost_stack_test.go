package daemon_test

import (
	"fmt"
	"os"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAWorkerOnAnOutpostStartsWithoutATileAndOpensNoTurn(t *testing.T) {
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	awaitOutpostInSync(pair.App, pair.Host)
	bot := newBotOn(t, pair.App, home.Client(), fakeagent.Claude)
	cwd := outpost.Path("shop")
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	request := delegateFrom(string(bot.SessionID), cwd, "Migrate the first table", fakeagent.Claude)
	request.Host = protocol.Ptr(pair.Host)
	launched := outpost.NextLaunch()
	delegated, err := home.Client().Delegate(request)
	if err != nil {
		t.Fatal(err)
	}
	worker := string(delegated.SessionID)
	agent := launched()
	agent.Prompted()
	agent.Reply("Which column comes first? <!-- attn:state=waiting_input -->")
	stopped := testworld.AwaitSession(pair.App, worker, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
	if protocol.Deref(stopped.WorkerOf) != bot.ID || !protocol.Deref(stopped.Hidden) || protocol.Deref(stopped.TurnOwed) {
		t.Errorf("the worker on the outpost is %+v, want it hidden, the bot's worker, and owing no turn", stopped)
	}
}

// closableWorker is a bot's worker in a terminal that has done its first turn. The bot is at home, and the worker runs
// there or on an outpost.
type closableWorker struct {
	t            *testing.T
	home, runsOn *testworld.Stack
	app          *testworld.Peer
	bot          protocol.Bot
	worker, seed string
	first        *fakeagent.Run
}

// newClosableWorker calls arm before the daemon at home starts.
func newClosableWorker(t *testing.T, onOutpost bool, arm func(home, runsOn *testworld.Stack)) *closableWorker {
	t.Helper()
	w := &closableWorker{t: t, home: testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))}
	w.runsOn = w.home
	if onOutpost {
		w.runsOn = testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	}
	arm(w.home, w.runsOn)
	var host *string
	if onOutpost {
		pair := testworld.PrepareOutpostPair(t, w.home, w.runsOn)
		pair.Start()
		awaitOutpostInSync(pair.App, pair.Host)
		w.app, host = pair.App, protocol.Ptr(pair.Host)
	} else {
		w.home.Start()
		w.app = w.home.App()
	}
	w.home.AnswerHeadlessTasks(answersAtOnce)
	w.bot = newBotOn(t, w.app, w.home.Client(), fakeagent.Claude)
	cwd := w.runsOn.Path("shop")
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	request := delegateFrom(string(w.bot.SessionID), cwd, "Migrate the first table", fakeagent.Claude)
	request.Host = host
	launched := w.runsOn.NextLaunch()
	delegated, err := w.home.Client().Delegate(request)
	if err != nil {
		t.Fatal(err)
	}
	w.worker, w.seed = string(delegated.SessionID), delegated.SeedID
	w.first = launched()
	w.first.Prompted()
	w.first.Reply("The first table is migrated. <!-- attn:state=idle -->")
	testworld.AwaitSession(w.app, w.worker, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	return w
}

func (w *closableWorker) closes() {
	w.app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(w.worker)})
}

func (w *closableWorker) writes(target, words string) <-chan *protocol.AgentMsgResult {
	answered := make(chan *protocol.AgentMsgResult, 1)
	go func() {
		sent, err := w.home.Client().AgentMsg(target, w.bot.SessionID, words)
		if err != nil {
			w.t.Error(err)
			sent = &protocol.AgentMsgResult{}
		}
		answered <- sent
	}()
	return answered
}

// takes checks that the program is the worker in its old conversation, and that it reads those words and nothing twice.
func (w *closableWorker) takes(again *fakeagent.Run, words string) {
	w.t.Helper()
	if !again.Resumed || again.ConversationID != w.first.ConversationID {
		w.t.Errorf("the worker runs conversation %q (resumed %v), want %q", again.ConversationID, again.Resumed, w.first.ConversationID)
	}
	again.DeliveredPrompt()
	if heard := inboxContents(readInbox(w.t, w.home.Client(), w.worker, 0).Items); heard != words {
		w.t.Errorf("the worker reads %q, want %q", heard, words)
	}
}

func TestAMessageToAWorkerThatIsClosingReachesTheProgramThatComesAfter(t *testing.T) {
	for _, tc := range []struct {
		name          string
		outpost, seed bool
	}{{name: "worker at home"}, {name: "seed at home", seed: true}, {name: "worker on an outpost", outpost: true}} {
		t.Run(tc.name, func(t *testing.T) {
			var closing *testworld.Pause
			var awaited <-chan struct{}
			w := newClosableWorker(t, tc.outpost, func(home, _ *testworld.Stack) {
				closing, awaited = home.PauseAt(pausepoint.SessionTeardownPrepared), home.PassesOf(pausepoint.SessionCloseAwaited)
			})
			target := w.worker
			if tc.seed {
				target = w.seed
			}
			w.closes()
			closing.Await()
			launched, boot := w.runsOn.NextLaunch(), w.runsOn.HoldNextBoot()
			answered := w.writes(target, "also add an index")
			<-awaited
			closing.Release()
			if sent := <-answered; !strings.Contains(sent.Detail, "reopened session") {
				t.Errorf("the message to the closing worker = %+v, want the worker opened again", sent)
			}
			boot.Await()
			boot.Release()
			w.takes(launched(), "also add an index")
		})
	}
}

func TestAMessageThatFindsItsWorkerBackAndRunningSaysThatItTookIt(t *testing.T) {
	for _, onOutpost := range []bool{false, true} {
		t.Run(fmt.Sprintf("outpost %v", onOutpost), func(t *testing.T) {
			var saved *testworld.Pause
			w := newClosableWorker(t, onOutpost, func(home, _ *testworld.Stack) { saved = home.PauseAt(pausepoint.PeerMessageSaved) })
			w.closes()
			awaitClosed(w.app, w.worker)
			answered := w.writes(w.worker, "also add an index")
			saved.Await()
			launched := w.runsOn.NextLaunch()
			<-w.writes(w.worker, "and a second one")
			w.takes(launched(), "also add an index and a second one")
			saved.Release()
			if sent := <-answered; sent.Status != protocol.AgentMsgStatusNotified {
				t.Errorf("the message that its worker took meanwhile = %+v, want it notified", sent)
			}
		})
	}
}

func TestAChatWorkerOnAnOutpostComesBackThereWithItsRows(t *testing.T) {
	home, outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude)), testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	home.AnswerHeadlessTasks(answersAtOnce)
	outpost.AnswerHeadlessTasks(answersAtOnce)
	awaitOutpostInSync(pair.App, pair.Host)
	app, cli := pair.App, home.Client()
	bot := newBotOn(t, app, cli, fakeagent.Claude)
	cwd := outpost.Path("shop")
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	request := delegateFrom(string(bot.SessionID), cwd, "Migrate the first table", fakeagent.Claude)
	request.Host, request.Kind = protocol.Ptr(pair.Host), protocol.Ptr(protocol.SessionKindChat)
	delegated, err := cli.Delegate(request)
	if err != nil {
		t.Fatal(err)
	}
	worker := string(delegated.SessionID)
	answers := func(screen string, after int64) int64 {
		shown := watchChat(t, app, worker, screen, nil)
		answer := shown.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Entry > after })
		shown.awaitState(statusIs(protocol.ChatStatusIdle))
		return answer.Entry
	}
	rows := func() []string {
		return rowTexts(readChatRows(t, app, protocol.ChatRowsMessage{SessionID: delegated.SessionID}).Rows)
	}
	first := answers("before", 0)
	before := rows()
	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: delegated.SessionID})
	awaitClosed(app, worker)

	if sent, err := cli.AgentMsg(worker, bot.SessionID, "also add an index"); err != nil || sent.Status == protocol.AgentMsgStatusRefused {
		t.Fatalf("the bot's message = %+v, %v; want it taken", sent, err)
	}
	answers("after", first)
	if after := rows(); len(after) <= len(before) || !slices.Equal(after[:len(before)], before) {
		t.Errorf("the worker came back with the rows %q, want %q and what it did since", after, before)
	}
	if heard := inboxContents(readInbox(t, cli, worker, 0).Items); heard != "also add an index" {
		t.Errorf("the worker reads %q, want the bot's message", heard)
	}
}

func TestACloseThatLosesItsOutpostLeavesTheMessageToTheWorkerThatStillRunsThere(t *testing.T) {
	var draining *testworld.Pause
	var awaited <-chan struct{}
	w := newClosableWorker(t, true, func(home, runsOn *testworld.Stack) {
		draining, awaited = runsOn.PauseAt(pausepoint.AgentCloseDrained), home.PassesOf(pausepoint.SessionCloseAwaited)
	})
	w.closes()
	draining.Await()
	answered := w.writes(w.worker, "also add an index")
	<-awaited
	w.runsOn.Kill()
	if sent := <-answered; !strings.Contains(sent.Detail, "which is unreachable; it rings when") {
		t.Errorf("the message to the worker whose outpost is gone = %+v, want it to wait for the outpost", sent)
	}
	w.home.AwaitArmed(bridge.RetryTimer)
	w.runsOn.Start()
	w.home.FirePending(bridge.RetryTimer)
	w.first.DeliveredPrompt()
	if heard := inboxContents(readInbox(t, w.home.Client(), w.worker, 0).Items); heard != "also add an index" {
		t.Errorf("the worker that still runs reads %q, want the message once", heard)
	}
}

func TestAMessageAfterARestartThatCutTheCloseOpensTheWorkerAgain(t *testing.T) {
	var closing *testworld.Pause
	w := newClosableWorker(t, false, func(home, _ *testworld.Stack) { closing = home.PauseAt(pausepoint.SessionTeardownPrepared) })
	w.closes()
	closing.Await()
	w.home.Kill()
	launched := w.home.NextLaunch()
	w.home.Start()
	<-w.writes(w.worker, "also add an index")
	w.takes(launched(), "also add an index")
}

func TestAMessageThatTheUsersCloseOvertakesIsNotCalledTaken(t *testing.T) {
	for _, tc := range []struct {
		name     string
		overtake func(w *closableWorker)
	}{
		{"before the worker is rung", func(*closableWorker) {}},
		{"after the worker is rung and before it reads", func(w *closableWorker) {
			w.first.Input("carry on")
			w.first.Prompted()
			w.first.Reply("I carry on. <!-- attn:state=idle -->")
			w.first.DeliveredPrompt()
		}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			var saved, closing *testworld.Pause
			var awaited <-chan struct{}
			w := newClosableWorker(t, false, func(home, _ *testworld.Stack) {
				saved, closing = home.PauseAt(pausepoint.PeerMessageSaved), home.PauseAt(pausepoint.SessionTeardownPrepared)
				awaited = home.PassesOf(pausepoint.SessionCloseAwaited)
			})
			answered := w.writes(w.worker, "also add an index")
			saved.Await()
			tc.overtake(w)
			w.closes()
			closing.Await()
			saved.Release()
			<-awaited
			closing.Release()
			if sent := <-answered; sent.Status != protocol.AgentMsgStatusQueued || !strings.Contains(sent.Detail, "recipient is gone") {
				t.Errorf("the message that the user's close overtook = %+v, want it waiting for the worker to return", sent)
			}
		})
	}
}

func TestAClosedWorkerOnAnOutpostComesBackThereForItsBotsMessage(t *testing.T) {
	w := newClosableWorker(t, true, func(_, _ *testworld.Stack) {})
	w.closes()
	awaitClosed(w.app, w.worker)

	launched := w.runsOn.NextLaunch()
	mark := len(w.app.Log())
	if sent := <-w.writes(w.worker, "also add an index"); sent.Status == protocol.AgentMsgStatusRefused {
		t.Fatalf("the bot's message = %+v, want it taken", sent)
	}
	w.takes(launched(), "also add an index")
	testworld.AwaitSessionSince(w.app, mark, w.worker, func(s protocol.Session) bool {
		return protocol.Deref(s.Hidden) && protocol.Deref(s.WorkerOf) == w.bot.ID && s.State == protocol.SessionStateWorking
	})
}
