package daemon_test

import (
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

type tendedPlot struct {
	*world
	run                 *fakeagent.Run
	tender, plot, child string
}

// newTendedPlot has an agent tend a plot with two open children, so that harvesting the child leaves the plot open
// and rings nobody through the plot itself.
func newTendedPlot(t *testing.T) *tendedPlot {
	t.Helper()
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	p := &tendedPlot{world: w, tender: w.Spawn(app, fakeagent.Claude, w.Path("shop"))}
	p.run = w.Launched(p.tender)
	takeTurn(app, p.run, p.tender)
	p.plot = gardenNudgePlant(t, cli, "", "ship the checkout", "")
	p.child = gardenNudgePlant(t, cli, "", "add the discount field", p.plot)
	gardenNudgePlant(t, cli, "", "a sibling still open", p.plot)
	lifeMove(t, cli, p.tender, p.plot, "tend", "", "")
	w.settle()
	gardenNudgeInboxIsEmpty(t, cli, p.tender, "before any news")
	return p
}

func (p *tendedPlot) startHoldingTerminalRecovery() *testworld.Pause {
	p.T.Helper()
	recovering := p.PauseAt(pausepoint.DaemonStartupRecovery)
	p.start()
	recovering.Await()
	return recovering
}

func (p *tendedPlot) reboot() {
	p.T.Helper()
	p.settle()
	p.running = false
	p.stack.Reboot()
}

func (p *tendedPlot) tenderHeardOfTheHarvestOnce(t *testing.T) {
	t.Helper()
	p.App()
	p.settle()
	gardenNudgeOneBell(t, p.Client(), p.tender, p.child, "harvested")
	p.settle()
	gardenNudgeInboxIsEmpty(t, p.Client(), p.tender, "after it read the news")
}

func TestAPlotTenderHearsAHarvestOnceWhenAttnStopsOrStartsAroundIt(t *testing.T) {
	t.Run("attn is killed after the harvest is saved and before it is handled", func(t *testing.T) {
		p := newTendedPlot(t)
		cli := p.Client()
		saved := p.PauseAt(pausepoint.GardenCommitAnnouncing)
		answered := make(chan struct{})
		go func() {
			defer close(answered)
			_, _ = cli.SeedTransition("", p.child, "harvest", "done", false, client.SeedTransitionOptions{})
		}()
		saved.Await()
		p.stack.Kill()
		saved.Release()
		<-answered
		p.start()
		p.tenderHeardOfTheHarvestOnce(t)
	})
	t.Run("the harvest comes while attn is starting", func(t *testing.T) {
		p := newTendedPlot(t)
		p.stop()
		recovering := p.startHoldingTerminalRecovery()
		gardenNudgeMove(t, p.Client(), "", p.child, "harvest")
		recovering.Release()
		p.tenderHeardOfTheHarvestOnce(t)
	})
	t.Run("the harvest comes after a reboot and before the tender is back", func(t *testing.T) {
		p := newTendedPlot(t)
		p.reboot()
		reviving := p.startHoldingRevives()
		gardenNudgeMove(t, p.Client(), "", p.child, "harvest")
		reviving.Release()
		p.tenderHeardOfTheHarvestOnce(t)
	})
}

func TestAPlotTendersUnreadNewsSurvivesAStartUntilItsSessionCloses(t *testing.T) {
	t.Run("another seed changes while attn is starting", func(t *testing.T) {
		p := newTendedPlot(t)
		gardenNudgeMove(t, p.Client(), "", p.child, "harvest")
		p.stop()
		recovering := p.startHoldingTerminalRecovery()
		cli := p.Client()
		gardenNudgePlant(t, cli, "", "unrelated child", gardenNudgePlant(t, cli, "", "unrelated plot", ""))
		edgeLink(t, cli, gardenNudgePlant(t, cli, "", "linked child", ""), "part-of", gardenNudgePlant(t, cli, "", "linked plot", ""))
		recovering.Release()
		p.tenderHeardOfTheHarvestOnce(t)

		cli = p.Client()
		gardenNudgeNote(t, cli, "", p.child, "unread when the tender closes", true)
		if closed := closeFromApp(p.App(), p.tender); !closed.Accepted {
			t.Fatalf("closing the tender was refused: %+v", closed)
		}
		registerSessions(t, p.world, cli, "next")
		lifeMove(t, cli, "next", p.plot, "tend", "", "")
		p.settle()
		gardenNudgeInboxIsEmpty(t, cli, "next", "after it took the plot of a closed tender")
	})
	t.Run("the machine reboots", func(t *testing.T) {
		p := newTendedPlot(t)
		gardenNudgeMove(t, p.Client(), "", p.child, "harvest")
		p.reboot()
		p.startHoldingRevives().Release()
		p.tenderHeardOfTheHarvestOnce(t)
	})
}

func TestAnAuthorizationSetWhileAttnIsStartingReachesTheTender(t *testing.T) {
	p := newTendedPlot(t)
	p.stop()
	recovering := p.startHoldingTerminalRecovery()
	set, err := p.Client().SeedAuthorization(p.plot, "Stop before landing.", false)
	if err != nil {
		t.Fatal(err)
	}
	recovering.Release()
	if set.Update == nil {
		t.Fatalf("setting the words returned %+v, want an update on its way to the tender", set)
	}
	if typed := p.run.Prompted(); !strings.Contains(typed, authorizationTyped) || !strings.Contains(typed, "Stop before landing.") {
		t.Fatalf("the tender was given %q, want its new authorization", typed)
	}
}

func TestAStoppedTenderThatLosesItsPlotIsNotSentThePlotsAuthorization(t *testing.T) {
	p := newTendedPlot(t)
	app, cli := p.App(), p.Client()
	p.run.Exit(143)
	testworld.Await(app, protocol.EventSessionExited, func(e protocol.SessionExitedMessage) bool { return string(e.SessionID) == p.tender })
	set, err := cli.SeedAuthorization(p.plot, "You may land on main.", false)
	if err != nil {
		t.Fatal(err)
	}
	if set.Update == nil || set.Update.TypedAt != nil {
		t.Fatalf("setting the words returned %+v, want an update that waits for the stopped tender", set.Update)
	}
	registerSessions(t, p.world, cli, "next")
	lifeMove(t, cli, "next", p.plot, "tend", "", "")
	if a := lifeShow(t, cli, p.plot).Seed.Authorization; a == nil || a.Text != "You may land on main." || a.Update != nil {
		t.Errorf("the plot shows authorization %+v, want its words and no update waiting for the former tender", a)
	}
}

func TestATendedSeedStaysProtectedUntilAttnKnowsWhetherItsTenderRuns(t *testing.T) {
	move := func(w *world, session, seed, verb string, force bool) error {
		reason := ""
		if verb == "harvest" || verb == "wither" {
			reason = "done"
		}
		_, err := w.Client().SeedTransition(protocol.SessionID(session), seed, verb, reason, force, client.SeedTransitionOptions{})
		return err
	}
	refusedWith := func(t *testing.T, what string, err error, want ...string) {
		t.Helper()
		if err == nil {
			t.Errorf("%s was allowed, want it refused", what)
			return
		}
		for _, words := range want {
			if !strings.Contains(err.Error(), words) {
				t.Errorf("%s was refused with %q, want it to say %q", what, err, words)
			}
		}
	}

	t.Run("the tender runs", func(t *testing.T) {
		p := newTendedPlot(t)
		cli := p.Client()
		stranger := p.Spawn(p.App(), fakeagent.Claude, p.Path("other"))
		p.Launched(stranger)
		kept := plantSeedAs(t, cli, p.tender, "kept by its tender")
		lifeMove(t, cli, p.tender, kept, "tend", "", "")
		delegated := plantDelegationSeed(t, cli, p.tender, "Delegated work")
		request := delegateAtSeed(p.tender, p.Path("shop"), delegated)
		request.Agent, request.RequestID = protocol.Ptr("claude"), "delegated-work"
		worker, err := cli.Delegate(request)
		if err != nil {
			t.Fatal(err)
		}
		p.Launched(string(worker.SessionID))
		p.stop()

		recovering := p.startHoldingTerminalRecovery()
		for _, verb := range []string{"tend", "park", "harvest", "wither", "replant"} {
			refusedWith(t, "another agent's "+verb, move(p.world, stranger, kept, verb, false), "still starting", "try again", "--force")
		}
		_, err = p.Client().WithGardenProfile("", protocol.SessionID(stranger)).SeedAuthorization(kept, "You may release.", false)
		refusedWith(t, "another agent's authorization", err, "still starting", "try again")
		if ready := edgeReady(t, p.Client(), stranger, "", true).Seeds; slices.Contains(lifeSeedIDs(ready), kept) {
			t.Errorf("%s is offered as ready work while attn is starting", kept)
		}
		if err := move(p.world, p.tender, delegated, "harvest", false); err != nil {
			t.Errorf("the delegator harvesting its delegate's seed: %v", err)
		}
		if err := move(p.world, stranger, p.plot, "tend", true); err != nil {
			t.Errorf("tending with --force: %v", err)
		}
		recovering.Release()
		p.App()

		err = move(p.world, stranger, kept, "park", false)
		refusedWith(t, "another agent's park once attn has started", err, "only its tender", "--force")
		if err != nil && strings.Contains(err.Error(), "still starting") {
			t.Errorf("a started attn refused with %q", err)
		}
	})

	t.Run("the tender exited", func(t *testing.T) {
		p := newTendedPlot(t)
		app := p.App()
		p.run.Exit(143)
		testworld.Await(app, protocol.EventSessionExited, func(e protocol.SessionExitedMessage) bool { return string(e.SessionID) == p.tender })
		p.stop()
		found := p.PauseAt(pausepoint.DaemonTerminalsFound)
		recovering := p.startHoldingTerminalRecovery()
		refusedWith(t, "the user's park", move(p.world, "", p.plot, "park", false), "still starting")
		recovering.Release()
		found.Await()
		if err := move(p.world, "", p.plot, "park", false); err != nil {
			t.Errorf("parking the plot once attn found that its tender no longer runs: %v", err)
		}
		found.Release()
	})
}
