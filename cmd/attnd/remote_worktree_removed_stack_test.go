package main_test

import (
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const untilTheJobIsTriedAgain = 2 * time.Minute

type removedWhileTheHomeWasAway struct {
	pair                      *testworld.OutpostPair
	recovered                 *testworld.Pause
	repo, path, session, seed string
}

func TestAWorktreeRemovedOnAnOutpostHasItsSessionsClosedOnceItsHomeIsBack(t *testing.T) {
	t.Parallel()
	for name, stoppedAt := range map[string]string{
		"stopped before the removal was saved": pausepoint.SavedCheckoutRemoved,
		"stopped once the removal was saved":   pausepoint.JobsWaiting,
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			closesOnceTheHomeIsBack(t, stoppedAt)
		})
	}
}

func closesOnceTheHomeIsBack(t *testing.T, stoppedAt string) {
	t.Helper()
	w := removeAWorktreeAsTheOutpostStopsAndItsHomeGoesAway(t, stoppedAt)
	home, outpost, app := w.pair.Home, w.pair.Outpost, w.pair.App
	cli := home.Client()
	if sessions, err := cli.Query(""); err != nil || !querySessionsHas(sessions, w.session) {
		t.Fatalf("with the home away it lists %+v (%v); want session %s still open", sessions, err, w.session)
	}

	defer w.reconnect(t)()
	advanceBridged(outpost, untilTheJobIsTriedAgain)
	testworld.Await(app, protocol.EventSessionUnregistered, func(e protocol.WebSocketEvent) bool {
		return e.Session != nil && string(e.Session.ID) == w.session
	})
	outpost.AwaitJobsSettled()
	notes := home.Attn("seed", "notes", w.seed)
	if notes.Code != 0 || !strings.Contains(notes.Stdout, "deleted the worktree "+w.path) {
		t.Errorf("seed notes = %+v; want the removal of %s noted once the home is back", notes, w.path)
	}
}

func TestAWorktreeMadeAgainOnAnOutpostWhileItsHomeWasAwayKeepsItsSessions(t *testing.T) {
	t.Parallel()
	w := removeAWorktreeAsTheOutpostStopsAndItsHomeGoesAway(t, pausepoint.JobsWaiting)
	home, outpost := w.pair.Home, w.pair.Outpost
	onTheOutpost := outpost.App()
	made := testworld.Request(onTheOutpost, protocol.CreateWorktreeFromBranchMessage{Cmd: protocol.CmdCreateWorktreeFromBranch, MainRepo: w.repo, Branch: "feat", Path: protocol.Ptr(w.path), RequestID: protocol.Ptr("again")},
		protocol.EventCreateWorktreeResult, func(r protocol.CreateWorktreeResultMessage) bool { return protocol.Deref(r.RequestID) == "again" })
	if !made.Success {
		t.Fatalf("make the worktree again on the outpost: %s", protocol.Deref(made.Error))
	}

	defer w.reconnect(t)()
	advanceBridged(outpost, untilTheJobIsTriedAgain)
	outpost.AwaitJobsSettled()
	sessions, err := home.Client().Query("")
	if err != nil {
		t.Fatal(err)
	}
	if !querySessionsHas(sessions, w.session) {
		t.Errorf("the home closed session %s of the worktree that was made again at %s", w.session, w.path)
	}
}

func removeAWorktreeAsTheOutpostStopsAndItsHomeGoesAway(t *testing.T, stoppedAt string) removedWhileTheHomeWasAway {
	t.Helper()
	home, outpost := testworld.NewStack(t), testworld.NewStack(t)
	outpost.Vars = append(outpost.Vars, "SHELL=/bin/bash")
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	recovered := home.PauseEvery(pausepoint.OutpostRecoveryApplied)
	outpost.StartCrashingAt(stoppedAt)
	home.Start()
	pair.Connect()
	recovered.Await()
	recovered.Release()
	app, host := pair.App, protocol.Ptr(pair.Host)

	repo, path := outpost.Path("shop"), outpost.Path("shop--feat")
	gitRepo(t, repo)
	created := testworld.Request(app, protocol.CreateWorktreeMessage{Cmd: protocol.CmdCreateWorktree, Host: host, MainRepo: repo, Branch: "feat", Path: protocol.Ptr(path), RequestID: protocol.Ptr("create")},
		protocol.EventCreateWorktreeResult, func(r protocol.CreateWorktreeResultMessage) bool { return protocol.Deref(r.RequestID) == "create" })
	if !created.Success {
		t.Fatalf("create the worktree on the outpost: %s", protocol.Deref(created.Error))
	}
	shell := home.Spawn(app, fakeagent.Harness(protocol.SessionAgentShell), path, func(m *protocol.SpawnSessionMessage) { m.Host = host })
	app.TypeLine(shell, "echo up-$((1+1))")
	app.AwaitScreen(shell, "up-2")
	cli := home.Client()
	planted, err := cli.SeedPlant(protocol.SessionID(shell), "Continue the feat work", "Finish feat.", "", "")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := cli.SeedTransition(protocol.SessionID(shell), planted.ID, "tend", "", false, client.SeedTransitionOptions{}); err != nil {
		t.Fatal(err)
	}

	lost := app.EventCount()
	app.Send(protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Host: host, Path: path, RequestID: protocol.Ptr("delete"), CloseSessions: protocol.Ptr(true)})
	outpost.AwaitCrash()
	pair.Disconnect()
	outpostStateSince(app, "outpost", protocol.OutpostStateLost, lost)
	outpost.Start()
	outpost.AwaitJobsSettled()
	return removedWhileTheHomeWasAway{pair: pair, recovered: recovered, repo: repo, path: path, session: shell, seed: planted.ID}
}

func (w removedWhileTheHomeWasAway) reconnect(t *testing.T) (stopRetries func()) {
	t.Helper()
	w.pair.Reconnect()
	stopRetries = w.pair.Home.FireTimers(bridge.RetryTimer)
	w.recovered.Await()
	w.recovered.Release()
	w.pair.Home.AwaitJobsSettled()
	return stopRetries
}
