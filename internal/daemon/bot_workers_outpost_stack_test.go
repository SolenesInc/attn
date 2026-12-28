package daemon_test

import (
	"os"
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
