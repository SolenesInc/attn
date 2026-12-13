package main_test

import (
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func startSampleHarnessSession(t *testing.T) (s *testworld.Stack, app *testworld.Peer, session string, seed protocol.Seed) {
	t.Helper()
	harnessID := "author_" + strings.ReplaceAll(uuid.NewString()[:8], "-", "")
	plugin := authorsPlugin(t, harnessID, packSDK(t))
	s = testworld.NewStack(t)
	s.Start()
	app = s.App()
	if installed := s.Attn("plugin", "install", "--path", plugin); installed.Code != 0 {
		t.Fatalf("attn plugin install: %s%s", installed.Stdout, installed.Stderr)
	}
	agent := fakeagent.Harness(harnessID)
	awaitAgentAvailable(app, agent)
	seed = plant(t, s, "Round the checkout total")
	session = s.Spawn(app, agent, s.Path("shop"))
	app.AwaitScreen(session, "sample harness started conversation")
	return s, app, session, seed
}

func TestTheSampleHarnessCallsAttnsToolsAsItsSessionEvenAfterATypo(t *testing.T) {
	t.Parallel()
	s, app, session, seed := startSampleHarnessSession(t)

	app.TypeLine(session, `/tool attn_do {"script":`)
	app.AwaitScreen(session, "tool: ")
	app.TypeLine(session, `/tool attn_do {"script":"seed_note({seed:'`+seed.ID+`',text:'Rounded half up.'})"}`)
	app.AwaitScreen(session, "tool attn_do:")
	shown := showSeed(t, s, "", seed.ID)
	if len(shown.Notes) == 0 || shown.Notes[0].Body != "Rounded half up." || stackAuthorSession(shown.Notes[0]) != protocol.SessionID(session) {
		t.Fatalf("the sample harness's tool call did not note as its session %s: %+v", session, shown.Notes)
	}
}
