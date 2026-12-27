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
	setSetting(t, home.App(), "idle_worktree_cleanup_enabled", "true")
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
		closeSession(t, cli, id, "done for now")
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
