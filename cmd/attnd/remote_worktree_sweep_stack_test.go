package main_test

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestResumingAnOpenSeedBringsBackTheOutpostWorktreeThatTheSweepSaved(t *testing.T) {
	t.Parallel()
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	outpost.Vars = append(outpost.Vars, "ATTN_WORKTREE_SWEEP_IDLE_DAYS=0")
	homesOwnCheckout := home.Path("home-checkout")
	gitRepo(t, homesOwnCheckout)
	giveTheHomeItsOwnCheckoutAt(t, home, "*/shop--*", homesOwnCheckout)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	app, cli := pair.App, home.Client()

	repo, owned := outpost.Path("shop"), outpost.Path("shop--owned")
	gitRepo(t, repo)
	created := testworld.Request(app, protocol.CreateWorktreeMessage{Cmd: protocol.CmdCreateWorktree, Host: &pair.Host, MainRepo: repo, Branch: "owned", Path: &owned},
		protocol.EventCreateWorktreeResult, func(r protocol.CreateWorktreeResultMessage) bool { return protocol.Deref(r.Path) == owned })
	if !created.Success {
		t.Fatalf("create the worktree on the outpost: %s", protocol.Deref(created.Error))
	}
	tender := home.Spawn(app, fakeagent.Claude, owned, func(m *protocol.SpawnSessionMessage) { m.Host = &pair.Host })
	run := outpost.LaunchedCarrying(app.Terminal(tender))
	app.TypeLine(tender, "first work")
	run.Prompted()
	run.Reply("Done. <!-- attn:state=idle -->")
	testworld.AwaitSession(app, tender, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	planted, err := cli.SeedPlant(protocol.SessionID(tender), "Continue the owned work", "Finish it.", "", "")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := cli.SeedTransition(protocol.SessionID(tender), planted.ID, "tend", "", false, client.SeedTransitionOptions{}); err != nil {
		t.Fatal(err)
	}
	if err := cli.Unregister(protocol.SessionID(tender)); err != nil {
		t.Fatal(err)
	}
	testworld.Await(app, protocol.EventSessionClosed, func(e protocol.WebSocketEvent) bool {
		return e.SessionLedgerEntry != nil && string(e.SessionLedgerEntry.ID) == tender
	})

	onTheOutpost := outpost.App()
	if refreshed, err := outpost.Client().WorktreeRefresh(); err != nil || !refreshed.Queued {
		t.Fatalf("worktree refresh on the outpost = %+v, %v", refreshed, err)
	}
	swept := testworld.Await(onTheOutpost, protocol.EventWorktreeSwept, func(e protocol.WebSocketEvent) bool {
		return e.SweepEntry != nil && e.SweepEntry.Path == owned
	}).SweepEntry
	if _, err := os.Stat(owned); swept.Action != "removed" || !os.IsNotExist(err) {
		t.Fatalf("the sweep recorded %s (%s) for the open seed's worktree, %v; want it saved and removed", swept.Action, protocol.Deref(swept.Reason), err)
	}

	resumed := testworld.Request(app, protocol.SeedResumeMessage{Cmd: protocol.CmdSeedResume, SeedID: planted.ID, RequestID: protocol.Ptr("resume")},
		protocol.EventSeedResumeResult, func(m protocol.SeedResumeResultMessage) bool { return m.RequestID == "resume" })
	if !resumed.Success {
		t.Fatalf("resume the seed from the home: %s", protocol.Deref(resumed.Error))
	}
	outpost.LaunchedCarrying(app.Terminal(tender))
	if _, err := os.Stat(filepath.Join(owned, "README.md")); err != nil {
		t.Errorf("resuming the seed did not bring its worktree back: %v", err)
	}
}
