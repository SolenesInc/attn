package main_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/analytics"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAnOutpostAgentVentsOnceInEachOfItsTurns(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	app := pair.App
	turnOnAnalytics(t, app)
	session := home.Spawn(app, fakeagent.Claude, outpost.Path("shop"), func(m *protocol.SpawnSessionMessage) { m.Host = &pair.Host })
	agent := outpost.LaunchedCarrying(app.Terminal(session))
	vent := func(text string) testworld.Result {
		return outpost.Run(testworld.Invocation{Terminal: app.Terminal(session), Args: []string{"vent", "--about", "attn"}, Stdin: text})
	}
	mark := app.EventCount()
	for _, turn := range []string{"first", "second"} {
		app.TypeLine(session, "do the "+turn+" step")
		agent.Prompted()
		testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
		if recorded := vent("the " + turn + " step was hard"); recorded.Code != 0 {
			t.Fatalf("the %s turn's vent: %+v", turn, recorded)
		}
		if again := vent("and slow"); again.Code == 0 || !strings.Contains(again.Stderr, "1 vent per turn") {
			t.Fatalf("a second vent in the %s turn: %+v, want it refused", turn, again)
		}
		mark = app.EventCount()
		agent.Reply("Done. <!-- attn:state=idle -->")
		testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
		mark = app.EventCount()
	}
}

func TestLargeSeedEditsAndEscapedVentsCrossTheOutpostBridge(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	turnOnAnalytics(t, pair.App)
	source := home.Spawn(pair.App, fakeagent.Claude, outpost.Path("source"), func(m *protocol.SpawnSessionMessage) {
		m.Host = &pair.Host
		m.InitialPrompt = protocol.Ptr("check large requests")
	})
	agent := outpost.LaunchedCarrying(pair.App.Terminal(source))
	agent.Prompted()
	terminal := pair.App.Terminal(source)
	var seed protocol.Seed
	created := outpost.Run(testworld.Invocation{Terminal: terminal, Args: []string{"seed", "plant", "large remote body", "--json"}})
	if created.Code != 0 {
		t.Fatalf("plant from outpost: %s", created.Stderr)
	}
	created.JSON(t, &seed)
	body := strings.Repeat("body\n", 64*1024)
	exported := outpost.Run(testworld.Invocation{Terminal: terminal, Args: []string{"seed", "export", seed.ID, "--out", "-"}})
	if exported.Code != 0 {
		t.Fatalf("export from outpost: %s", exported.Stderr)
	}
	stamp, _, _ := strings.Cut(exported.Stdout, "\n")
	edited := outpost.Run(testworld.Invocation{Terminal: terminal, Args: []string{"seed", "edit", seed.ID, "-m", "-", "--json"}, Stdin: stamp + "\n" + body})
	if edited.Code != 0 {
		t.Fatalf("edit %d body bytes from outpost: %s", len(body), edited.Stderr)
	}
	var result protocol.SeedEditResult
	edited.JSON(t, &result)
	seed = result.Seed
	shown := showSeed(t, home, source, seed.ID)
	if seed.Body != body || shown.Seed.Body != body {
		t.Fatal("the forwarded edit did not reach home intact")
	}
	t.Logf("outpost seed_edit round-tripped %d body bytes to home", len(body))
	vent := strings.Repeat("<", analytics.VentTextLimit)
	recorded := outpost.Run(testworld.Invocation{Terminal: terminal, Args: []string{"vent", "--about", "attn"}, Stdin: vent})
	if recorded.Code != 0 || !ventRecorded.MatchString(recorded.Stdout) {
		t.Fatalf("vent %d escaped bytes from outpost: %+v", len(vent)*6, recorded)
	}
	updated := testworld.Await(pair.App, protocol.EventVentsUpdated, func(m protocol.VentsUpdatedMessage) bool { return len(m.Vents) == 1 })
	if updated.Vents[0].Text != vent {
		t.Fatal("the forwarded vent did not reach home intact")
	}
	t.Logf("outpost vent round-tripped %d text bytes (%d escaped bytes)", len(vent), len(vent)*6)
}
