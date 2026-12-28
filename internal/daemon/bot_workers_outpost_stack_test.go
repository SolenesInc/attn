package daemon_test

import (
	"os"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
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

func TestAClosedWorkerOnAnOutpostComesBackThereForItsBotsMessage(t *testing.T) {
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
	first := launched()
	first.Prompted()
	first.Reply("The first table is migrated. <!-- attn:state=idle -->")
	testworld.AwaitSession(pair.App, worker, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	pair.App.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(worker)})
	awaitClosed(pair.App, worker)

	launched = outpost.NextLaunch()
	mark := len(pair.App.Log())
	if sent, err := home.Client().AgentMsg(worker, bot.SessionID, "also add an index"); err != nil || !strings.Contains(sent.Detail, "reopened session") {
		t.Fatalf("the bot's message = %+v, %v; want the worker opened again", sent, err)
	}
	again := launched()
	if !again.Resumed || again.ConversationID != first.ConversationID {
		t.Errorf("the worker runs conversation %q (resumed %v), want %q", again.ConversationID, again.Resumed, first.ConversationID)
	}
	again.Prompted()
	testworld.AwaitSessionSince(pair.App, mark, worker, func(s protocol.Session) bool {
		return protocol.Deref(s.Hidden) && protocol.Deref(s.WorkerOf) == bot.ID && s.State == protocol.SessionStateWorking
	})
}
