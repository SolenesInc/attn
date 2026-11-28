package daemon_test

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestARetriedOutpostLaunchAdoptsTheWorktreeWhoseAfterHookFailedAndRunsTheHookAgain(t *testing.T) {
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude, fakeagent.Plug))
	outpost.HookWorktreesWithPlug()
	fixHook := outpost.FailPlugWorktreeHook("worktree.after_create", "npm install failed")
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	awaitHarnessOffered(outpost.App(), "plug")
	app := pair.App
	setSetting(t, app, "launch_tile_enabled", "true")
	testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return slices.ContainsFunc(m.Outposts, func(row protocol.OutpostInfo) bool {
			return row.ID == pair.Host && row.Notebook != nil && row.Notebook.State == protocol.OutpostNotebookStateInSync
		})
	})
	repo := newRepo(t, "shop")
	path := filepath.Join(filepath.Dir(repo), "shop--brisk-heron")

	id := uuid.NewString()
	app.Send(protocol.SpawnSessionMessage{
		Cmd: protocol.CmdSpawnSession, ID: protocol.SessionID(id), Agent: string(fakeagent.Claude), Cwd: repo, Host: protocol.Ptr(pair.Host),
		ProfileID: app.SelectedProfile(), Placement: &protocol.SessionPlacement{}, Cols: 100, Rows: 30, Worktree: &protocol.LaunchWorktree{Branch: "brisk-heron"},
	})
	if result := awaitSpawnResult(app, id); result.Success || !strings.Contains(protocol.Deref(result.Error), "npm install failed") {
		t.Fatalf("spawn_result = %s, want the after hook's failure", protocol.Deref(result.Error))
	}
	testworld.AwaitSession(app, id, func(s protocol.Session) bool {
		return strings.Contains(launchShape(s.Launch), " worktree:failed(")
	})

	fixHook()
	if retried := retryLaunch(app, id); !retried.Success {
		t.Fatalf("retry_launch after the hook was fixed = %s, want the launch to adopt its worktree and start", protocol.Deref(retried.Error))
	}
	started := testworld.AwaitSession(app, id, func(s protocol.Session) bool { return s.Launch == nil })
	if started.Directory != path {
		t.Errorf("the retried session runs in %s, want the worktree the first run made at %s", started.Directory, path)
	}
	after := fakeagent.PlugWorktreeHookCall{Surface: "worktree.after_create", MainRepo: repo, Path: path, Branch: "brisk-heron"}
	if calls := outpost.PlugWorktreeHookCalls(); len(calls) != 3 || calls[0].Surface != "worktree.before_create" || calls[1] != after || calls[2] != after {
		t.Errorf("plug's hooks ran %+v, want the before hook once and %+v on the first run and again on the retry", calls, after)
	}
}

func TestAFailedLaunchOnAnOutpostOwesATurnAndStaysRetryableThroughARefusedRetry(t *testing.T) {
	home := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	app := pair.App
	setSetting(t, app, "launch_tile_enabled", "true")
	mark := len(app.Log())
	pair.Disconnect()
	awaitOutpostState(app, mark, pair.Host, protocol.OutpostStateLost)

	cwd := outpost.Path("shop")
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	id := uuid.NewString()
	app.Send(protocol.SpawnSessionMessage{
		Cmd: protocol.CmdSpawnSession, ID: protocol.SessionID(id), Agent: string(fakeagent.Claude), Cwd: cwd, Host: protocol.Ptr(pair.Host),
		ProfileID: app.SelectedProfile(), Placement: &protocol.SessionPlacement{}, Cols: 100, Rows: 30,
	})
	if result := awaitSpawnResult(app, id); result.Success {
		t.Fatalf("spawn_result = %+v, want the unreachable outpost's failure", result)
	}
	failedAtMachine := func(s protocol.Session) bool {
		return strings.HasPrefix(launchShape(s.Launch), "machine:failed") && protocol.Deref(s.TurnOwed)
	}
	testworld.AwaitSession(app, id, failedAtMachine)

	setSetting(t, app, "outposts_enabled", "false")
	if retried := retryLaunch(app, id); retried.Success {
		t.Fatalf("retry_launch with outposts off = %+v, want a refusal", retried)
	}
	testworld.AwaitSession(app, id, failedAtMachine)

	setSetting(t, app, "outposts_enabled", "true")
	mark = len(app.Log())
	pair.Reconnect()
	stopRetries := home.FireTimers(bridge.RetryTimer)
	awaitOutpostState(app, mark, pair.Host, protocol.OutpostStateConnected)
	stopRetries()
	testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
		return slices.ContainsFunc(m.Outposts, func(row protocol.OutpostInfo) bool {
			return row.ID == pair.Host && row.Notebook != nil && row.Notebook.State == protocol.OutpostNotebookStateInSync
		})
	})
	if retried := retryLaunch(app, id); !retried.Success {
		t.Fatalf("retry_launch with the outpost back = %s, want its terminal started", protocol.Deref(retried.Error))
	}
	testworld.AwaitSession(app, id, func(s protocol.Session) bool { return s.Launch == nil && !protocol.Deref(s.TurnOwed) })
}
