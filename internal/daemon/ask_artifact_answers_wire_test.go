package daemon_test

import (
	"os"
	"strings"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAnAnswerTakenFromAnArtifactsProposalTellsTheAgentWhichArtifactVersionProposedIt(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "asks_enabled", "true")
	setSetting(t, app, "artifacts_enabled", "true")
	setSetting(t, app, "phone_access_enabled", "true")
	if err := os.MkdirAll(w.Path("shop"), 0o700); err != nil {
		t.Fatal(err)
	}
	asker := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	agent := w.Launched(asker)
	awaitClaudeAtItsPrompt(app, asker)
	a := artifactWorld{t: t, w: w}
	for _, page := range []string{"<!doctype html><p>Two stores</p>", "<!doctype html><p>Two stores, closer</p>"} {
		if _, err := a.publish(asker, "stores.html", page, nil); err != nil {
			t.Fatal(err)
		}
	}
	published, err := a.publish(asker, "stores.html", "<!doctype html><p>Two stores, closest</p>", nil)
	if err != nil {
		t.Fatal(err)
	}
	stores := published.Artifact.ID

	fromApp, err := cli.AskOpen(protocol.SessionID(asker), "", cacheAsk, "", w.Path("shop"))
	if err != nil {
		t.Fatal(err)
	}
	requestID := uuid.NewString()
	answered := testworld.Request(app, protocol.AskAnswerMessage{
		Cmd: protocol.CmdAskAnswer, RequestID: requestID, AskID: fromApp.ID,
		Answers: []protocol.AskAnswer{{Key: "q1", Picked: []string{"Postgres"}, Artifact: &protocol.AskAnswerArtifact{ArtifactID: stores, Version: 2}}},
	}, protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool { return r.RequestID == requestID })
	if !answered.Success {
		t.Fatalf("answering from the app failed: %s", protocol.Deref(answered.Error))
	}
	took := "## 1. Which store should keep the cache?\n\nAnswer: Postgres (the recommended choice)\n\nThe user took this answer as artifact stores (version 2) proposed it."
	if typed := agent.Prompted(); !strings.Contains(typed, took) {
		t.Fatalf("the agent was typed\n%s\nwant it to contain\n%s", typed, took)
	}
	agent.Reply("Postgres it is. <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(app, asker, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })

	fromPhone, err := cli.AskOpen(protocol.SessionID(asker), "", cacheAsk, "", w.Path("shop"))
	if err != nil {
		t.Fatal(err)
	}
	phone := connectPhone(t, w, "phone", app.SelectedProfile())
	phone.welcomed()
	result := phone.answer(fromPhone.ID, []homegateway.HomeGatewayAskAnswer{{Key: "q1", Picked: []string{"Redis"}, Artifact: &homegateway.HomeGatewayAskAnswerArtifact{ArtifactID: stores, Version: 3}}}, "")
	if result.Error != nil {
		t.Fatalf("answering from the phone failed: %s", *result.Error)
	}
	if typed := agent.Prompted(); !strings.Contains(typed, "Answer: Redis\n\nThe user took this answer as artifact stores (version 3) proposed it.") {
		t.Fatalf("the agent was typed\n%s\nwant the phone's answer naming version 3 of stores", typed)
	}
}
