package daemon_test

import (
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAnAskKeepsTheMachineAndFolderItWasAskedFromAcrossARestartAndNamesThatMachineToAnOverseerAmendingIt(t *testing.T) {
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	recovered := home.PauseEvery(pausepoint.OutpostRecoveryApplied)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	recovered.Await()
	recovered.Release()
	app := pair.App
	testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return slices.ContainsFunc(m.Outposts, func(row protocol.OutpostInfo) bool {
			return row.ID == pair.Host && row.Notebook != nil && row.Notebook.State == protocol.OutpostNotebookStateInSync
		})
	})
	setSetting(t, app, "asks_enabled", "true")
	setCrew(t, home.Client(), "chief", protocol.CrewSetMessage{Agent: protocol.Ptr("claude"), Model: protocol.Ptr("sonnet")})
	chiefTerminal := app.Terminal(string(startCrew(t, home.Client(), "chief", "").SessionID))

	homeFolder, outpostFolder := home.Path("shop"), outpost.Path("far-shop")
	homeAsker := home.Spawn(app, fakeagent.Claude, homeFolder)
	outpostAsker := home.Spawn(app, fakeagent.Claude, outpostFolder, func(m *protocol.SpawnSessionMessage) {
		m.Host = protocol.Ptr(pair.Host)
	})
	outpost.LaunchedCarrying(app.Terminal(outpostAsker))

	ask := func(cli interface {
		RunCommand(string, protocol.SessionID, any, any) error
	}, session, folder string) protocol.Ask {
		t.Helper()
		var opened protocol.Ask
		if err := cli.RunCommand("ask", protocol.SessionID(session), command.AskArgs{Markdown: cacheAsk, BaseDir: folder}, &opened); err != nil {
			t.Fatalf("ask from %s: %v", session, err)
		}
		return opened
	}
	fromHome := ask(home.Client(), homeAsker, homeFolder)
	fromOutpost := ask(outpost.Client(), outpostAsker, outpostFolder)

	type place struct{ host, cwd string }
	want := map[string]place{fromHome.ID: {"", homeFolder}, fromOutpost.ID: {pair.Host, outpostFolder}}
	placesOf := func(asks []protocol.Ask) map[string]place {
		places := map[string]place{}
		for _, a := range asks {
			places[a.ID] = place{protocol.Deref(a.Host), protocol.Deref(a.Cwd)}
		}
		return places
	}
	for _, opened := range []protocol.Ask{fromHome, fromOutpost} {
		if got := placesOf([]protocol.Ask{opened})[opened.ID]; got != want[opened.ID] {
			t.Errorf("ask %s opened at %+v, want %+v", opened.ID, got, want[opened.ID])
		}
	}

	amend := func(markdown string) testworld.Result {
		return home.Run(testworld.Invocation{
			Args: []string{"ask", "amend", fromOutpost.ID, "--json"}, Terminal: chiefTerminal,
			Stdin: markdown,
		})
	}
	refused := amend("```sh\n# fixture only\n```\n")
	t.Logf("refused amendment (exit %d): %s", refused.Code, refused.Stderr)
	if refused.Code == 0 || !strings.Contains(refused.Stderr, "line 1") || !strings.Contains(refused.Stderr, "outpost (ask's machine)") {
		t.Fatalf("the chief amending the outpost's ask from the home = %q, want a refusal naming the outpost as the place where the ask opened", refused.Stderr)
	}
	corrected := amend("```sh home:/srv/shop\n# fixture only\n```\n")
	if corrected.Code != 0 {
		t.Fatalf("amending with an explicit machine: %s", corrected.Stderr)
	}
	var amended protocol.Ask
	corrected.JSON(t, &amended)
	requireReferences(t, "the amended ask", amended.References, []protocol.AskReference{
		{Kind: protocol.AskReferenceKindCommand, Text: "home:/srv/shop", Path: "/srv/shop", Line: 1},
	})
	check := func(when string, shown []protocol.Ask) {
		t.Helper()
		got := placesOf(shown)
		for id, place := range want {
			if got[id] != place {
				t.Errorf("%s the app shows ask %s at %+v, want %+v", when, id, got[id], place)
			}
		}
		t.Logf("%s the app shows the asks at %+v", when, got)
	}
	check("before the restart", testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool { return len(m.Asks) == 2 }).Asks)

	home.Stop()
	home.Start()
	check("after the restart", home.App().Initial.Asks)
}
