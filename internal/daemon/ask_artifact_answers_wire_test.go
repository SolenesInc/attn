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

// storesAsked is a world whose agent published three versions of the artifact stores and is at its prompt, ready to ask.
type storesAsked struct {
	w      *world
	app    *testworld.Peer
	asker  string
	agent  *fakeagent.Run
	stores string
}

func askingAboutStores(t *testing.T) storesAsked {
	t.Helper()
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	setSetting(t, app, "asks_enabled", "true")
	setSetting(t, app, "phone_access_enabled", "true")
	if err := os.MkdirAll(w.Path("shop"), 0o700); err != nil {
		t.Fatal(err)
	}
	asker := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	agent := w.Launched(asker)
	awaitClaudeAtItsPrompt(app, asker)
	a := artifactWorld{t: t, w: w}
	var stores string
	for _, page := range []string{"<!doctype html><p>Two stores</p>", "<!doctype html><p>Two stores, closer</p>", "<!doctype html><p>Two stores, closest</p>"} {
		published, err := a.publish(asker, "stores.html", page, nil)
		if err != nil {
			t.Fatal(err)
		}
		stores = published.Artifact.ID
	}
	return storesAsked{w: w, app: app, asker: asker, agent: agent, stores: stores}
}

func (s storesAsked) ask(t *testing.T) string {
	t.Helper()
	opened, err := s.w.Client().AskOpen(protocol.SessionID(s.asker), "", cacheAsk, "", s.w.Path("shop"))
	if err != nil {
		t.Fatal(err)
	}
	return opened.ID
}

func (s storesAsked) answerFromApp(t *testing.T, askID string, answer protocol.AskAnswer, seen []protocol.AskAnswerArtifact) {
	t.Helper()
	requestID := uuid.NewString()
	answered := testworld.Request(s.app, protocol.AskAnswerMessage{
		Cmd: protocol.CmdAskAnswer, RequestID: requestID, AskID: askID,
		Answers: []protocol.AskAnswer{answer}, ArtifactsSeen: seen,
	}, protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool { return r.RequestID == requestID })
	if !answered.Success {
		t.Fatalf("answering from the app failed: %s", protocol.Deref(answered.Error))
	}
}

func (s storesAsked) agentTakesTheAnswer() {
	s.agent.Reply("Noted. <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(s.app, s.asker, func(session protocol.Session) bool {
		return session.State == protocol.SessionStateWaitingInput
	})
}

const artifactsSeenLead = "The user opened these artifacts of this ask in the app they answered from, each at the version it showed when they sent:"

func TestAnAnswerTellsTheAgentWhichVersionOfEachArtifactTheUserHadOpen(t *testing.T) {
	inProcess(t, needsPhoneStream)
	s := askingAboutStores(t)
	onVersionTwo := artifactsSeenLead + "\n\n- stores: version 2\n"

	s.answerFromApp(t, s.ask(t), protocol.AskAnswer{Key: "q1", Picked: []string{"Postgres"}}, []protocol.AskAnswerArtifact{{ArtifactID: s.stores, Version: 2}})
	if typed := s.agent.Prompted(); !strings.Contains(typed, onVersionTwo) {
		t.Fatalf("the agent was typed\n%s\nwant the app's answer to say the user had version 2 of stores open, though version 3 is published", typed)
	}
	s.agentTakesTheAnswer()

	fromPhone := s.ask(t)
	phone := connectPhone(t, s.w, "phone", s.app.SelectedProfile())
	phone.welcomed()
	result := phone.answerSeeing(fromPhone, []homegateway.HomeGatewayAskAnswer{{Key: "q1", Picked: []string{"Redis"}}}, []homegateway.HomeGatewayAskAnswerArtifact{{ArtifactID: s.stores, Version: 2}})
	if result.Error != nil {
		t.Fatalf("answering from the phone failed: %s", *result.Error)
	}
	if typed := s.agent.Prompted(); !strings.Contains(typed, "Answer: Redis") || !strings.Contains(typed, onVersionTwo) {
		t.Fatalf("the agent was typed\n%s\nwant the phone's answer to say the user had version 2 of stores open", typed)
	}
	s.agentTakesTheAnswer()

	s.answerFromApp(t, s.ask(t), protocol.AskAnswer{Key: "q1", Picked: []string{"Postgres"}}, nil)
	if typed := s.agent.Prompted(); !strings.Contains(typed, "Answer: Postgres") || strings.Contains(typed, "stores") {
		t.Fatalf("the agent was typed\n%s\nwant an answer from a user who opened no artifact to name none", typed)
	}
	s.agentTakesTheAnswer()
}

func TestAnAnswerTakenFromAnArtifactsProposalTellsTheAgentWhichArtifactVersionProposedIt(t *testing.T) {
	inProcess(t, needsPhoneStream)
	s := askingAboutStores(t)
	w, app, cli, asker, agent, stores := s.w, s.app, s.w.Client(), s.asker, s.agent, s.stores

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
