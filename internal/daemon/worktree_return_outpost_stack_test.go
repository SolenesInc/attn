package daemon_test

import (
	"os"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestMailForATenderWhoseOutpostStallsPuttingItsWorktreeBackStaysQueuedAndArrivesOnce(t *testing.T) {
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	recovered := home.PauseEvery(pausepoint.OutpostRecoveryApplied)
	stalled := outpost.PauseAt(pausepoint.WorktreeReturnStarting)
	finished := outpost.PauseAt(pausepoint.WorktreeReturnFinished)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	recovered.Await()
	recovered.Release()
	app, cli := pair.App, home.Client()
	testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return slices.ContainsFunc(m.Outposts, func(row protocol.OutpostInfo) bool {
			return row.ID == pair.Host && row.Notebook != nil && row.Notebook.State == protocol.OutpostNotebookStateInSync
		})
	})
	shop := newRepo(t, "shop")
	const branch = "feat-stalled-return"
	checkout := shop + "--" + branch
	created := testworld.Request(app, protocol.CreateWorktreeMessage{
		Cmd: protocol.CmdCreateWorktree, MainRepo: shop, Branch: branch, Path: protocol.Ptr(checkout), Host: protocol.Ptr(pair.Host),
	}, protocol.EventCreateWorktreeResult, func(r protocol.CreateWorktreeResultMessage) bool { return protocol.Deref(r.Path) == checkout })
	if !created.Success {
		t.Fatalf("create the outpost's worktree: %s", protocol.Deref(created.Error))
	}
	tender := home.Spawn(app, fakeagent.Claude, checkout, func(m *protocol.SpawnSessionMessage) {
		m.Host = protocol.Ptr(pair.Host)
	})
	run := outpost.LaunchedCarrying(app.Terminal(tender))
	seed := plantSeedAs(t, cli, tender, "Work in the outpost's checkout")
	moveDelegationSeed(t, cli, tender, seed, "tend", "")
	set, err := cli.WithGardenProfile("", protocol.SessionID(tender)).SeedWait(seed, client.SeedWaitOptions{Note: waitNote, In: "6h"})
	if err != nil || set.Close == nil {
		t.Fatalf("seed wait on the outpost = %+v, %v; want the tender closing", set, err)
	}
	if protocol.Deref(set.Close.PendingCompact) {
		run.Reply("Waiting. <!-- attn:state=idle -->")
	}
	awaitClosed(app, tender)
	removeOutsideAttn(t, checkout)

	sender := home.Spawn(app, fakeagent.Claude, home.Path("desk"))
	home.Launched(sender)
	sendAgentMessage(t, cli, sender, seed, "the pull request is approved")
	stalled.Await()
	home.AwaitArmed(daemon.OutpostWorktreeReturnTimer)
	home.FirePending(daemon.OutpostWorktreeReturnTimer)
	if shown := lifeShow(t, cli, seed); shown.Seed.Wait == nil || protocol.Deref(shown.Seed.Wait.ResumeBlocked) != "" {
		t.Fatalf("after the outpost stalled the wait is %+v, want it not blocked", shown.Seed.Wait)
	}
	stalled.Release()
	finished.Await()
	finished.Release()
	if _, err := os.Stat(checkout); err != nil {
		t.Fatalf("the outpost did not finish putting %s back after the home gave up on it: %v", checkout, err)
	}

	mark := len(app.Log())
	pair.Disconnect()
	awaitOutpostState(app, mark, pair.Host, protocol.OutpostStateLost)
	pair.Reconnect()
	stopRetries := home.FireTimers(bridge.RetryTimer)
	recovered.Await()
	recovered.Release()
	stopRetries()
	resumed := outpost.LaunchedCarrying(app.Terminal(tender))
	if resumed.Cwd != checkout || !resumed.Resumed {
		t.Fatalf("the tender came back in %q resuming %v, want %s resuming", resumed.Cwd, resumed.Resumed, checkout)
	}
	if got := resumed.DeliveredPrompt(); !strings.Contains(got, waitNote) {
		t.Fatalf("the woken tender received %q, want the wait note", got)
	}
	if mail := seedMail(t, cli, tender, seed); len(mail) != 1 || mail[0].Content != "the pull request is approved" {
		t.Fatalf("the woken tender reads %+v, want the message once", mail)
	}
}

func TestASavedCheckoutOnTheHomeDoesNotDecideAnOutpostSessionAtTheSamePath(t *testing.T) {
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	recovered := home.PauseEvery(pausepoint.OutpostRecoveryApplied)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	recovered.Await()
	recovered.Release()
	app, cli := pair.App, home.Client()
	testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return slices.ContainsFunc(m.Outposts, func(row protocol.OutpostInfo) bool {
			return row.ID == pair.Host && row.Notebook != nil && row.Notebook.State == protocol.OutpostNotebookStateInSync
		})
	})
	shop := newRepo(t, "shop")
	const branch = "feat-same-path"
	checkout := shop + "--" + branch
	runGit(t, shop, "worktree", "add", "-q", "-b", branch, checkout)
	there := home.Spawn(app, fakeagent.Claude, checkout, func(m *protocol.SpawnSessionMessage) {
		m.Host = protocol.Ptr(pair.Host)
	})
	takeTurn(app, outpost.LaunchedCarrying(app.Terminal(there)), there)
	here := home.Spawn(app, fakeagent.Claude, checkout)
	takeTurn(app, home.Launched(here), here)
	closeSession(t, cli, there, "done there")
	closeSession(t, cli, here, "done here")
	awaitClosed(app, there)
	awaitClosed(app, here)
	if deleted := deleteThroughAttn(t, app, checkout); !deleted.Success {
		t.Fatalf("deleting %s on the home: %s", checkout, protocol.Deref(deleted.Error))
	}
	if refs := savedCheckoutRefs(t, shop); len(refs) != 1 {
		t.Fatalf("saved checkout refs after the home's delete = %v, want one", refs)
	}

	if verdict := reopenVerdict(t, cli, here); !strings.Contains(protocol.Deref(verdict.Warning), "saved") {
		t.Errorf("the home session's verdict = %+v (%q, %q), want a reopen from the checkout the home saved", verdict, protocol.Deref(verdict.Reason), protocol.Deref(verdict.Warning))
	}
	if verdict := reopenVerdict(t, cli, there); !verdict.Reopenable || !strings.Contains(protocol.Deref(verdict.Warning), "from branch "+branch) {
		t.Errorf("the outpost session's verdict = %+v (%q, %q), want the outpost to put it back from its branch, not from the home's saved checkout",
			verdict, protocol.Deref(verdict.Reason), protocol.Deref(verdict.Warning))
	}
	if refs := savedCheckoutRefs(t, shop); len(refs) != 1 {
		t.Errorf("saved checkout refs after inspecting both sessions = %v, want the home's still held", refs)
	}
}
