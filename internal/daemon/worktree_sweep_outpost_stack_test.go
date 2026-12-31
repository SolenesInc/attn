package daemon_test

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAnOutpostSavesIdleUnmergedWorkAndTheHomeBringsItBack(t *testing.T) {
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	outpost.Vars = append(outpost.Vars, "ATTN_WORKTREE_SWEEP_IDLE_DAYS=0")
	recovered := home.PauseEvery(pausepoint.OutpostRecoveryApplied)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	outpost.Start()
	home.Start()
	pair.Connect()
	recovered.Await()
	recovered.Release()
	app, cli := pair.App, home.Client()
	testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return slices.ContainsFunc(m.Outposts, func(row protocol.OutpostInfo) bool {
			return row.ID == pair.Host && row.Notebook != nil && row.Notebook.State == protocol.OutpostNotebookStateInSync
		})
	})
	onHost := func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) }
	shop := newRepo(t, "shop")
	worktree := func(branch string) string {
		t.Helper()
		path := shop + "--" + branch
		created := testworld.Request(app, protocol.CreateWorktreeMessage{
			Cmd: protocol.CmdCreateWorktree, MainRepo: shop, Branch: branch, Path: protocol.Ptr(path), Host: protocol.Ptr(pair.Host),
		}, protocol.EventCreateWorktreeResult, func(r protocol.CreateWorktreeResultMessage) bool { return protocol.Deref(r.Path) == path })
		if !created.Success {
			t.Fatalf("create %s on the outpost: %s", branch, protocol.Deref(created.Error))
		}
		return path
	}
	worked := func(branch string) (path, session, commit string) {
		t.Helper()
		path = worktree(branch)
		session = home.Spawn(app, fakeagent.Claude, path, onHost)
		takeTurn(app, outpost.LaunchedCarrying(app.Terminal(session)), session)
		return path, session, commitFile(t, path, branch+".txt", branch+"\n")
	}
	plain, session, plainTip := worked("feat-plain")
	seeded, tender, seededTip := worked("feat-seeded")
	seed := plantSeedAs(t, cli, tender, "Work in the outpost's checkout")
	moveDelegationSeed(t, cli, tender, seed, "tend", "")
	for _, id := range []string{session, tender} {
		closeSessionPane(app, id)
		awaitClosed(app, id)
	}

	onOutpost := outpost.App()
	refreshWorktrees(t, outpost.Client())
	for _, path := range []string{plain, seeded} {
		decided := testworld.AwaitEvent(onOutpost, "the outpost sweep's decision on "+filepath.Base(path), func(e protocol.WebSocketEvent) bool {
			switch e.Event {
			case protocol.EventWorktreeSwept:
				return e.SweepEntry != nil && e.SweepEntry.Path == path
			case protocol.EventWorktreeStateChanged:
				return len(e.Worktrees) == 1 && e.Worktrees[0].Path == path && protocol.Deref(e.Worktrees[0].SweepReason) != ""
			}
			return false
		})
		if decided.Event != protocol.EventWorktreeSwept {
			t.Fatalf("the outpost's sweep kept %s: %s (%s); want it removed as idle", filepath.Base(path), protocol.Deref(decided.Worktrees[0].SweepStatus), protocol.Deref(decided.Worktrees[0].SweepReason))
		}
		if swept := decided.SweepEntry; swept.Action != "removed" || !strings.Contains(protocol.Deref(swept.Reason), "idle") {
			t.Fatalf("the outpost's sweep recorded %s (%s) for %s; want it removed as idle", swept.Action, protocol.Deref(swept.Reason), filepath.Base(path))
		}
		if _, err := os.Stat(path); !os.IsNotExist(err) {
			t.Errorf("%s is still on the outpost's disk: %v", filepath.Base(path), err)
		}
	}
	if told := cleanupNotices(app); len(told) != 1 || !strings.Contains(told[0].Title, "outpost") {
		t.Errorf("the home told the user %+v; want one notification that names the outpost", told)
	}

	if _, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(session)}); err != nil {
		t.Fatalf("reopen the outpost's session from the home: %v", err)
	}
	outpost.LaunchedCarrying(app.Terminal(session))
	if resumed := seedResumeRequest(app, seed); !resumed.Success {
		t.Fatalf("resume the seed from the home: %s", protocol.Deref(resumed.Error))
	}
	outpost.LaunchedCarrying(app.Terminal(tender))
	for path, tip := range map[string]string{plain: plainTip, seeded: seededTip} {
		if got := strings.TrimSpace(runGit(t, path, "rev-parse", "HEAD")); got != tip {
			t.Errorf("%s came back at %s; want its own commit %s", filepath.Base(path), got, tip)
		}
	}

	stranded := worktree("feat-stranded")
	mark := len(app.Log())
	pair.Disconnect()
	awaitOutpostState(app, mark, pair.Host, protocol.OutpostStateLost)
	refreshWorktrees(t, outpost.Client())
	undecided := sweepAwaitState(onOutpost, stranded, func(w protocol.Worktree) bool {
		return strings.Contains(protocol.Deref(w.SweepReason), "home")
	})
	if protocol.Deref(undecided.SweepStatus) != "" {
		t.Errorf("without its home the outpost decided %s (%s); want it undecided", protocol.Deref(undecided.SweepStatus), protocol.Deref(undecided.SweepReason))
	}
	if _, err := os.Stat(stranded); err != nil {
		t.Errorf("the outpost removed a worktree while the home was out of reach: %v", err)
	}
}

func TestTheHomeListsAndKeepsAnOutpostsLeavingWorktreesForTheProfileThatLooks(t *testing.T) {
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	home.Vars = append(home.Vars, "ATTN_WORKTREE_SWEEP_NOTICE_DAYS=3")
	outpost.Vars = append(outpost.Vars, "ATTN_WORKTREE_SWEEP_IDLE_DAYS=0")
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
	sideApp := home.AppOn(string(createProfile(app, "Side").ID))
	shop := newRepo(t, "shop")
	worked := func(by *testworld.Peer, branch string) string {
		t.Helper()
		path := shop + "--" + branch
		created := testworld.Request(by, protocol.CreateWorktreeMessage{
			Cmd: protocol.CmdCreateWorktree, MainRepo: shop, Branch: branch, Path: protocol.Ptr(path), Host: protocol.Ptr(pair.Host),
		}, protocol.EventCreateWorktreeResult, func(r protocol.CreateWorktreeResultMessage) bool { return protocol.Deref(r.Path) == path })
		if !created.Success {
			t.Fatalf("create %s on the outpost: %s", branch, protocol.Deref(created.Error))
		}
		session := home.Spawn(by, fakeagent.Claude, path, func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(pair.Host) })
		takeTurn(by, outpost.LaunchedCarrying(by.Terminal(session)), session)
		commitFile(t, path, branch+".txt", branch+"\n")
		closeSession(t, cli, session, "done for now")
		awaitClosed(by, session)
		return path
	}
	mine, theirs := worked(app, "feat-mine"), worked(sideApp, "feat-theirs")

	onOutpost := outpost.App()
	refreshWorktrees(t, outpost.Client())
	for _, path := range []string{mine, theirs} {
		sweepAwaitState(onOutpost, path, func(w protocol.Worktree) bool { return protocol.Deref(w.SweepStatus) == "leaving" })
	}
	told := cleanupNotices(app)
	if len(told) != 1 || len(told[0].Actions) != 1 || told[0].Actions[0].TargetID != pair.Host {
		t.Fatalf("the home told the user %+v; want one notification whose action names the outpost", told)
	}

	leaving := func(by *testworld.Peer) []string {
		t.Helper()
		listed := worktreesOfMachine(by, pair.Host)
		if !protocol.Deref(listed.Success) {
			t.Fatalf("list the outpost's worktrees: %s", protocol.Deref(listed.Error))
		}
		var paths []string
		for _, w := range listed.WorktreeListResult.Worktrees {
			if protocol.Deref(w.SweepStatus) == "leaving" {
				paths = append(paths, w.Path)
			}
		}
		return paths
	}
	if got := leaving(app); !slices.Equal(got, []string{mine}) {
		t.Errorf("the first profile sees %v leaving on the outpost; want only %s", got, mine)
	}
	if got := leaving(sideApp); !slices.Equal(got, []string{theirs}) {
		t.Errorf("the other profile sees %v leaving on the outpost; want only %s", got, theirs)
	}
	if refused := keepOnMachine(app, pair.Host, theirs, true); protocol.Deref(refused.Success) || !strings.Contains(protocol.Deref(refused.Error), "another profile") {
		t.Errorf("keeping another profile's worktree on the outpost = %+v; want a refusal", refused)
	}
	if kept := keepOnMachine(app, pair.Host, mine, true); !protocol.Deref(kept.Success) || len(kept.Worktrees) != 1 || !protocol.Deref(kept.Worktrees[0].Pinned) {
		t.Fatalf("keeping %s on the outpost = %+v; want it kept", mine, kept)
	}
	if got := leaving(app); len(got) != 0 {
		t.Errorf("after Keep the first profile sees %v leaving; want none", got)
	}
	if undone := keepOnMachine(app, pair.Host, mine, false); !protocol.Deref(undone.Success) {
		t.Fatalf("taking Keep back on the outpost: %s", protocol.Deref(undone.Error))
	}
	if got := leaving(app); !slices.Equal(got, []string{mine}) {
		t.Errorf("after Keep was taken back the first profile sees %v leaving; want %s at once", got, mine)
	}
	if got := leaving(sideApp); !slices.Equal(got, []string{theirs}) {
		t.Errorf("what the first profile did left %v leaving for the other; want %s", got, theirs)
	}

	mark := len(app.Log())
	pair.Disconnect()
	awaitOutpostState(app, mark, pair.Host, protocol.OutpostStateLost)
	if lost := worktreesOfMachine(app, pair.Host); protocol.Deref(lost.Success) || protocol.Deref(lost.Error) == "" {
		t.Errorf("an outpost out of reach listed %+v; want a refusal", lost)
	}
}
