package daemon_test

import (
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAnOverseerAmendingAnOutpostAskSeesWhereItOpened(t *testing.T) {
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	app := pair.App
	awaitOutpostInSync(app, pair.Host)
	setSetting(t, app, "asks_enabled", "true")

	cli := home.Client()
	setCrew(t, cli, "chief", protocol.CrewSetMessage{Agent: protocol.Ptr("claude"), Model: protocol.Ptr("sonnet")})
	chief := startCrew(t, cli, "chief", "").SessionID
	folder := outpost.Path("shop")
	asker := home.Spawn(app, fakeagent.Claude, folder, func(m *protocol.SpawnSessionMessage) {
		m.Host = protocol.Ptr(pair.Host)
	})
	askerTerminal := app.Terminal(asker)
	outpost.LaunchedCarrying(askerTerminal)
	chiefTerminal := app.Terminal(string(chief))

	opened := outpost.Run(testworld.Invocation{
		Args: []string{"ask", "--json"}, Terminal: askerTerminal, Dir: folder,
		Stdin: "```sh outpost:/srv/shop\n# fixture only\n```\n",
	})
	if opened.Code != 0 {
		t.Fatalf("opening an ask from the outpost: %s", opened.Stderr)
	}
	var ask protocol.Ask
	opened.JSON(t, &ask)

	amend := func(markdown string) testworld.Result {
		return home.Run(testworld.Invocation{
			Args: []string{"ask", "amend", ask.ID, "--json"}, Terminal: chiefTerminal,
			Stdin: markdown,
		})
	}
	refused := amend("```sh\n# fixture only\n```\n")
	t.Logf("refused amendment (exit %d): %s", refused.Code, refused.Stderr)
	if refused.Code == 0 || !strings.Contains(refused.Stderr, "line 1") || !strings.Contains(refused.Stderr, "outpost (ask's machine)") {
		t.Fatalf("amending from the home = %q, want a refusal naming the outpost as the place where the ask opened", refused.Stderr)
	}

	corrected := amend("```sh home:/srv/shop\n# fixture only\n```\n")
	if corrected.Code != 0 {
		t.Fatalf("amending with an explicit machine: %s", corrected.Stderr)
	}
	var amended protocol.Ask
	corrected.JSON(t, &amended)
	requireReferences(t, "the amended ask", amended.References, []protocol.AskReference{
		{Kind: protocol.AskReferenceKindCommand, Text: "outpost:/srv/shop", Path: "/srv/shop", Host: protocol.Ptr(pair.Host), Line: 1},
		{Kind: protocol.AskReferenceKindCommand, Text: "home:/srv/shop", Path: "/srv/shop", Line: 1},
	})
}
