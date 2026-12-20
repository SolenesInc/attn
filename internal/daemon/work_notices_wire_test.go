package daemon_test

import (
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/claudemod"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func closedWhileWaiting(t *testing.T, w *world, cli *client.Client, delegated *protocol.DelegateResult) {
	t.Helper()
	if _, err := waitAs(t, cli, delegated, false); err != nil {
		t.Fatalf("seed wait --stay: %v", err)
	}
	if _, err := cli.AgentClose(string(delegated.SessionID), delegated.SessionID, "the user told me to close"); err != nil {
		t.Fatalf("close the tender: %v", err)
	}
	w.settle()
	stillClosed(t, cli, delegated, "the close")
}

func wokenWithDetail(t *testing.T, cli *client.Client, seed string, cause protocol.SeedWaitEndCause, detail string) {
	t.Helper()
	if end := endedBy(t, cli, seed, cause, true); protocol.Deref(end.Detail) != detail {
		t.Fatalf("the wait of %s ended with the detail %q, want %q", seed, protocol.Deref(end.Detail), detail)
	}
}

func TestAWaitEndsWhenAnotherAgentWithdrawsAnAskOfItsTender(t *testing.T) {
	inProcess(t, needsSteppedClock)
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		setSetting(t, app, "asks_enabled", "true")
		_, delegated := pluginTender(t, w, pluginTenderCapabilities)
		registerSessions(t, w, cli, "verifier")
		cache := plantSeedAs(t, cli, "verifier", "Pick the cache store")
		lifeMove(t, cli, string(delegated.SessionID), cache, "tend", "", "")
		asked, err := cli.AskOpen(delegated.SessionID, cache, cacheAsk, "", w.Path("tender"))
		if err != nil {
			t.Fatalf("ask about %s: %v", cache, err)
		}
		if _, err := waitAs(t, cli, delegated, false); err != nil {
			t.Fatalf("seed wait --stay: %v", err)
		}
		if _, err := cli.AgentClose(string(delegated.SessionID), delegated.SessionID, "the user told me to close"); err == nil || !strings.Contains(err.Error(), asked.ID) {
			t.Fatalf("closing the tender with its ask about %s open answered %v, want it refused naming %s", cache, err, asked.ID)
		}

		if _, err := cli.SeedTransition("verifier", cache, "wither", "Postgres is already deployed", true, client.SeedTransitionOptions{}); err != nil {
			t.Fatalf("wither %s: %v", cache, err)
		}
		if mail := inboxContents(seedMail(t, cli, string(delegated.SessionID), delegated.SeedID)); !strings.Contains(mail, "withdrew your ask "+asked.ID) {
			t.Fatalf("the tender's seed mail reads %q, want its ask %s withdrawn", mail, asked.ID)
		}
		wokenWithDetail(t, cli, delegated.SeedID, protocol.SeedWaitEndCauseAnswer, "ask "+asked.ID+" withdrawn")
	})
}

func TestAWaitEndsWhenTheUserSendsTheAnswersToAViewItsClosedTenderOpened(t *testing.T) {
	inProcess(t, needsSteppedClock)
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		setSetting(t, app, "views_enabled", "true")
		driver, delegated := pluginTender(t, w, pluginTenderCapabilities)
		folder := w.Path("check")
		view := filepath.Join(folder, "view.md")
		writeViewFolder(t, folder, map[string]string{"view.md": twelveClipsView, "clips.jsonl": twelveClips()})
		if _, err := cli.OpenMarkdown(view, delegated.SessionID); err != nil {
			t.Fatalf("open the view: %v", err)
		}
		opened := awaitViewTile(app, view, func(protocol.DesktopTileContentMessage) bool { return true })
		tile := viewTileOf{desktop: opened.DesktopID, tile: opened.TileID}
		closedWhileWaiting(t, w, cli, delegated)

		answerView(t, app, tile, transcribed("clip-01", "what clip 1 really said"))
		if sent := sendView(t, app, tile); !sent.Told {
			t.Fatalf("sending the view answered %+v, want its waiting tender told", sent)
		}
		responses := filepath.Join(folder, "view.responses.json")
		resumedForItsOwnWork(t, w, driver, delegated, "the view's answers")
		if typed := strings.Join(w.terminal(string(delegated.SessionID)).Submitted(), "\n"); !strings.Contains(typed, responses) {
			t.Fatalf("the resumed tender received %q, want the responses at %s", typed, responses)
		}
		wokenWithDetail(t, cli, delegated.SeedID, protocol.SeedWaitEndCauseAnswer, "the answers to "+view)
	})
}

func TestAWaitEndsWhenTheSupervisorChecksADelegateOfItsClosedTender(t *testing.T) {
	inProcess(t, needsTrace)
	w := newTitlingWorld(t, fakeagent.Claude)
	w.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
		switch {
		case strings.Contains(task.Prompt, supervisorQuestion):
			task.Answer(openDelegateAnswer)
		case strings.Contains(task.Prompt, "Classify how this assistant message ends"):
			task.Answer(`{"verdict":"DONE"}`)
		default:
			task.Answer("Migration")
		}
	})
	app, cli := w.App(), w.Client()
	setSetting(t, app, "queue_mode_enabled", "true")
	setSetting(t, app, "attention_supervisor", "true")
	registerSessions(t, w, cli, "reviewer")

	tender := seedResumeDelegate(t, w, fakeagent.Claude, "api")
	dispatcher := string(tender.SessionID)
	first := w.Launched(dispatcher)
	first.Prompted()
	w.awaitTimer(claudemod.PollHoldTimer)
	delegated, err := cli.Delegate(delegateFrom(dispatcher, w.Path("api"), "Migrate the first table", fakeagent.Claude))
	if err != nil {
		t.Fatal(err)
	}
	delegate := string(delegated.SessionID)
	agent := w.Launched(delegate)
	agent.Prompted()
	working := testworld.AwaitSession(app, delegate, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	stopped := runEnds(w, app, agent, working, "Migrated the first table.")
	if protocol.Deref(stopped.TurnOwed) {
		stopped = settleFromApp(app, stopped)
	}
	working, _ = notificationRunStarts(t, app, cli, agent, delegate, stopped, "the review is in")
	if quiet := runEnds(w, app, agent, working, "The review found one bug, so I fixed it and landed it."); protocol.Deref(quiet.TurnOwed) {
		t.Fatalf("the delegate's quiet stop opened a turn: %+v", quiet)
	}
	w.awaitTimer(daemon.AttentionStopTimer)
	seedMail(t, cli, dispatcher, tender.SeedID)
	waitingAndClosed(t, w, cli, tender, first)

	w.advance(attentionStopWait)
	relaunched := w.Launched(dispatcher)
	if !relaunched.Resumed || relaunched.ConversationID != first.ConversationID {
		t.Fatalf("the check ran %s %q, want it resuming conversation %s", relaunched.Harness, relaunched.Argv, first.ConversationID)
	}
	if got := relaunched.Prompted(); !strings.Contains(got, waitNote) {
		t.Fatalf("the dispatcher woken by the check took %q, want its wait note", got)
	}
	name := queriedSession(t, cli, delegate).Label
	if mail := inboxContents(seedMail(t, cli, dispatcher, tender.SeedID)); !strings.Contains(mail, "your delegate "+name+" (") {
		t.Fatalf("the woken dispatcher reads %q, want the supervisor's check on %s", mail, name)
	}
	wokenWithDetail(t, cli, tender.SeedID, protocol.SeedWaitEndCauseMessage, "the supervisor's check on a delegate")
}
