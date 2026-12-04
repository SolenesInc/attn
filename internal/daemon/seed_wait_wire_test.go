package daemon_test

import (
	"encoding/json"
	"slices"
	"strings"
	"testing"
	"testing/synctest"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/testworld"
)

const waitNote = "On approval: merge the pull request."

const deadlineBeyondEveryResumeTest = "6h"

func waitAs(t *testing.T, cli *client.Client, delegated *protocol.DelegateResult, closes bool) (*protocol.SeedWaitResult, error) {
	t.Helper()
	return cli.WithGardenProfile(protocol.Deref(delegated.ProfileID), delegated.SessionID).
		SeedWait(delegated.SeedID, client.SeedWaitOptions{Note: waitNote, In: deadlineBeyondEveryResumeTest, Stay: !closes})
}

func waitOpen(s protocol.Seed) bool { return s.Wait != nil && s.Wait.Ended == nil }

func awaitWaitEnded(t *testing.T, app *testworld.Peer, mark int, seed string) {
	t.Helper()
	testworld.AwaitSince(app, mark, protocol.EventGardenSeedsChanged, func(m protocol.GardenSeedsChangedMessage) bool {
		return slices.ContainsFunc(m.Seeds, func(s protocol.Seed) bool { return s.ID == seed && s.Wait != nil && s.Wait.Ended != nil })
	})
}

func waitingAndClosed(t *testing.T, w *world, cli *client.Client, delegated *protocol.DelegateResult, tender *fakeagent.Run) {
	t.Helper()
	set, err := waitAs(t, cli, delegated, true)
	if err != nil {
		t.Fatalf("seed wait %s: %v", delegated.SeedID, err)
	}
	endsTurnAndCloses(t, w, set, tender)
}

func endsTurnAndCloses(t *testing.T, w *world, set *protocol.SeedWaitResult, tender *fakeagent.Run) {
	t.Helper()
	if set.Close == nil {
		t.Fatalf("seed wait = %+v, want the session closing", set)
	}
	session := string(set.Close.TargetSessionID)
	if protocol.Deref(set.Close.PendingCompact) {
		app := w.App()
		tender.Reply("Waiting. <!-- attn:state=idle -->")
		awaitClosed(app, session)
	}
	if closed := showSession(t, w.Client(), session); protocol.Deref(closed.ClosedAt) == "" {
		t.Fatalf("seed wait left %s open", session)
	}
}

func stillClosed(t *testing.T, cli *client.Client, delegated *protocol.DelegateResult, what string) {
	t.Helper()
	if entry := showSession(t, cli, string(delegated.SessionID)); protocol.Deref(entry.ClosedAt) == "" {
		t.Fatalf("%s reopened the tender of %s", what, delegated.SeedID)
	}
}

func pluginTender(t *testing.T, w *world, capabilities map[string]bool) (*driverPeer, *protocol.DelegateResult) {
	t.Helper()
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "sender")
	driver := connectDriver(t, w, "snipe-plugin", "snipe", capabilities)
	awaitDriverAvailable(app, "snipe")
	delegations := make(chan *protocol.DelegateResult, 1)
	go func() { delegations <- seedResumeDelegate(t, w, scriptedAgent, "tender") }()
	run := driver.launched()
	delegated := <-delegations
	driver.mustReport("session.report_metadata", map[string]any{
		"session_id": run.SessionID, "run_id": run.RunID, "seq": 1,
		"metadata": map[string]string{"native_id": "saved-conversation"}, "resume_session_id": "saved-conversation",
	})
	return driver, delegated
}

func waitAndClose(t *testing.T, w *world, cli *client.Client, delegated *protocol.DelegateResult, opts client.SeedWaitOptions) {
	t.Helper()
	set, err := cli.WithGardenProfile(protocol.Deref(delegated.ProfileID), delegated.SessionID).SeedWait(delegated.SeedID, opts)
	if err != nil {
		t.Fatalf("seed wait %s: %v", delegated.SeedID, err)
	}
	endsTurnAndCloses(t, w, set, nil)
}

func waitEnd(t *testing.T, cli *client.Client, seed string) protocol.SeedWaitEnd {
	t.Helper()
	wait := lifeShow(t, cli, seed).Seed.Wait
	if wait == nil || wait.Ended == nil {
		t.Fatalf("the wait of %s is %+v, want it ended", seed, wait)
	}
	return *wait.Ended
}

func endedBy(t *testing.T, cli *client.Client, seed string, cause protocol.SeedWaitEndCause, woke bool) protocol.SeedWaitEnd {
	t.Helper()
	end := waitEnd(t, cli, seed)
	if end.Cause != cause || (end.Woke != nil) != woke {
		t.Fatalf("the wait of %s ended with %+v (woke %+v), want cause %s and woke anyone: %t", seed, end, end.Woke, cause, woke)
	}
	return end
}

func plantChildOf(t *testing.T, cli *client.Client, delegated *protocol.DelegateResult, title string) string {
	t.Helper()
	planted, err := cli.WithGardenProfile(protocol.Deref(delegated.ProfileID), delegated.SessionID).
		SeedPlant(delegated.SessionID, title, "", delegated.SeedID, "")
	if err != nil {
		t.Fatalf("plant %q under %s: %v", title, delegated.SeedID, err)
	}
	return planted.ID
}

func resumedForItsOwnWork(t *testing.T, w *world, driver *driverPeer, delegated *protocol.DelegateResult, by string) string {
	t.Helper()
	resumed := driver.launched()
	if resumed.Method != "driver.resume" || resumed.ResumeSessionID != "saved-conversation" {
		t.Fatalf("%s launched %+v, want the tender resuming saved-conversation", by, resumed)
	}
	if err := driver.state(resumed, 1, "waiting_input"); err != nil {
		t.Fatal(err)
	}
	synctest.Wait()
	session := string(delegated.SessionID)
	if typed := strings.Join(w.terminal(session).Submitted(), "\n"); !strings.Contains(typed, waitNote) {
		t.Fatalf("the tender resumed by %s received %q, want its wait note", by, typed)
	}
	return inboxContents(seedMail(t, w.Client(), session, delegated.SeedID))
}

var pluginTenderCapabilities = map[string]bool{"resume": true, "initial_prompt": true, "state_reporting": true}

func seedMail(t *testing.T, cli *client.Client, recipient, seed string) []protocol.AgentInboxItem {
	t.Helper()
	var mail []protocol.AgentInboxItem
	for _, item := range readInbox(t, cli, recipient, 0).Items {
		if item.Address == "seed:"+seed {
			mail = append(mail, item)
		}
	}
	return mail
}

func TestAStayWaitWhoseTenderClosesResumesItAtTheDeadlineWithTheNote(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	delegated := seedResumeDelegate(t, w, fakeagent.Codex, "api")
	session, seed := string(delegated.SessionID), delegated.SeedID
	tender := w.Launched(session)
	tender.Prompted()

	set, err := cli.WithGardenProfile(protocol.Deref(delegated.ProfileID), delegated.SessionID).
		SeedWait(seed, client.SeedWaitOptions{Note: waitNote, In: "20m", Stay: true})
	if err != nil {
		t.Fatalf("seed wait --in 20m --stay: %v", err)
	}
	if set.Close != nil || !waitOpen(set.Seed) || set.Seed.Wait.Note != waitNote || set.Seed.Wait.Wakes != protocol.SeedWaitWakesOpenSession {
		t.Fatalf("seed wait --stay = %+v, want the wait open, waking the open session, and no close", set)
	}
	closePane(app, sessionPane{session: session})
	awaitClosed(app, session)

	w.clock.Advance(19 * time.Minute)
	w.awaitJobsSettled()
	stillClosed(t, cli, delegated, "the minute before the deadline")
	w.tickSchedulesUntil("the deadline resumes the tender", func() bool { return protocol.Deref(showSession(t, cli, session).ClosedAt) == "" })
	resumed := w.Launched(session)
	if !resumed.Resumed || resumed.ConversationID != tender.ConversationID {
		t.Fatalf("the deadline ran %s %q, want it resuming conversation %s", resumed.Harness, resumed.Argv, tender.ConversationID)
	}
	if got := resumed.DeliveredPrompt(); !strings.Contains(got, waitNote) {
		t.Fatalf("the tender resumed at the deadline received %q, want its wait note", got)
	}
	mark := len(app.Log())
	if mail := seedMail(t, cli, session, seed); len(mail) != 1 || protocol.Deref(mail[0].SourceID) != "seed-wait-deadline" || !strings.Contains(mail[0].Content, waitNote) {
		t.Fatalf("the resumed tender's seed mailbox holds %+v, want the deadline carrying the note", mail)
	}
	awaitWaitEnded(t, app, mark, seed)
	endedBy(t, cli, seed, protocol.SeedWaitEndCauseDeadline, true)
}

func TestAWaitWhoseDeadlinePassedWhileTheDaemonWasDownWakesItsTenderOnceAfterTheRestart(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		id := w.Spawn(app, fakeagent.Claude, w.Path("tender"))
		tender := w.bootBubbleClaude(t, id)
		tender.reply("Ready. <!-- attn:state=waiting_input -->")
		seed := plantSeedAs(t, cli, id, "Follow the rollout")
		lifeMove(t, cli, id, seed, "tend", "", "")
		w.advance(0)

		set, err := cli.WithGardenProfile("", protocol.SessionID(id)).SeedWait(seed, client.SeedWaitOptions{Note: "Check the rollout", In: "20m", Stay: true})
		if err != nil {
			t.Fatal(err)
		}
		if !set.Changed || !waitOpen(set.Seed) || set.Seed.Wait.Note != "Check the rollout" {
			t.Fatalf("setting the wait returned %+v; want the wait on the seed", set)
		}

		w.stop()
		w.advance(30 * time.Minute)
		w.start()
		cli = w.Client()
		tender.cli = cli
		w.advance(2 * time.Minute)
		if got := tender.promptsContaining("unread items in your attn inbox"); got != 1 {
			t.Fatalf("the tender was rung %d times: %q; want once", got, tender.prompts())
		}
		items := readInbox(t, cli, id, 0).Items
		if len(items) != 1 || items[0].Address != "seed:"+seed || protocol.Deref(items[0].SourceID) != "seed-wait-deadline" ||
			!strings.Contains(items[0].Content, "Check the rollout") || !strings.Contains(items[0].Content, seed) {
			t.Fatalf("after the restart the tender's inbox holds %+v; want one deadline in the mailbox of %s", items, seed)
		}
		endedBy(t, cli, seed, protocol.SeedWaitEndCauseDeadline, true)
		w.advance(time.Hour)
		if items := readInbox(t, cli, id, 0).Items; len(items) != 0 {
			t.Fatalf("an hour after the tender read the deadline its inbox holds %q; want nothing", inboxContents(items))
		}
		if got := tender.promptsContaining("unread items in your attn inbox"); got != 1 {
			t.Fatalf("the tender was rung %d times after it read the deadline: %q; want once", got, tender.prompts())
		}
	})
}

func TestAWaitEndsEarlyOnAMessageToItsSeed(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli := w.Client()
		driver, delegated := pluginTender(t, w, pluginTenderCapabilities)
		waitingAndClosed(t, w, cli, delegated, nil)

		sendAgentMessage(t, cli, "sender", delegated.SeedID, "the pull request is approved")
		if mail := resumedForItsOwnWork(t, w, driver, delegated, "a message to its seed"); !strings.Contains(mail, "the pull request is approved") {
			t.Fatalf("the resumed tender reads %q, want the message", mail)
		}
		endedBy(t, cli, delegated.SeedID, protocol.SeedWaitEndCauseMessage, true)
	})
}

func TestAWaitEndsEarlyOnAnAnswerToAnAskAboutItsSeed(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		setSetting(t, app, "asks_enabled", "true")
		driver, delegated := pluginTender(t, w, pluginTenderCapabilities)
		asked, err := cli.AskOpen(delegated.SessionID, delegated.SeedID, cacheAsk, "", w.Path("tender"))
		if err != nil {
			t.Fatalf("ask about %s: %v", delegated.SeedID, err)
		}
		if _, err := waitAs(t, cli, delegated, false); err != nil {
			t.Fatalf("seed wait --stay: %v", err)
		}
		if _, err := cli.AgentClose(string(delegated.SessionID), delegated.SessionID, "the user told me to close"); err != nil {
			t.Fatalf("close the tender: %v", err)
		}
		synctest.Wait()
		stillClosed(t, cli, delegated, "the close")

		answerCacheAsk(t, app, asked.ID)
		resumedForItsOwnWork(t, w, driver, delegated, "the answer")
		if typed := strings.Join(w.terminal(string(delegated.SessionID)).Submitted(), "\n"); !strings.Contains(typed, "Postgres") {
			t.Fatalf("the tender woken by the answer received %q, want the answer", typed)
		}
		endedBy(t, cli, delegated.SeedID, protocol.SeedWaitEndCauseAnswer, true)
	})
}

func TestAWaitEndsEarlyWhenASeedItWaitsOnCloses(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli := w.Client()
		driver, delegated := pluginTender(t, w, pluginTenderCapabilities)
		registerSessions(t, w, cli, "verifier")
		awaited := plantSeedAs(t, cli, "verifier", "Land the schema change")
		unrelated := plantSeedAs(t, cli, "verifier", "Tune the queue")
		lifeMove(t, cli, "verifier", awaited, "tend", "", "")
		lifeMove(t, cli, "verifier", unrelated, "tend", "", "")
		waitAndClose(t, w, cli, delegated, client.SeedWaitOptions{Note: waitNote, In: deadlineBeyondEveryResumeTest, SeedCloses: []string{awaited}})
		if conditions := lifeShow(t, cli, delegated.SeedID).Seed.Wait.Conditions; len(conditions) != 1 || conditions[0].Kind != protocol.SeedWaitConditionKindSeedCloses || conditions[0].Target != awaited {
			t.Fatalf("the wait of %s has conditions %+v, want --seed-closes %s", delegated.SeedID, conditions, awaited)
		}

		lifeMove(t, cli, "verifier", unrelated, "harvest", "Tuned", "")
		synctest.Wait()
		stillClosed(t, cli, delegated, "the harvest of a seed the wait does not name")

		lifeMove(t, cli, "verifier", awaited, "harvest", "Landed", "")
		if mail := resumedForItsOwnWork(t, w, driver, delegated, "the harvest of the seed it waits on"); !strings.Contains(mail, awaited) || !strings.Contains(mail, "harvested") {
			t.Fatalf("the resumed tender reads %q, want the harvest of %s", mail, awaited)
		}
		if end := endedBy(t, cli, delegated.SeedID, protocol.SeedWaitEndCauseCondition, true); !strings.Contains(protocol.Deref(end.Detail), awaited) {
			t.Fatalf("the wait ended with %+v, want its detail naming %s", end, awaited)
		}
	})
}

func TestAWaitEndsEarlyWhenItsSeedIsUnblocked(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli := w.Client()
		driver, delegated := pluginTender(t, w, pluginTenderCapabilities)
		registerSessions(t, w, cli, "verifier")
		blocker := plantSeedAs(t, cli, "verifier", "Land the schema change first")
		if _, err := cli.SeedLink(blocker, "blocks", delegated.SeedID, false); err != nil {
			t.Fatal(err)
		}
		lifeMove(t, cli, "verifier", blocker, "tend", "", "")
		waitingAndClosed(t, w, cli, delegated, nil)

		lifeMove(t, cli, "verifier", blocker, "harvest", "Landed", "")
		if mail := resumedForItsOwnWork(t, w, driver, delegated, "its blocker's harvest"); !strings.Contains(mail, delegated.SeedID+" moved: unblocked") {
			t.Fatalf("the resumed tender reads %q, want its seed unblocked", mail)
		}
		endedBy(t, cli, delegated.SeedID, protocol.SeedWaitEndCauseNews, true)
	})
}

func TestAWaitEndsEarlyOnNewsAboutADirectChildOfItsSeed(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli := w.Client()
		driver, delegated := pluginTender(t, w, pluginTenderCapabilities)
		registerSessions(t, w, cli, "verifier")
		review := plantChildOf(t, cli, delegated, "Review the fix")
		verification := plantChildOf(t, cli, delegated, "Re-verify the fix")
		lifeMove(t, cli, "verifier", review, "tend", "", "")
		lifeMove(t, cli, "verifier", verification, "tend", "", "")
		readInbox(t, cli, string(delegated.SessionID), 0)
		waitingAndClosed(t, w, cli, delegated, nil)

		lifeMove(t, cli, "verifier", review, "harvest", "Reviewed", "")
		if mail := resumedForItsOwnWork(t, w, driver, delegated, "the harvest of a child while another stays open"); !strings.Contains(mail, review+" moved: harvested") {
			t.Fatalf("the resumed tender reads %q, want the harvest of %s", mail, review)
		}
		endedBy(t, cli, delegated.SeedID, protocol.SeedWaitEndCauseNews, true)
	})
}

func TestAGrandchildsNewsStaysUnreadUntilSomethingEndsTheWait(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli := w.Client()
		driver, delegated := pluginTender(t, w, pluginTenderCapabilities)
		registerSessions(t, w, cli, "verifier")
		seed := delegated.SeedID
		child := plantChildOf(t, cli, delegated, "Re-verify the fix")
		grandchild, err := cli.SeedPlant("verifier", "Check the second target", "", child, "")
		if err != nil {
			t.Fatal(err)
		}
		if _, err := cli.SeedPlant("verifier", "Check the third target", "", child, ""); err != nil {
			t.Fatal(err)
		}
		waitingAndClosed(t, w, cli, delegated, nil)

		lifeMove(t, cli, "verifier", grandchild.ID, "tend", "", "")
		gardenNudgeNote(t, cli, "verifier", grandchild.ID, "Holds on the first target", true)
		lifeMove(t, cli, "verifier", grandchild.ID, "harvest", "Holds", "")
		synctest.Wait()
		stillClosed(t, cli, delegated, "a grandchild's claim, note and harvest while its sibling stays open")
		if !waitOpen(lifeShow(t, cli, seed).Seed) {
			t.Fatalf("a grandchild's news ended the wait of %s", seed)
		}

		gardenNudgeNote(t, cli, "verifier", seed, "Started the re-verification", true)
		mail := resumedForItsOwnWork(t, w, driver, delegated, "a note on its own seed")
		for _, news := range []string{grandchild.ID + " moved: harvested", seed + " moved: note.added"} {
			if !strings.Contains(mail, news) {
				t.Errorf("the resumed tender reads %q, want %q", mail, news)
			}
		}
		endedBy(t, cli, seed, protocol.SeedWaitEndCauseNews, true)
	})
}

func TestAnOpenTenderEndsItsWaitByReadingAWakeButNotAGrandchildsNews(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		cli := w.Client()
		registerSessions(t, w, cli, "tender", "sender")
		seed := plantSeedAs(t, cli, "tender", "wait for the user's answer")
		gardenNudgeMove(t, cli, "tender", seed, "tend")
		child, err := cli.SeedPlant("tender", "Review the answer", "", seed, "")
		if err != nil {
			t.Fatal(err)
		}
		grandchild, err := cli.SeedPlant("sender", "Check the citation", "", child.ID, "")
		if err != nil {
			t.Fatal(err)
		}
		if _, err := cli.WithGardenProfile("", protocol.SessionID("tender")).SeedWait(seed, client.SeedWaitOptions{Note: waitNote, In: deadlineBeyondEveryResumeTest, Stay: true}); err != nil {
			t.Fatal(err)
		}
		gardenNudgeNote(t, cli, "sender", grandchild.ID, "Cited twice", true)
		w.advance(0)
		if read := inboxContents(readInbox(t, cli, "tender", 0).Items); !strings.Contains(read, grandchild.ID+" moved: note.added") {
			t.Fatalf("the open tender read %q, want the note on the grandchild", read)
		}
		if shown := lifeShow(t, cli, seed).Seed; !waitOpen(shown) {
			t.Fatalf("reading a grandchild's note ended the wait of %s: %+v", seed, shown.Wait)
		}
		if _, err := cli.AgentMsg(seed, "sender", "The answer you waited for"); err != nil {
			t.Fatal(err)
		}
		w.advance(0)
		if read := inboxContents(readInbox(t, cli, "tender", 0).Items); !strings.Contains(read, "The answer you waited for") {
			t.Fatalf("the open tender read %q, want the message to its seed", read)
		}
		endedBy(t, cli, seed, protocol.SeedWaitEndCauseMessage, true)
	})
}

func TestShowingTheSeedThatWokeATenderEndsItsWait(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli := w.Client()
		driver, delegated := pluginTender(t, w, pluginTenderCapabilities)
		registerSessions(t, w, cli, "verifier")
		blocker := plantSeedAs(t, cli, "verifier", "Land the schema change first")
		if _, err := cli.SeedLink(blocker, "blocks", delegated.SeedID, false); err != nil {
			t.Fatal(err)
		}
		lifeMove(t, cli, "verifier", blocker, "tend", "", "")
		waitingAndClosed(t, w, cli, delegated, nil)

		lifeMove(t, cli, "verifier", blocker, "harvest", "Landed", "")
		resumed := driver.launched()
		if err := driver.state(resumed, 1, "waiting_input"); err != nil {
			t.Fatal(err)
		}
		synctest.Wait()
		if _, err := cli.SeedShow(delegated.SessionID, delegated.SeedID); err != nil {
			t.Fatal(err)
		}
		endedBy(t, cli, delegated.SeedID, protocol.SeedWaitEndCauseNews, true)
	})
}

func TestClearingAWaitEndsItWithoutAWake(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli := w.Client()
		driver, delegated := pluginTender(t, w, pluginTenderCapabilities)
		asTender := cli.WithGardenProfile(protocol.Deref(delegated.ProfileID), delegated.SessionID)
		if _, err := asTender.SeedWait(delegated.SeedID, client.SeedWaitOptions{Note: waitNote, In: "20m", Stay: true}); err != nil {
			t.Fatalf("seed wait --stay: %v", err)
		}
		cleared, err := asTender.SeedWait(delegated.SeedID, client.SeedWaitOptions{Clear: true})
		if err != nil {
			t.Fatalf("seed wait --clear: %v", err)
		}
		if !cleared.Changed || cleared.Close != nil || cleared.Seed.Wait == nil || cleared.Seed.Wait.Ended == nil ||
			cleared.Seed.Wait.Ended.Cause != protocol.SeedWaitEndCauseCanceled || cleared.Seed.Wait.Ended.Woke != nil {
			t.Fatalf("seed wait --clear = %+v, want the wait ended as canceled, waking nobody, and no close", cleared)
		}
		if _, err := cli.AgentClose(string(delegated.SessionID), delegated.SessionID, "the user told me to close"); err != nil {
			t.Fatalf("close the tender: %v", err)
		}
		synctest.Wait()

		w.advance(30 * time.Minute)
		select {
		case launch := <-driver.launches:
			t.Fatalf("the canceled wait's old deadline launched %+v", launch)
		default:
		}
		stillClosed(t, cli, delegated, "the old deadline of a canceled wait")
		endedBy(t, cli, delegated.SeedID, protocol.SeedWaitEndCauseCanceled, false)

		w.advance(25 * time.Hour)
		endedBy(t, cli, delegated.SeedID, protocol.SeedWaitEndCauseCanceled, false)
	})
}

func TestHarvestingAWaitingSeedEndsItsWaitWithoutAWake(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		cli := w.Client()
		registerSessions(t, w, cli, "tender")
		seed := plantSeedAs(t, cli, "tender", "Follow the rollout")
		lifeMove(t, cli, "tender", seed, "tend", "", "")
		w.advance(0)
		if _, err := cli.WithGardenProfile("", "tender").SeedWait(seed, client.SeedWaitOptions{Note: "Check the rollout", In: "20m", Stay: true}); err != nil {
			t.Fatal(err)
		}

		harvested := lifeMove(t, cli, "tender", seed, "harvest", "Rolled out.", "")
		if waitOpen(harvested) {
			t.Fatalf("the harvested seed still waits: %+v", harvested.Wait)
		}
		endedBy(t, cli, seed, protocol.SeedWaitEndCauseSeedClosed, false)
		w.advance(time.Hour)
		lifeMove(t, cli, "tender", seed, "replant", "", "")
		lifeMove(t, cli, "tender", seed, "tend", "", "")
		w.advance(time.Hour)
		if items := seedMail(t, cli, "tender", seed); len(items) != 0 {
			t.Fatalf("after the harvest, replanted and tended again, the seed mailbox holds %q; want nothing", inboxContents(items))
		}
	})
}

func TestAWaitOnASeedNobodyTendsIsRefused(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		cli := w.Client()
		registerSessions(t, w, cli, "sender")
		seed := plantSeedAs(t, cli, "sender", "Pick the cache store")
		_, err := cli.WithGardenProfile("", "sender").SeedWait(seed, client.SeedWaitOptions{Note: waitNote, In: "20m", Stay: true})
		if err == nil || !strings.Contains(err.Error(), "nobody tends "+seed) {
			t.Fatalf("a wait on a seed nobody tends = %v, want a refusal saying nobody tends it", err)
		}
		if wait := lifeShow(t, cli, seed).Seed.Wait; wait != nil {
			t.Fatalf("the refused wait left %+v on %s", wait, seed)
		}
	})
}

func TestUnderTenderResumeOffADeadlineLeavesTheClosedTenderClosedAndItsWakeUnread(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		driver, delegated := pluginTender(t, w, pluginTenderCapabilities)
		waitAndClose(t, w, cli, delegated, client.SeedWaitOptions{Note: waitNote, In: "20m"})

		setSetting(t, app, "garden.tender_resume", "off")
		w.advance(30 * time.Minute)
		select {
		case launch := <-driver.launches:
			t.Fatalf("the deadline under garden.tender_resume=off launched %+v", launch)
		default:
		}
		stillClosed(t, cli, delegated, "the deadline under garden.tender_resume=off")
		if sent := sendAgentMessage(t, cli, "sender", delegated.SeedID, "a peer message"); !strings.Contains(sent.Detail, "garden.tender_resume=off") {
			t.Fatalf("a peer message under off = %+v, want it queued naming the setting", sent)
		}
		stillClosed(t, cli, delegated, "a peer message under garden.tender_resume=off")
		if !waitOpen(lifeShow(t, cli, delegated.SeedID).Seed) {
			t.Fatalf("the unread wake ended the wait of %s", delegated.SeedID)
		}

		setSetting(t, app, "garden.tender_resume", "on")
		sendAgentMessage(t, cli, "sender", delegated.SeedID, "a peer message under on")
		mail := resumedForItsOwnWork(t, w, driver, delegated, "a peer message under on")
		for _, want := range []string{"reached its deadline", "a peer message"} {
			if !strings.Contains(mail, want) {
				t.Errorf("the resumed tender reads %q, want %q", mail, want)
			}
		}
		waitEnd(t, cli, delegated.SeedID)
	})
}

func TestAWaitEndsWhenItsSeedMovesAndOutlivesAnOlderBuildRewritingTheSeed(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	cli := w.Client()
	registerSessions(t, w, cli, "sender")
	waiting := func(dir string) *protocol.DelegateResult {
		delegated := seedResumeDelegate(t, w, fakeagent.Codex, dir)
		w.Launched(string(delegated.SessionID)).Prompted()
		if _, err := waitAs(t, cli, delegated, false); err != nil {
			t.Fatalf("seed wait %s: %v", delegated.SeedID, err)
		}
		return delegated
	}
	kept := waiting("kept")
	for _, move := range []struct{ verb, reason string }{{"park", "waiting on review"}, {"harvest", "shipped"}, {"wither", ""}} {
		delegated := waiting(move.verb)
		lifeMove(t, cli, string(delegated.SessionID), delegated.SeedID, move.verb, move.reason, "")
		if wait := lifeShow(t, cli, delegated.SeedID).Seed.Wait; wait != nil && (wait.Ended == nil || wait.Ended.Cause != protocol.SeedWaitEndCauseSeedClosed) {
			t.Errorf("after %s, %s shows wait %+v, want it ended as seed_closed", move.verb, delegated.SeedID, wait)
		}
	}
	retended := waiting("retended")
	if _, err := cli.SeedTransition("sender", retended.SeedID, "tend", "", true, client.SeedTransitionOptions{}); err != nil {
		t.Fatalf("sender takes over %s: %v", retended.SeedID, err)
	}
	if end := waitEnd(t, cli, retended.SeedID); end.Cause != protocol.SeedWaitEndCauseNewTender {
		t.Errorf("after a new tender took %s its wait ended with %+v, want new_tender", retended.SeedID, end)
	}
	if _, err := cli.SeedTransition(retended.SessionID, retended.SeedID, "tend", "", true, client.SeedTransitionOptions{}); err != nil {
		t.Fatalf("the first tender takes %s back: %v", retended.SeedID, err)
	}
	if end := waitEnd(t, cli, retended.SeedID); end.Cause != protocol.SeedWaitEndCauseNewTender {
		t.Errorf("after its first tender took %s back its wait ended with %+v, want new_tender", retended.SeedID, end)
	}

	w.stop()
	older, err := store.NewWithDB(config.DBPath())
	if err != nil {
		t.Fatal(err)
	}
	schema, found, err := older.DocumentCollection(garden.Namespace, garden.CollectionSeeds)
	if err != nil || !found {
		t.Fatalf("the seeds collection = %v, %v", found, err)
	}
	doc, _, err := older.GetDocument(*schema, kept.SeedID)
	if err != nil {
		t.Fatal(err)
	}
	var body map[string]any
	if err := json.Unmarshal(doc.Body, &body); err != nil {
		t.Fatal(err)
	}
	body["title"] = "Renamed by the older build"
	rewritten, err := json.Marshal(body)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := older.PutDocument(*schema, kept.SeedID, rewritten, time.Now(), &doc.Rev); err != nil {
		t.Fatal(err)
	}
	if err := older.Close(); err != nil {
		t.Fatal(err)
	}
	w.start()

	if wait := lifeShow(t, w.Client(), kept.SeedID).Seed.Wait; !waitOpen(lifeShow(t, w.Client(), kept.SeedID).Seed) || wait.Note != waitNote {
		t.Fatalf("after an older build rewrote %s it shows wait %+v, want it still waiting with its note", kept.SeedID, wait)
	}
}

func TestADeadlineTickThatReadAWaitBeforeItsSeedWasHarvestedPostsOnlyTheReplacement(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		cli := w.Client()
		registerSessions(t, w, cli, "tender")
		seed := plantSeedAs(t, cli, "tender", "Follow the rollout")
		lifeMove(t, cli, "tender", seed, "tend", "", "")
		if _, err := cli.WithGardenProfile("", "tender").SeedWait(seed, client.SeedWaitOptions{Note: "Old wait", In: "1m", Stay: true}); err != nil {
			t.Fatal(err)
		}

		read := w.PauseAt(pausepoint.SeedWaitRead)
		w.advance(2 * time.Minute)
		read.Await()
		lifeMove(t, cli, "tender", seed, "harvest", "Rolled out.", "")
		replantAndWaitAgain(t, cli, "tender", seed)
		read.Release()
		expectOnlyTheReplacementFires(t, w, cli, "tender", seed)
	})
}

func TestADeadlineTickThatSawAnOlderBuildsHarvestLeavesTheReplacementOpen(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		id := w.Spawn(app, fakeagent.Claude, w.Path("tender"))
		tender := w.bootBubbleClaude(t, id)
		tender.reply("Ready. <!-- attn:state=waiting_input -->")
		seed := plantSeedAs(t, cli, id, "Follow the rollout")
		lifeMove(t, cli, id, seed, "tend", "", "")
		if _, err := cli.WithGardenProfile("", protocol.SessionID(id)).SeedWait(seed, client.SeedWaitOptions{Note: "Old wait", In: "1m", Stay: true}); err != nil {
			t.Fatal(err)
		}
		w.advance(0)

		rewriteSeedsAsOlderBuild(t, w, map[string]string{seed: garden.StatusHarvested})
		w.start()
		cli = w.Client()
		tender.cli = cli
		if wait := lifeShow(t, cli, seed).Seed.Wait; wait != nil {
			t.Fatalf("the seed the older build harvested shows wait %+v", wait)
		}

		read := w.PauseAt(pausepoint.SeedWaitRead)
		w.advance(2 * time.Minute)
		read.Await()
		replantAndWaitAgain(t, cli, id, seed)
		read.Release()
		expectOnlyTheReplacementFires(t, w, cli, id, seed)
	})
}

func replantAndWaitAgain(t *testing.T, cli *client.Client, tender, seed string) {
	t.Helper()
	lifeMove(t, cli, tender, seed, "replant", "", "")
	lifeMove(t, cli, tender, seed, "tend", "", "")
	set, err := cli.WithGardenProfile("", protocol.SessionID(tender)).SeedWait(seed, client.SeedWaitOptions{Note: "New wait", In: "30m", Stay: true})
	if err != nil {
		t.Fatal(err)
	}
	if !waitOpen(set.Seed) || set.Seed.Wait.Note != "New wait" {
		t.Fatalf("setting the replacement returned wait %+v", set.Seed.Wait)
	}
}

func expectOnlyTheReplacementFires(t *testing.T, w *world, cli *client.Client, tender, seed string) {
	t.Helper()
	synctest.Wait()
	if wait := lifeShow(t, cli, seed).Seed.Wait; !waitOpen(lifeShow(t, cli, seed).Seed) || wait.Note != "New wait" {
		t.Fatalf("after the stale tick the seed shows wait %+v; want the replacement open", wait)
	}
	if mail := seedMail(t, cli, tender, seed); len(mail) != 0 {
		t.Fatalf("before the replacement's deadline the seed mailbox holds %q; want nothing", inboxContents(mail))
	}
	w.advance(time.Hour)
	mail := seedMail(t, cli, tender, seed)
	if len(mail) != 1 || !strings.Contains(mail[0].Content, "New wait") {
		t.Fatalf("the seed mailbox holds %q; want only the replacement", inboxContents(mail))
	}
}

func rewriteSeedsAsOlderBuild(t *testing.T, w *world, statuses map[string]string) {
	t.Helper()
	w.stop()
	older, err := store.NewWithDB(config.DBPath())
	if err != nil {
		t.Fatal(err)
	}
	schema, found, err := older.DocumentCollection(garden.Namespace, garden.CollectionSeeds)
	if err != nil || !found {
		t.Fatalf("the seeds collection = %v, %v", found, err)
	}
	for seed, status := range statuses {
		doc, _, err := older.GetDocument(*schema, seed)
		if err != nil {
			t.Fatal(err)
		}
		var body map[string]any
		if err := json.Unmarshal(doc.Body, &body); err != nil {
			t.Fatal(err)
		}
		body["status"] = status
		rewritten, err := json.Marshal(body)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := older.PutDocument(*schema, seed, rewritten, time.Now(), &doc.Rev); err != nil {
			t.Fatal(err)
		}
	}
	if err := older.Close(); err != nil {
		t.Fatal(err)
	}
}

func TestAWaitEndsEarlyOnAPullRequestWatchUpdateAddressedToItsSeed(t *testing.T) {
	serveWatchedPullRequest(t, watchedPullRequestGitHub{state: "OPEN"})
	w := newWorld(t, fakeagent.Codex)
	cli := w.Client()
	registerSessions(t, w, cli, "sender")
	recordPullRequest(t, cli, "sender", watchedPullRequestURL)
	delegated := seedResumeDelegate(t, w, fakeagent.Codex, "pull-request-watch")
	first := w.Launched(string(delegated.SessionID))
	first.Prompted()
	waitingAndClosed(t, w, cli, delegated, first)

	if err := cli.WatchSessionPullRequest("sender", delegated.SeedID, watchedPullRequestURL, protocol.PullRequestWatchModeGreen, ""); err != nil {
		t.Fatalf("watch the pull request for %s: %v", delegated.SeedID, err)
	}
	w.tickSchedulesUntil("the pull request reports ready", func() bool {
		watched, err := cli.PullRequests("sender", delegated.SeedID)
		if err != nil {
			t.Fatalf("pull requests watched for %s: %v", delegated.SeedID, err)
		}
		return len(watched) == 1 && protocol.Deref(watched[0].ReadinessState) == "ready"
	})
	resumed := w.Launched(string(delegated.SessionID))
	if !resumed.Resumed || resumed.ConversationID != first.ConversationID {
		t.Fatalf("the pull request update ran %s %q, want it resuming conversation %s", resumed.Harness, resumed.Argv, first.ConversationID)
	}
	if got := resumed.DeliveredPrompt(); !strings.Contains(got, waitNote) {
		t.Fatalf("the tender woken by the pull request update received %q, want its note", got)
	}
	if mail := seedMail(t, cli, string(delegated.SessionID), delegated.SeedID); len(mail) != 1 || !strings.Contains(mail[0].Content, "Pull request monitor: ready") {
		t.Fatalf("the tender woken by the pull request update holds %+v, want the update", mail)
	}
	endedBy(t, cli, delegated.SeedID, protocol.SeedWaitEndCauseCondition, true)
}

func TestSeedWaitWakeNowCommandWakesTenderEarlyAndValidatesArguments(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	cli := w.Client()
	registerSessions(t, w, cli, "sender", "bystander")
	delegated := seedResumeDelegate(t, w, fakeagent.Codex, "wake-now-cli")
	first := w.Launched(string(delegated.SessionID))
	first.Prompted()
	waitingAndClosed(t, w, cli, delegated, first)

	profile := protocol.Deref(delegated.ProfileID)
	if _, err := cli.WithGardenProfile(profile, "").SeedWait(delegated.SeedID, client.SeedWaitOptions{WakeNow: true, In: "1h"}); err == nil {
		t.Fatal("seed wait --wake-now with --in succeeded; want usage refusal")
	}
	if _, err := cli.WithGardenProfile(profile, "").SeedWait(delegated.SeedID, client.SeedWaitOptions{WakeNow: true, Clear: true}); err == nil {
		t.Fatal("seed wait --wake-now with --clear succeeded; want usage refusal")
	}
	if _, err := cli.WithGardenProfile(profile, "bystander").SeedWait(delegated.SeedID, client.SeedWaitOptions{WakeNow: true}); err == nil {
		t.Fatal("seed wait --wake-now by an unrelated session succeeded; want standing refusal")
	}

	woke, err := cli.WithGardenProfile(profile, "").SeedWait(delegated.SeedID, client.SeedWaitOptions{WakeNow: true})
	if err != nil {
		t.Fatalf("seed wait --wake-now: %v", err)
	}
	if !woke.Changed {
		t.Fatalf("seed wait --wake-now returned changed=false, want true")
	}
	resumed := w.Launched(string(delegated.SessionID))
	if !resumed.Resumed || resumed.ConversationID != first.ConversationID {
		t.Fatalf("seed wait --wake-now ran %s %q, want it resuming conversation %s", resumed.Harness, resumed.Argv, first.ConversationID)
	}
	if got := resumed.DeliveredPrompt(); !strings.Contains(got, waitNote) {
		t.Fatalf("the tender woken by --wake-now received %q, want its note", got)
	}
	if mail := seedMail(t, cli, string(delegated.SessionID), delegated.SeedID); len(mail) != 1 || protocol.Deref(mail[0].SourceID) != "seed-wait-wake-now" {
		t.Fatalf("the tender woken by --wake-now holds %+v, want the wake-now notice", mail)
	}
	endedBy(t, cli, delegated.SeedID, protocol.SeedWaitEndCauseWakeNow, true)

	if _, err := cli.WithGardenProfile(profile, "").SeedWait(delegated.SeedID, client.SeedWaitOptions{WakeNow: true}); err == nil {
		t.Fatal("seed wait --wake-now on an ended wait succeeded; want wrong_state refusal")
	}
}

func TestSeedWaitEndOverWebSocketWakesOrCancelsAWaitingSeed(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "sender")
	delegated := seedResumeDelegate(t, w, fakeagent.Codex, "ws-wait-end")
	first := w.Launched(string(delegated.SessionID))
	first.Prompted()
	waitingAndClosed(t, w, cli, delegated, first)

	woke := testworld.Request(app, protocol.SeedWaitEndMessage{
		Cmd: protocol.CmdSeedWaitEnd, RequestID: "wake-1", SeedID: delegated.SeedID, Action: protocol.SeedWaitEndActionWakeNow,
	}, protocol.EventSeedWaitEndResult, func(m protocol.SeedWaitEndResultMessage) bool { return m.RequestID == "wake-1" })
	if !woke.Success {
		t.Fatalf("seed_wait_end wake_now: %+v", woke)
	}
	resumed := w.Launched(string(delegated.SessionID))
	if !resumed.Resumed || resumed.ConversationID != first.ConversationID {
		t.Fatalf("seed_wait_end wake_now ran %s %q, want it resuming conversation %s", resumed.Harness, resumed.Argv, first.ConversationID)
	}
	if mail := seedMail(t, cli, string(delegated.SessionID), delegated.SeedID); len(mail) != 1 || protocol.Deref(mail[0].SourceID) != "seed-wait-wake-now" {
		t.Fatalf("the tender woken by seed_wait_end holds %+v, want the wake-now notice", mail)
	}
	endedBy(t, cli, delegated.SeedID, protocol.SeedWaitEndCauseWakeNow, true)

	again := testworld.Request(app, protocol.SeedWaitEndMessage{
		Cmd: protocol.CmdSeedWaitEnd, RequestID: "wake-2", SeedID: delegated.SeedID, Action: protocol.SeedWaitEndActionWakeNow,
	}, protocol.EventSeedWaitEndResult, func(m protocol.SeedWaitEndResultMessage) bool { return m.RequestID == "wake-2" })
	if again.Success || !strings.Contains(protocol.Deref(again.Error), "no longer waits") {
		t.Fatalf("seed_wait_end wake_now on ended wait = %+v, want error naming no longer waits", again)
	}

	if _, err := waitAs(t, cli, delegated, false); err != nil {
		t.Fatalf("second wait: %v", err)
	}
	canceled := testworld.Request(app, protocol.SeedWaitEndMessage{
		Cmd: protocol.CmdSeedWaitEnd, RequestID: "cancel-1", SeedID: delegated.SeedID, Action: protocol.SeedWaitEndActionCancel,
	}, protocol.EventSeedWaitEndResult, func(m protocol.SeedWaitEndResultMessage) bool { return m.RequestID == "cancel-1" })
	if !canceled.Success {
		t.Fatalf("seed_wait_end cancel: %+v", canceled)
	}
	endedBy(t, cli, delegated.SeedID, protocol.SeedWaitEndCauseCanceled, false)
}

func TestADeadlineTickDoesNotClobberAPendingWakeNowNotice(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		driver, delegated := pluginTender(t, w, pluginTenderCapabilities)
		waitAndClose(t, w, cli, delegated, client.SeedWaitOptions{Note: waitNote, In: "20m"})
		setSetting(t, app, "garden.tender_resume", "off")

		seed := delegated.SeedID
		asUser := cli.WithGardenProfile(protocol.Deref(delegated.ProfileID), "")
		if woke, err := asUser.SeedWait(seed, client.SeedWaitOptions{WakeNow: true}); err != nil || !woke.Changed {
			t.Fatalf("wake-now under tender_resume=off = %+v, %v; want changed", woke, err)
		}
		stillClosed(t, cli, delegated, "wake-now under tender_resume=off")

		w.advance(30 * time.Minute)
		stillClosed(t, cli, delegated, "deadline tick after pending wake-now under off")

		setSetting(t, app, "garden.tender_resume", "on")
		sendAgentMessage(t, cli, "sender", seed, "checking in")
		mail := resumedForItsOwnWork(t, w, driver, delegated, "checking in after wake-now and deadline tick")
		if !strings.Contains(mail, "woke the wait on seed") || strings.Contains(mail, "reached its deadline") {
			t.Fatalf("resumed tender read %q, want the original wake-now notice and no deadline notice", mail)
		}
		endedBy(t, cli, seed, protocol.SeedWaitEndCauseWakeNow, true)
	})
}

func TestReplacingAWaitWhoseWakeNoticeIsUnreadLetsTheReplacementDeadlineFire(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		driver, delegated := pluginTender(t, w, pluginTenderCapabilities)
		waitAndClose(t, w, cli, delegated, client.SeedWaitOptions{Note: "First wait", In: "20m"})
		setSetting(t, app, "garden.tender_resume", "off")

		seed := delegated.SeedID
		asUser := cli.WithGardenProfile(protocol.Deref(delegated.ProfileID), "")
		if woke, err := asUser.SeedWait(seed, client.SeedWaitOptions{WakeNow: true}); err != nil || !woke.Changed {
			t.Fatalf("wake-now on first wait = %+v, %v", woke, err)
		}
		setSetting(t, app, "garden.tender_resume", "on")
		if _, err := asUser.SeedWait(seed, client.SeedWaitOptions{Note: waitNote, In: "20m"}); err != nil {
			t.Fatalf("replace wait: %v", err)
		}

		w.advance(30 * time.Minute)
		mail := resumedForItsOwnWork(t, w, driver, delegated, "replacement wait deadline")
		if !strings.Contains(mail, "reached its deadline") || !strings.Contains(mail, waitNote) || strings.Contains(mail, "woke the wait on seed") {
			t.Fatalf("resumed tender read %q, want only the replacement wait's deadline", mail)
		}
		endedBy(t, cli, seed, protocol.SeedWaitEndCauseDeadline, true)
	})
}

func TestAnUnawaitedConditionNoticeFromAnEarlierWaitDoesNotEndAReplacementWait(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		cli := w.Client()
		registerSessions(t, w, cli, "tender", "other")
		seed := plantSeedAs(t, cli, "tender", "Ship the release")
		lifeMove(t, cli, "tender", seed, "tend", "", "")
		first := plantSeedAs(t, cli, "other", "First dependency")
		second := plantSeedAs(t, cli, "other", "Second dependency")

		asTender := cli.WithGardenProfile("", "tender")
		if _, err := asTender.SeedWait(seed, client.SeedWaitOptions{Note: "After first closes", In: "1h", SeedCloses: []string{first}, Stay: true}); err != nil {
			t.Fatalf("first wait: %v", err)
		}
		lifeMove(t, cli, "other", first, "harvest", "Done.", "")
		synctest.Wait()

		if _, err := asTender.SeedWait(seed, client.SeedWaitOptions{Note: "After second closes", In: "1h", SeedCloses: []string{second}, Stay: true}); err != nil {
			t.Fatalf("replacement wait: %v", err)
		}
		mail := seedMail(t, cli, "tender", seed)
		if len(mail) != 1 || protocol.Deref(mail[0].SourceID) != first {
			t.Fatalf("seed mailbox holds %+v, want the unread notice from %s closing", mail, first)
		}
		if shown := lifeShow(t, cli, seed).Seed; !waitOpen(shown) || shown.Wait.Note != "After second closes" {
			t.Fatalf("reading %s's notice ended the replacement wait on %s: %+v", first, second, shown.Wait)
		}
	})
}
