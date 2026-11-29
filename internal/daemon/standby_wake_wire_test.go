package daemon_test

import (
	"strings"
	"testing"
	"testing/synctest"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/protocol"
)

var pluginTenderCapabilities = map[string]bool{"resume": true, "initial_prompt": true, "state_reporting": true}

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
	if typed := strings.Join(w.terminal(session).Submitted(), "\n"); !strings.Contains(typed, standbyNote) {
		t.Fatalf("the tender resumed by %s received %q, want its standby note", by, typed)
	}
	return inboxContents(seedMail(t, w.Client(), session, delegated.SeedID))
}

func TestATenderOnStandbyResumesWhenTheLastOpenChildOfItsSeedCloses(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli := w.Client()
		driver, delegated := pluginTenderOnStandby(t, w, pluginTenderCapabilities)
		registerSessions(t, w, cli, "verifier")
		verification := plantChildOf(t, cli, delegated, "Re-verify the fix")
		review := plantChildOf(t, cli, delegated, "Review the fix")
		lifeMove(t, cli, "verifier", verification, "tend", "", "")
		lifeMove(t, cli, "verifier", review, "tend", "", "")
		onStandbyAndClosed(t, w, cli, delegated, nil)

		lifeMove(t, cli, "verifier", review, "harvest", "Reviewed", "")
		synctest.Wait()
		stillClosed(t, cli, delegated, "the harvest of one child while another stays open")

		lifeMove(t, cli, "verifier", verification, "harvest", "Open in terminal holds on both targets", "")
		mail := resumedForItsOwnWork(t, w, driver, delegated, "the harvest of its last open child")
		for _, closed := range []string{review, verification} {
			if !strings.Contains(mail, closed+" moved: harvested") {
				t.Errorf("the resumed tender reads %q, want the harvest of %s", mail, closed)
			}
		}
	})
}

func TestATenderOnStandbyResumesWhenItsSeedIsUnblocked(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli := w.Client()
		driver, delegated := pluginTenderOnStandby(t, w, pluginTenderCapabilities)
		registerSessions(t, w, cli, "verifier")
		blocker := plantSeedAs(t, cli, "verifier", "Land the schema change first")
		if _, err := cli.SeedLink(blocker, "blocks", delegated.SeedID, false); err != nil {
			t.Fatal(err)
		}
		lifeMove(t, cli, "verifier", blocker, "tend", "", "")
		onStandbyAndClosed(t, w, cli, delegated, nil)

		lifeMove(t, cli, "verifier", blocker, "harvest", "Landed", "")
		if mail := resumedForItsOwnWork(t, w, driver, delegated, "its blocker's harvest"); !strings.Contains(mail, delegated.SeedID+" moved: unblocked") {
			t.Fatalf("the resumed tender reads %q, want its seed unblocked", mail)
		}
	})
}

func TestOtherSeedNewsWaitsInTheMailboxOfATenderOnStandby(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		driver, delegated := pluginTenderOnStandby(t, w, pluginTenderCapabilities)
		registerSessions(t, w, cli, "verifier")
		seed := delegated.SeedID
		added, err := cli.SeedCheck(protocol.SeedCheckMessage{SeedID: seed, Verb: "add", Text: protocol.Ptr("The fix holds on both targets")})
		if err != nil {
			t.Fatal(err)
		}
		child := plantChildOf(t, cli, delegated, "Re-verify the fix")
		grandchild, err := cli.SeedPlant("verifier", "Check the second target", "", child, "")
		if err != nil {
			t.Fatal(err)
		}
		onStandbyAndClosed(t, w, cli, delegated, nil)

		gardenNudgeNote(t, cli, "verifier", seed, "Started the re-verification", true)
		setSetting(t, app, "garden_v2_enabled", "true")
		mustRunSeedCmd[protocol.SeedPulseResult](t, cli, "seed pulse", "", map[string]any{"seed": seed, "text": "Re-verifying"})
		report := checkMove(seed, added.CheckID, "report", "Holds on the first target")
		report.SourceSessionID, report.Ring = protocol.Ptr(protocol.SessionID("verifier")), protocol.Ptr(true)
		checkMoveOK(t, cli, report)
		lifeMove(t, cli, "verifier", grandchild.ID, "tend", "", "")
		lifeMove(t, cli, "verifier", grandchild.ID, "harvest", "Holds", "")
		synctest.Wait()
		stillClosed(t, cli, delegated, "a note, a pulse, a check report and a grandchild's harvest")

		sendAgentMessage(t, cli, "sender", seed, "The verifier is done")
		mail := resumedForItsOwnWork(t, w, driver, delegated, "a message")
		for _, news := range []string{seed + " moved: note.added", grandchild.ID + " moved: harvested", child + " moved: note.added", "The verifier is done"} {
			if !strings.Contains(mail, news) {
				t.Errorf("the resumed tender reads %q, want %q", mail, news)
			}
		}
	})
}

func TestTheTenderResumeSettingDecidesWhetherTheTendersOwnWorkResumesIt(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		driver, delegated := pluginTenderOnStandby(t, w, pluginTenderCapabilities)
		registerSessions(t, w, cli, "verifier")
		underOff := plantChildOf(t, cli, delegated, "Re-verify the fix")
		lifeMove(t, cli, "verifier", underOff, "tend", "", "")
		onStandbyAndClosed(t, w, cli, delegated, nil)

		setSetting(t, app, "garden.tender_resume", "off")
		lifeMove(t, cli, "verifier", underOff, "harvest", "Holds", "")
		synctest.Wait()
		stillClosed(t, cli, delegated, "the last child's harvest under garden.tender_resume=off")

		underWatches := plantSeedAs(t, cli, "verifier", "Review the fix")
		if _, err := cli.SeedLink(underWatches, "part-of", delegated.SeedID, false); err != nil {
			t.Fatal(err)
		}
		lifeMove(t, cli, "verifier", underWatches, "tend", "", "")
		setSetting(t, app, "garden.tender_resume", "watches")
		lifeMove(t, cli, "verifier", underWatches, "harvest", "Reviewed", "")
		if mail := resumedForItsOwnWork(t, w, driver, delegated, "the last child's harvest under garden.tender_resume=watches"); !strings.Contains(mail, underWatches+" moved: harvested") {
			t.Fatalf("the resumed tender reads %q, want the harvest of %s", mail, underWatches)
		}
	})
}

func TestReadingSeedNewsLeavesTheStandbyOfAnOpenTender(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		cli := w.Client()
		registerSessions(t, w, cli, "tender", "sender")
		seed := plantSeedAs(t, cli, "tender", "wait for the user's answer")
		gardenNudgeMove(t, cli, "tender", seed, "tend")
		if _, err := cli.WithGardenProfile("", protocol.SessionID("tender")).SeedStandby(seed, client.SeedStandbyOptions{Note: standbyNote, Stay: true}); err != nil {
			t.Fatal(err)
		}
		gardenNudgeNote(t, cli, "sender", seed, "Started the review", true)
		w.advance(0)
		if read := inboxContents(readInbox(t, cli, "tender", 0).Items); !strings.Contains(read, seed+" moved: note.added") {
			t.Fatalf("the open tender read %q, want the note on its seed", read)
		}
		if shown := lifeShow(t, cli, seed).Seed; shown.Standby == nil {
			t.Fatalf("reading a note ended the standby of %s: %+v", seed, shown)
		}
		if _, err := cli.AgentMsg(seed, "sender", "The answer you waited for"); err != nil {
			t.Fatal(err)
		}
		w.advance(0)
		if read := inboxContents(readInbox(t, cli, "tender", 0).Items); !strings.Contains(read, "The answer you waited for") {
			t.Fatalf("the open tender read %q, want the message to its seed", read)
		}
		if shown := lifeShow(t, cli, seed).Seed; shown.Standby != nil {
			t.Fatalf("reading the seed's message left %s on standby: %+v", seed, shown.Standby)
		}
	})
}

func TestShowingTheSeedThatWokeATenderEndsItsStandby(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli := w.Client()
		driver, delegated := pluginTenderOnStandby(t, w, pluginTenderCapabilities)
		registerSessions(t, w, cli, "verifier")
		blocker := plantSeedAs(t, cli, "verifier", "Land the schema change first")
		if _, err := cli.SeedLink(blocker, "blocks", delegated.SeedID, false); err != nil {
			t.Fatal(err)
		}
		lifeMove(t, cli, "verifier", blocker, "tend", "", "")
		onStandbyAndClosed(t, w, cli, delegated, nil)

		lifeMove(t, cli, "verifier", blocker, "harvest", "Landed", "")
		resumed := driver.launched()
		if err := driver.state(resumed, 1, "waiting_input"); err != nil {
			t.Fatal(err)
		}
		synctest.Wait()
		if _, err := cli.SeedShow(delegated.SessionID, delegated.SeedID); err != nil {
			t.Fatal(err)
		}
		if shown := lifeShow(t, cli, delegated.SeedID).Seed; shown.Standby != nil {
			t.Fatalf("the resumed tender showed its unblocked seed and %s stayed on standby: %+v", delegated.SeedID, shown.Standby)
		}
	})
}
