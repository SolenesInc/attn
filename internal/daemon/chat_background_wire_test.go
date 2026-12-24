package daemon_test

import (
	"encoding/json"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/testworld"
)

func (s *chatScreen) background() []protocol.ChatBackgroundTask {
	s.t.Helper()
	raw, err := json.Marshal(s.held["state"])
	if err != nil {
		s.t.Fatal(err)
	}
	var state protocol.ChatState
	if err := json.Unmarshal(raw, &state); err != nil {
		s.t.Fatalf("the chat's state %s: %v", raw, err)
	}
	return state.Background
}

func (s *chatScreen) awaitBackground(names ...string) []protocol.ChatBackgroundTask {
	s.t.Helper()
	for {
		running := s.background()
		var shown []string
		for _, task := range running {
			shown = append(shown, protocol.Deref(task.Description))
		}
		if strings.Join(shown, "|") == strings.Join(names, "|") {
			return running
		}
		s.next()
	}
}

func restsOnBackground(app *testworld.Peer, session string, mark int) protocol.Session {
	app.T.Helper()
	ran := false
	return testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool {
		if s.State != protocol.SessionStateWorking {
			return false
		}
		ran = ran || s.StateReason == nil
		return ran && protocol.Deref(s.StateReason) == "background_parked"
	})
}

func TestAClaudeChatShowsWhatItRunsInTheBackgroundUntilItEnds(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session := claudeChatFake().idle(t, w, app)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.next()
	mark := sendToChat(t, app, session, "work", "run the tests in the background")
	w.HeadlessTask().AnswerWithCacheThenIdle("I will report when the tests end.", 1000, 5*time.Minute, "unit", "wire")
	idle := w.HeadlessTask()
	restsOnBackground(app, session, mark)
	running := screen.awaitBackground("Run unit", "Run wire")
	if first := running[0]; first.Kind != protocol.ChatBackgroundKindCommand || protocol.Deref(first.Since) != fakeagent.BackgroundStart {
		t.Fatalf("the chat shows %+v, want a command that started at %d", first, fakeagent.BackgroundStart)
	}

	w.restart()
	app = w.App()
	screen = watchChat(t, app, session, "screen-2", nil)
	screen.awaitBackground("Run unit", "Run wire")
	testworld.AwaitSessionFromConnect(app, session, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateWorking && protocol.Deref(s.StateReason) == "background_parked"
	})

	w.advance(0)
	mark = len(app.Log())
	armings := w.clock.Armings()
	idle.SetBackgroundTasks()
	screen.awaitBackground()
	w.awaitArmedSince(sessionmonitor.ResolverTimer, armings)
	w.advance(5 * time.Second)
	testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
}

func TestAClaudeChatThatEndsARunWithNoWordsStillWorksWhileItsCommandsRun(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "lead")
	session := claudeChatFake().idle(t, w, app)
	screen := watchChat(t, app, session, "screen-1", nil)
	mark := len(app.Log())
	sendAgentMessage(t, cli, "lead", session, "the build is red")
	w.HeadlessTask().AnswerWithCacheThenIdle(noWords, 1000, 5*time.Minute, "unit")
	idle := w.HeadlessTask()
	restsOnBackground(app, session, mark)
	screen.awaitBackground("Run unit")

	w.advance(0)
	mark = len(app.Log())
	armings := w.clock.Armings()
	idle.SetBackgroundTasks()
	screen.awaitBackground()
	w.awaitArmedSince(sessionmonitor.ResolverTimer, armings)
	w.advance(5 * time.Second)
	testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
}

func TestAClaudeChatThatAsksSomethingWaitsOnTheUserWhileItsCommandsRun(t *testing.T) {
	w := newTitlingWorld(t, fakeagent.Claude)
	judged := make(chan string, 1)
	w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
		switch {
		case task.Prompt == "start the server":
			task.AnswerWithCacheThenIdle("The server runs. Which page first?", 1000, 5*time.Minute, "serve")
		case task.Prompt == fakeagent.IdlePrompt:
			task.SetBackgroundTasks("serve")
		case strings.Contains(task.Prompt, "Classify how this assistant message ends"):
			judged <- task.Prompt
			task.Answer(`{"verdict":"WAITING"}`)
		default:
			task.Answer("Serve the pages")
		}
	})
	app := w.App()
	session := claudeChatFake().idle(t, w, app)
	mark := sendToChat(t, app, session, "work", "start the server")
	testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
	if prompt := <-judged; !strings.Contains(prompt, "Which page first?") || !strings.Contains(prompt, "Run serve") {
		t.Fatalf("attn judges the stop from %q, want what Claude said and the command that runs", prompt)
	}
}

func TestAClaudeChatThatCompactsWhileItsCommandsRunStillCountsAsParkedAfterwards(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session := claudeChatFake().idle(t, w, app)
	mark := sendToChat(t, app, session, "work", "start the checks")
	w.HeadlessTask().AnswerWithCacheThenIdle("The checks run.", 1000, 5*time.Minute, "unit")
	restsOnBackground(app, session, mark)

	mark = len(app.Log())
	w.HeadlessTask().StartCompacting()
	testworld.AwaitSessionSince(app, mark, session, compactingSession)
	compacted := w.HeadlessTask()
	mark = len(app.Log())
	compacted.Compacted(250_000, 15_000)
	testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateWorking && protocol.Deref(s.StateReason) == "background_parked"
	})
	w.HeadlessTask().Answer("")
}
