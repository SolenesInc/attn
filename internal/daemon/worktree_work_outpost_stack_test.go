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

const neverWorkedIn = "no attn session or seed ever worked in it"

func TestAnOutpostReadsFromTheHomeWhereAttnWorkedInItsWorktrees(t *testing.T) {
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
	side := createProfile(app, "Side")
	onHost := func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) }

	shop := newRepo(t, "shop")
	anchor := shop + "--feat-anchor"
	created := testworld.Request(app, protocol.CreateWorktreeMessage{
		Cmd: protocol.CmdCreateWorktree, MainRepo: shop, Branch: "feat-anchor", Path: protocol.Ptr(anchor), Host: protocol.Ptr(pair.Host),
	}, protocol.EventCreateWorktreeResult, func(r protocol.CreateWorktreeResultMessage) bool { return protocol.Deref(r.Path) == anchor })
	if !created.Success {
		t.Fatalf("create the outpost's worktree: %s", protocol.Deref(created.Error))
	}
	worked := shop + "--feat-worked"
	tended := shop + "--feat-tended"
	runGit(t, shop, "worktree", "add", "-q", "-b", "feat-worked", worked)
	runGit(t, shop, "worktree", "add", "-q", "-b", "feat-tended", tended)
	onOutpost := outpost.App()
	refreshWorktrees(t, outpost.Client())
	for _, path := range []string{worked, tended} {
		sweepAwaitState(onOutpost, path, func(protocol.Worktree) bool { return true })
	}
	reasonsOnOutpost := func(path string) string {
		t.Helper()
		preview, err := outpost.Client().WorktreeRemovalPreview()
		if err != nil {
			t.Fatalf("preview on the outpost: %v", err)
		}
		return strings.Join(previewByPath(preview)[path].Reasons, "; ")
	}
	if reasons := reasonsOnOutpost(worked); !strings.Contains(reasons, neverWorkedIn) {
		t.Fatalf("before any session the outpost keeps %s because %q; want %q", worked, reasons, neverWorkedIn)
	}

	session := home.Spawn(app, fakeagent.Claude, worked, onHost)
	takeTurn(app, outpost.LaunchedCarrying(app.Terminal(session)), session)
	if reasons := reasonsOnOutpost(worked); !strings.Contains(reasons, session+" is running in it") || strings.Contains(reasons, neverWorkedIn) {
		t.Errorf("with the home's session %s open in it the outpost keeps %s because %q; want it running there", session, worked, reasons)
	}
	closeSession(t, cli, session, "done")
	awaitClosed(app, session)
	if reasons := reasonsOnOutpost(worked); strings.Contains(reasons, "running in it") || strings.Contains(reasons, neverWorkedIn) {
		t.Errorf("after the home's session %s closed the outpost keeps %s because %q; want it known as worked in", session, worked, reasons)
	}

	tender := home.Spawn(app, fakeagent.Claude, tended, onHost)
	takeTurn(app, outpost.LaunchedCarrying(app.Terminal(tender)), tender)
	seed := plantSeedAs(t, cli, tender, "Work in the outpost's checkout")
	moveDelegationSeed(t, cli, tender, seed, "tend", "")
	runGit(t, shop, "worktree", "remove", "--force", tended)
	moved := shop + "--moved"
	runGit(t, shop, "worktree", "add", "-q", moved, "feat-tended")
	refreshWorktrees(t, outpost.Client())
	sweepAwaitState(onOutpost, moved, func(protocol.Worktree) bool { return true })
	if reasons := reasonsOnOutpost(moved); strings.Contains(reasons, neverWorkedIn) {
		t.Errorf("the outpost keeps %s, on the branch seed %s ran on, because %q; want the seed's execution to count", moved, seed, reasons)
	}
	runGit(t, moved, "switch", "-q", "-c", "never-used")
	previewAfterSwitch, err := outpost.Client().WorktreeRemovalPreview()
	if err != nil {
		t.Fatalf("preview on the outpost after branch switch: %v", err)
	}
	switchedDecision := previewByPath(previewAfterSwitch)[moved]
	if got := protocol.Deref(switchedDecision.Branch); got != "never-used" {
		t.Errorf("preview branch after switch = %q; want never-used", got)
	}
	if reasons := strings.Join(switchedDecision.Reasons, "; "); !strings.Contains(reasons, neverWorkedIn) {
		t.Errorf("after switching to never-used, outpost keeps %s because %q; want %q", moved, reasons, neverWorkedIn)
	}

	deleted := testworld.Request(app, protocol.DeleteWorktreeMessage{
		Cmd: protocol.CmdDeleteWorktree, Path: worked, Host: protocol.Ptr(pair.Host),
	}, protocol.EventDeleteWorktreeResult, func(r protocol.DeleteWorktreeResultMessage) bool { return r.Path == worked })
	if !deleted.Success {
		t.Fatalf("delete the outpost's worktree: %s", protocol.Deref(deleted.Error))
	}
	sideApp := home.AppOn(side.ID)
	sideSession := home.Spawn(sideApp, fakeagent.Claude, anchor, onHost)
	outpost.LaunchedCarrying(sideApp.Terminal(sideSession))
	asMine := outpost.Client().WithCaller(protocol.TerminalID(app.Terminal(tender)))
	asSide := outpost.Client().WithCaller(protocol.TerminalID(sideApp.Terminal(sideSession)))
	listedBy := func(caller *client.Client) *protocol.SavedWorktree {
		t.Helper()
		listed, err := caller.WorktreeList(shop, 0)
		if err != nil {
			t.Fatalf("list the outpost's worktrees: %v", err)
		}
		return savedAt(*listed, worked)
	}
	if saved := listedBy(asSide); saved == nil || saved.Recovery != nil {
		t.Errorf("another profile lists the outpost's saved %s as %+v; want it without its recovery", worked, saved)
	}
	if saved := listedBy(asMine); saved == nil || saved.Recovery == nil {
		t.Errorf("the profile that worked there lists the outpost's saved %s as %+v; want its recovery", worked, saved)
	}
	if err := asSide.WorktreeRestore(worked, ""); err == nil || !strings.Contains(err.Error(), "only a profile whose sessions worked in") {
		t.Errorf("another profile restoring the outpost's %s = %v; want an unauthorized refusal", worked, err)
	}
	if err := asMine.WorktreeRestore(worked, ""); err != nil {
		t.Errorf("the profile that worked there restoring the outpost's %s failed: %v", worked, err)
	}
}
