package main_test

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/faultpoint"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// movingNotebook is a synced Notebook whose home moves between two machines. The home is always the pair's Home.
type movingNotebook struct {
	*syncedNotebook
	back  testworld.OutpostPair
	moves int
	// freezing holds each home as it begins to wait for the last of its files to arrive.
	freezing map[*testworld.Stack]*testworld.Pause
}

func attnsyncMovingPair(t *testing.T) *testworld.OutpostPair {
	t.Helper()
	pair := attnsyncPair(t)
	pair.SSH.Use(pair.Outpost.World)
	pair.SSH.Route("oldhome", pair.Home)
	for _, stack := range []*testworld.Stack{pair.Home, pair.Outpost} {
		stack.Vars = append(stack.Vars, "SHELL=/bin/bash")
		healthyMachine(t, stack)
	}
	return pair
}

func newMovingNotebook(t *testing.T, pair *testworld.OutpostPair) *movingNotebook {
	t.Helper()
	n := &movingNotebook{syncedNotebook: newSyncedNotebookOn(t, pair)}
	n.back = testworld.OutpostPair{Home: pair.Outpost, Outpost: pair.Home, SSH: pair.SSH, Destination: "oldhome", Host: role(t, pair.Home).MachineID}
	return n
}

func (n *movingNotebook) launchMove() *testworld.Running {
	return n.pair.Home.Launch(testworld.Invocation{Args: []string{"home", "move", n.pair.Host, "--via", n.back.Destination, "--json"}})
}

// move has the other machine become the home. Both are stopped when it returns, before they take their new roles.
func (n *movingNotebook) move() {
	n.t.Helper()
	moving := n.launchMove()
	if freezing := n.freezing[n.pair.Home]; freezing != nil {
		goOn := freezing.Take()
		n.moves++
		for i := range 20 {
			n.write(n.home, fmt.Sprintf("busy-%d/%d.md", n.moves, i), "written as the home begins to freeze")
		}
		goOn()
	}
	var move protocol.HomeMove
	moving.Wait().JSON(n.t, &move)
	if move.Step != "committed" || move.Error != nil {
		n.t.Fatalf("the move: %s", describeMove(move))
	}
	n.pair.Home.AwaitStopped()
	n.pair.Outpost.AwaitStopped()
	n.turn()
}

func (n *movingNotebook) turn() {
	next := n.back
	n.back = *n.pair
	n.pair = &next
	n.syncedNotebook.home, n.syncedNotebook.outpost = n.syncedNotebook.outpost, n.syncedNotebook.home
}

func TestAMovedHomeSyncsWhatBothMachinesChangedMeanwhileAndMovesBack(t *testing.T) {
	t.Parallel()
	pair := attnsyncMovingPair(t)
	freezing := map[*testworld.Stack]*testworld.Pause{}
	for _, stack := range []*testworld.Stack{pair.Home, pair.Outpost} {
		freezing[stack] = stack.PauseEvery(pausepoint.HomeMoveNotebookFreezing)
	}
	n := newMovingNotebook(t, pair)
	n.freezing = freezing
	for round := range 2 {
		n.move()
		n.editApart(round)
		n.start()
		n.requireSynced(round)
	}
	n.move()
	n.start()
	n.requireSynced(2)
	n.pair.Home.Stop()
	if err := os.RemoveAll(filepath.Join(n.pair.Home.Dir, "notebook-sync", "attnsync")); err != nil {
		t.Fatal(err)
	}
	n.write(n.home, "after-the-loss.md", "written while the new home had lost what it knew of the sync")
	n.pair.Home.Start()
	n.pair.App = n.pair.Home.App()
	n.requireSynced(3)
	t.Logf("three moves and a new home that lost its table kept %d files and %d conflict copies", len(n.texts), len(n.conflicts)/2)
}

func TestAKillBetweenTheRolesOfAMovingNotebookLosesNoText(t *testing.T) {
	t.Parallel()
	const frozen, takenOver = "home-move-notebook-frozen", "home-move-notebook-taken-over"
	for _, kill := range []struct {
		name, home, outpost string
		rollsBack           bool
	}{
		{"the home after it gave up its role", frozen, "", false},
		{"the target after it took the role, and the move goes on", "", takenOver, false},
		{"the target after it took the role, and the move is taken back", "", takenOver, true},
	} {
		t.Run(kill.name, func(t *testing.T) {
			t.Parallel()
			pair := attnsyncMovingPair(t)
			killed, point := pair.Home, kill.home
			if point == "" {
				killed, point = pair.Outpost, kill.outpost
			}
			n := newMovingNotebook(t, pair)
			go pair.Home.Clock().FireEach(t.Context(), bridge.RetryTimer)
			restarts := pair.App.EventCount()
			killed.Stop()
			if killed == pair.Outpost {
				outpostStateSince(pair.App, "outpost", protocol.OutpostStateLost, restarts)
			}
			killed.StartCrashingAt(point)
			pair.App = pair.Home.App()
			awaitConnected(t, pair.App, pair.Host)
			awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
			crashes := pair.App.EventCount()
			_ = pair.Home.Attn("home", "move", pair.Host, "--via", "oldhome")
			killed.AwaitCrash()
			if killed == pair.Outpost {
				outpostStateSince(pair.App, "outpost", protocol.OutpostStateLost, crashes)
			}
			n.write(n.home, "home-meanwhile.md", "written at the home after the kill")
			n.write(n.outpost, "outpost-meanwhile.md", "written at the outpost after the kill")
			n.remove(n.home, "gone-at-home-0.md")
			n.remove(n.outpost, "gone-at-outpost-0.md")
			killed.Start()
			pair.App = pair.Home.App()
			awaitConnected(t, pair.App, pair.Host)
			if kill.rollsBack {
				if undone := homeMoveJSON(t, pair.Home, "rollback"); undone.Step != "aborted" {
					t.Fatalf("the rollback: %s", describeMove(undone))
				}
			}
			if kill.outpost == "" || kill.rollsBack {
				go pair.Home.Clock().FireEach(t.Context(), daemon.NotebookStreamRetryTimer)
				n.requireSynced(0)
			}
			n.move()
			n.start()
			n.requireSynced(1)
		})
	}
}

func TestAMoveThatCannotGiveUpTheNotebookEndsWithTheReasonAndTheNextOneWorks(t *testing.T) {
	t.Parallel()
	pair := attnsyncMovingPair(t)
	home, outpost := pair.Home, pair.Outpost
	freezing := home.PauseEvery(pausepoint.HomeMoveNotebookFreezing)
	n := newMovingNotebook(t, pair)
	startMove := func() (goOn func(), end func() protocol.HomeMove) {
		moving := n.launchMove()
		return freezing.Take(), func() (move protocol.HomeMove) {
			moving.Wait().JSON(t, &move)
			return move
		}
	}
	created := testworld.Request(pair.App, protocol.ProfileCreateMessage{Cmd: protocol.CmdProfileCreate, RequestID: "side", Name: "Side"}, protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool { return r.RequestID == "side" })
	if !created.Success {
		t.Fatalf("create Side: %+v", created)
	}
	side := filepath.Join(home.Dir, "side-notebook")
	requireStdout(t, home.Attn("settings", "set", "notebook.root", side, "--profile", "Side"))
	sideCopy := outpostCopyPlacement(outpost, "side-notebook", side)
	writeFileAt(t, filepath.Join(side, "first.md"), "the second folder syncs")
	awaitOutpostFile(t, pair, filepath.Join(sideCopy, "first.md"), "the second folder syncs", false)
	for _, stack := range []*testworld.Stack{home, outpost} {
		go stack.Clock().FireEach(t.Context(), daemon.NotebookStreamRetryTimer)
		go stack.Clock().FireEach(t.Context(), "notebook-sync-restart")
	}

	for _, fails := range []struct {
		name, reason string
		breaks       func() (mend func())
		ends         func(mend func(), end func() protocol.HomeMove) protocol.HomeMove
	}{
		{"the target does not get the last edit in time", "waited 5m0s for it",
			func() func() { return pair.SSH.PauseInput(pair.Destination) },
			func(mend func(), end func() protocol.HomeMove) protocol.HomeMove {
				home.AwaitTimer("notebook-freeze")
				home.FirePending("notebook-freeze")
				mend()
				return end()
			}},
		{"the engine panics", "it panicked: the clock of the Notebook engine is broken",
			func() func() { return home.Refuse(faultpoint.NotebookEngineClock) },
			func(mend func(), end func() protocol.HomeMove) protocol.HomeMove {
				defer mend()
				return end()
			}},
	} {
		awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
		goOn, end := startMove()
		mend := fails.breaks()
		text := "written while " + fails.name
		writeFileAt(t, filepath.Join(side, "last.md"), text)
		goOn()
		move := fails.ends(mend, end)
		if reason := protocol.Deref(move.Error); move.Step != "aborted" || !strings.Contains(reason, fails.reason) {
			t.Fatalf("a move while %s: %s", fails.name, describeMove(move))
		}
		t.Logf("a move while %s ended with %q", fails.name, protocol.Deref(move.Error))
		awaitOutpostFile(t, pair, filepath.Join(sideCopy, "last.md"), text, false)
		n.write(n.home, "both-ways.md", text)
		n.requireTexts()
		n.write(n.outpost, "both-ways.md", text+", and answered")
		n.requireTexts()
	}
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	goOn, end := startMove()
	goOn()
	if move := end(); move.Step != "committed" {
		t.Fatalf("the move after two that ended: %s", describeMove(move))
	}
	home.AwaitStopped()
	outpost.AwaitStopped()
	n.turn()
	n.editApart(0)
	n.start()
	n.requireSynced(0)
}
