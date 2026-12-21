package daemon_test

import (
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAGardenBellRetriesAfterACrewRosterPathFailureIsRepaired(t *testing.T) {
	inProcess(t, needsSteppedClock)
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli := w.Client()
		registerSessions(t, w, cli, "sender")
		seed := plantSeedAs(t, cli, "sender", "review the build")
		writeCrewCharter(t, w, "trellis")
		writeCrewCharter(t, w, "alder")
		w.restart()
		w.App() // Initial state waits for startup recovery, which drops injected sessions.
		cli = w.Client()
		giveImportedMemberAHarness(t, cli, "trellis")
		registerSessions(t, w, cli, "sender")
		if _, err := cli.SeedTransition("", seed, "tend", "", false, client.SeedTransitionOptions{Assignee: "trellis"}); err != nil {
			t.Fatal(err)
		}
		home := filepath.Join(w.Dir, "crew", "alder")
		saved := home + "-saved"
		if err := os.Rename(home, saved); err != nil {
			t.Fatal(err)
		}
		if err := os.Symlink(t.TempDir(), home); err != nil {
			t.Fatal(err)
		}
		if _, err := cli.SeedNote("sender", seed, "the deployment is ready", "", true, nil); err != nil {
			t.Fatal(err)
		}
		w.advance(0)
		if err := os.Remove(home); err != nil {
			t.Fatal(err)
		}
		if err := os.Rename(saved, home); err != nil {
			t.Fatal(err)
		}
		w.advance(bus.DefaultPollInterval)
		dayID := protocol.Deref(crewRosterMember(t, cli, "trellis").BindingSession)
		if dayID == "" {
			t.Fatal("Garden event was lost during the roster failure")
		}
		day := w.bootBubbleClaude(t, string(dayID))
		day.reply("Ready. <!-- attn:state=idle -->")
		if mail := readInbox(t, cli, day.id, 0).Items; len(mail) != 1 || !strings.Contains(mail[0].Content, seed) {
			t.Fatalf("recovered Garden mail=%+v; want the failed event delivered", mail)
		}
	})
}

func TestALateSeedBellRingsWhoeverTendsTheSeedNow(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		registerSessions(t, w, cli, "first", "second", "third")
		seed := plantSeedAs(t, cli, "", "dispatch the current tender")

		seedBellsConsumerEnabled(t, app, false)
		lifeMove(t, cli, "first", seed, "tend", "", "")
		for _, taker := range []string{"second", "third"} {
			if _, err := cli.SeedTransition(protocol.SessionID(taker), seed, "tend", "", true, client.SeedTransitionOptions{}); err != nil {
				t.Fatalf("%s takes the seed: %v", taker, err)
			}
		}
		seedBellsConsumerEnabled(t, app, true)
		w.advance(0)

		for _, earlier := range []string{"first", "second"} {
			if items := readInbox(t, cli, earlier, 0).Items; len(items) != 0 {
				t.Errorf("%s, who no longer tends the seed, was rung with %q", earlier, inboxContents(items))
			}
		}
		if items := readInbox(t, cli, "third", 0).Items; len(items) != 1 || !strings.Contains(items[0].Content, seed+" moved: tended") {
			t.Errorf("the current tender holds %q, want one tended bell about %s", inboxContents(items), seed)
		}
	})
}

func TestEditingAWatchedSeedRingsNoOne(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		cli := w.Client()
		registerSessions(t, w, cli, "watcher", "writer")
		seed := plantSeedAs(t, cli, "writer", "quietly edited")
		if _, err := cli.SeedWatch("watcher", seed, false); err != nil {
			t.Fatal(err)
		}

		if _, err := editSeedBody(t, cli, seed, "a better body"); err != nil {
			t.Fatal(err)
		}
		w.advance(0)
		if items := readInbox(t, cli, "watcher", 0).Items; len(items) != 0 {
			t.Fatalf("a body edit rang the watcher with %q", inboxContents(items))
		}

		if _, err := cli.SeedNote("writer", seed, "please look", "", true, nil); err != nil {
			t.Fatal(err)
		}
		w.advance(0)
		if items := readInbox(t, cli, "watcher", 0).Items; len(items) != 1 {
			t.Errorf("a ringing note after the edit left the watcher %q, want one bell", inboxContents(items))
		}
	})
}

func TestAnOvertakingUpdateStillWakesDurableConsumersOfAnEarlierCommit(t *testing.T) {
	inBubble(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		registerSessions(t, w, cli, "watcher", "writer")
		seed := plantSeedAs(t, cli, "writer", "overtaken wake")
		if _, err := cli.SeedWatch("watcher", seed, false); err != nil {
			t.Fatal(err)
		}

		announce := w.PauseAt(pausepoint.BusAnnounce)
		noteDone := make(chan error, 1)
		go func() {
			_, err := cli.SeedNote("writer", seed, "please look", "", true, nil)
			noteDone <- err
		}()
		announce.Await()

		app.Send(protocol.MuteAuthorMessage{Cmd: protocol.CmdMuteAuthor, Author: "octocat"})
		_ = busStatus(t, app)

		announce.Release()
		if err := <-noteDone; err != nil {
			t.Fatal(err)
		}
		w.advance(0)
		if items := readInbox(t, cli, "watcher", 0).Items; len(items) != 1 || !strings.Contains(items[0].Content, seed) {
			t.Fatalf("overtaking update left watcher inbox = %q, want one bell for %s", inboxContents(items), seed)
		}
	})
}

func TestALaggingDurableConsumerDrainsImmediatelyOnRestart(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli := w.Client()
		registerSessions(t, w, cli, "sender")
		seed := plantSeedAs(t, cli, "sender", "drain after restart")
		writeCrewCharter(t, w, "trellis")
		w.restart()
		before := w.App()
		cli = w.Client()
		giveImportedMemberAHarness(t, cli, "trellis")
		w.advance(0)

		announce := w.PauseAt(pausepoint.BusAnnounce)
		tendDone := make(chan error, 1)
		go func() {
			_, err := cli.SeedTransition("", seed, "tend", "", false, client.SeedTransitionOptions{Assignee: "trellis"})
			tendDone <- err
		}()
		announce.Await()
		w.RefuseDatabaseCommits()
		announce.Release()
		if err := <-tendDone; err != nil {
			t.Fatal(err)
		}
		w.advance(0)
		if got := protocol.Deref(crewRosterMember(t, cli, "trellis").BindingSession); got != "" {
			t.Fatalf("trellis bound while commits were refused: %q", got)
		}

		lagged := busStatus(t, before).Head
		w.stop()
		spawned := make(chan *testworld.Terminal, 1)
		w.terms.OnNextSpawn(func(terminal *testworld.Terminal) { spawned <- terminal })
		w.start()
		announce.Await()
		announce.Release()
		app := w.App()
		w.settle()
		if bells := consumer(t, busStatus(t, app), "garden-seed-bells"); bells.Cursor < lagged {
			t.Fatalf("after the restart %s reads at %d, short of the head %d it lagged before the restart, without a poll", bells.Name, bells.Cursor, lagged)
		}
		w.advance(0)
		cli = w.Client()
		dayID := protocol.Deref(crewRosterMember(t, cli, "trellis").BindingSession)
		if dayID == "" {
			bound := testworld.Await(app, protocol.EventCrewUpdated, func(e protocol.CrewUpdatedMessage) bool {
				member, found := memberOf(e.Members, "trellis")
				return found && member.BindingSession != nil
			})
			member, _ := memberOf(bound.Members, "trellis")
			dayID = protocol.Deref(member.BindingSession)
		}
		<-spawned
		day := w.bootBubbleClaude(t, string(dayID))
		rang := make(chan struct{})
		var doorbell sync.Once
		day.term.OnSubmit(func(prompt string) {
			day.take(prompt)
			if strings.Contains(prompt, inboxDoorbell) {
				doorbell.Do(func() { close(rang) })
			}
		})
		day.reply("Ready. <!-- attn:state=idle -->")
		select {
		case <-rang:
		case <-time.After(fakeagent.HangGuard):
			t.Fatalf("%s took no inbox doorbell within %s", day.id, fakeagent.HangGuard)
		}
		if mail := readInbox(t, cli, day.id, 0).Items; len(mail) != 1 || !strings.Contains(mail[0].Content, seed) {
			t.Fatalf("lagging consumer after restart delivered %q, want tended bell for %s", inboxContents(mail), seed)
		}
	})
}

func seedBellsConsumerEnabled(t *testing.T, app *testworld.Peer, enabled bool) {
	t.Helper()
	requestID := "garden-seed-bells-" + strconv.FormatBool(enabled)
	result := testworld.Request(app, protocol.BusSetConsumerEnabledMessage{
		Cmd: protocol.CmdBusSetConsumerEnabled, RequestID: requestID, Consumer: "garden-seed-bells", Enabled: enabled,
	}, protocol.EventBusSetConsumerEnabledResult, func(m protocol.BusSetConsumerEnabledResultMessage) bool { return m.RequestID == requestID })
	if !result.Success {
		t.Fatalf("set garden-seed-bells enabled=%t: %s", enabled, protocol.Deref(result.Error))
	}
}
