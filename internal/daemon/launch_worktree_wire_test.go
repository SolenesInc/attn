package daemon_test

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func sendWorktreeSpawn(app *testworld.Peer, agent, repo string, worktree protocol.LaunchWorktree) string {
	id := uuid.NewString()
	app.Send(protocol.SpawnSessionMessage{
		Cmd: protocol.CmdSpawnSession, ID: protocol.SessionID(id), Agent: agent, Cwd: repo,
		ProfileID: app.SelectedProfile(), Placement: &protocol.SessionPlacement{}, Cols: 100, Rows: 30, Worktree: &worktree,
	})
	return id
}

func launchKinds(launch *protocol.SessionLaunch) []string {
	var kinds []string
	for _, step := range launch.Steps {
		kinds = append(kinds, string(step.Kind))
	}
	return kinds
}

func launchLabels(launch *protocol.SessionLaunch) []string {
	var labels []string
	for _, step := range launch.Steps {
		labels = append(labels, step.Label)
	}
	return labels
}

func TestASpawnWithAWorktreeMakesItInStepsAndStartsTheSessionThere(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := launchTilesOn(t, w)
	repo := newRepo(t, "shop")
	path := filepath.Join(filepath.Dir(repo), "shop--brisk-heron")
	first := connectPlugin(t, w, "first-setup", "worktree.before_create")
	second := connectPlugin(t, w, "second-setup", "worktree.before_create")
	deps := connectPlugin(t, w, "deps", "worktree.after_create")

	id := sendWorktreeSpawn(app, string(fakeagent.Claude), repo, protocol.LaunchWorktree{Branch: "brisk-heron"})
	registered := testworld.Await(app, protocol.EventSessionRegistered, func(m protocol.SessionRegisteredMessage) bool { return string(m.Session.ID) == id })
	if kinds := launchKinds(registered.Session.Launch); !slices.Equal(kinds, []string{"harness", "repository", "worktree_hook", "worktree_hook", "worktree", "worktree_hook", "terminal"}) {
		t.Errorf("the placed launch's steps = %v, want harness, repository, one step per hook handler around the worktree, then terminal", kinds)
	}
	wantLabels := []string{"Check Claude Code", "Read shop", "Run first-setup before creating the worktree", "Run second-setup before creating the worktree", "Create worktree brisk-heron", "Run deps after creating the worktree", "Start Claude Code"}
	if labels := launchLabels(registered.Session.Launch); !slices.Equal(labels, wantLabels) {
		t.Errorf("step labels = %q, want %q", labels, wantLabels)
	}

	var asked pluginWorktreeCreate
	call := first.expect("worktree.before_create", &asked)
	if asked != (pluginWorktreeCreate{MainRepo: repo, Branch: "brisk-heron", StartingFrom: "main"}) {
		t.Errorf("the first before hook was asked %+v, want brisk-heron of %s from main, the default the repository step read", asked, repo)
	}
	testworld.AwaitSession(app, id, func(s protocol.Session) bool {
		return launchShape(s.Launch) == "harness:done repository:done worktree_hook:running worktree_hook:pending worktree:pending worktree_hook:pending terminal:pending"
	})
	first.answer(call, map[string]any{})
	second.answer(second.expect("worktree.before_create", nil), map[string]any{})

	var created pluginWorktreeCreated
	call = deps.expect("worktree.after_create", &created)
	if created != (pluginWorktreeCreated{MainRepo: repo, Path: path, Branch: "brisk-heron"}) {
		t.Errorf("the after hook was told %+v, want %s on brisk-heron", created, path)
	}
	deps.answer(call, map[string]any{})

	if result := awaitSpawnResult(app, id); !result.Success {
		t.Fatalf("spawn_result = %+v, want the session started", result)
	}
	started := testworld.AwaitSession(app, id, func(s protocol.Session) bool { return s.Launch == nil })
	if started.Directory != path || started.Label != "shop--brisk-heron" {
		t.Errorf("the started session is %q in %s, want shop--brisk-heron in its worktree %s", started.Label, started.Directory, path)
	}
	if run := w.Launched(id); run.Cwd != path {
		t.Errorf("Claude Code started in %s, want the new worktree %s", run.Cwd, path)
	}
}

func TestAWorktreeSpawnWithTheLaunchTileOffStartsTheSessionInTheWorktree(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	repo := newRepo(t, "shop")
	path := filepath.Join(filepath.Dir(repo), "shop--brisk-heron")

	id := sendWorktreeSpawn(app, string(fakeagent.Claude), repo, protocol.LaunchWorktree{Branch: "brisk-heron"})
	if result := awaitSpawnResult(app, id); !result.Success {
		t.Fatalf("spawn_result = %+v, want the session started", result)
	}
	started := testworld.AwaitSession(app, id, func(s protocol.Session) bool { return s.Directory != "" })
	if started.Directory != path || started.Label != "shop--brisk-heron" {
		t.Errorf("the started session is %q in %s, want shop--brisk-heron in its worktree %s", started.Label, started.Directory, path)
	}
	if run := w.Launched(id); run.Cwd != path {
		t.Errorf("Claude Code started in %s, want the new worktree %s", run.Cwd, path)
	}
}

func TestRetryAfterAFailedWorktreeHookRunsThatHookAgainAndStartsTheSession(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := launchTilesOn(t, w)
	repo := newRepo(t, "shop")
	path := filepath.Join(filepath.Dir(repo), "shop--brisk-heron")
	setup := connectPlugin(t, w, "setup", "worktree.before_create")
	deps := connectPlugin(t, w, "deps", "worktree.after_create")

	id := sendWorktreeSpawn(app, string(fakeagent.Claude), repo, protocol.LaunchWorktree{Branch: "brisk-heron"})
	setup.answer(setup.expect("worktree.before_create", nil), map[string]any{})
	deps.fail(deps.expect("worktree.after_create", nil), "npm install failed")
	if result := awaitSpawnResult(app, id); result.Success || !strings.Contains(protocol.Deref(result.Error), "npm install failed") {
		t.Fatalf("spawn_result = %+v, want the after hook's failure", result)
	}
	failed := testworld.AwaitSession(app, id, func(s protocol.Session) bool {
		return strings.HasPrefix(launchShape(s.Launch), "harness:done repository:done worktree_hook:done worktree:done worktree_hook:failed(") &&
			strings.HasSuffix(launchShape(s.Launch), " terminal:pending")
	})

	requestID := uuid.NewString()
	app.Send(protocol.RetryLaunchMessage{Cmd: protocol.CmdRetryLaunch, RequestID: requestID, SessionID: protocol.SessionID(id)})
	var created pluginWorktreeCreated
	call := deps.expect("worktree.after_create", &created)
	if created != (pluginWorktreeCreated{MainRepo: repo, Path: path, Branch: "brisk-heron"}) {
		t.Errorf("the retried after hook was told %+v, want the worktree the first run made at %s", created, path)
	}
	rerun := testworld.AwaitSession(app, id, func(s protocol.Session) bool {
		return launchShape(s.Launch) == "harness:done repository:done worktree_hook:done worktree:done worktree_hook:running terminal:pending"
	})
	for i := range 4 {
		before, after := failed.Launch.Steps[i], rerun.Launch.Steps[i]
		if protocol.Deref(before.FinishedAt) != protocol.Deref(after.FinishedAt) {
			t.Errorf("retry ran step %q again (finished %s, then %s); want only the failed hook and the steps after it", after.Label, protocol.Deref(before.FinishedAt), protocol.Deref(after.FinishedAt))
		}
	}
	deps.answer(call, map[string]any{})

	if retried := testworld.Await(app, protocol.EventRetryLaunchResult, func(r protocol.RetryLaunchResultMessage) bool { return r.RequestID == requestID }); !retried.Success {
		t.Fatalf("retry_launch = %+v, want the session started", retried)
	}
	if run := w.Launched(id); run.Cwd != path {
		t.Errorf("the retried launch started Claude Code in %s, want the worktree %s", run.Cwd, path)
	}
}

func TestAFailedWorktreeLaunchShowsTheFolderAndWorktreeItsSpawnAskedFor(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := launchTilesOn(t, w)
	repo := newRepo(t, "shop")
	deps := connectPlugin(t, w, "deps", "worktree.after_create")

	asked := protocol.LaunchWorktree{Branch: "brisk-heron", StartingFrom: protocol.Ptr("main")}
	id := sendWorktreeSpawn(app, string(fakeagent.Claude), repo, asked)
	deps.fail(deps.expect("worktree.after_create", nil), "npm install failed")
	failed := testworld.AwaitSession(app, id, func(s protocol.Session) bool {
		return strings.Contains(launchShape(s.Launch), "worktree_hook:failed(")
	})

	if failed.Directory == repo {
		t.Fatalf("the session is still in %s; want it moved into its worktree before the after hook", repo)
	}
	if got := protocol.Deref(failed.Launch.Cwd); got != repo {
		t.Errorf("launch.cwd = %q, want the repository the spawn named, %s", got, repo)
	}
	if got := failed.Launch.Worktree; got == nil || got.Branch != asked.Branch || protocol.Deref(got.StartingFrom) != "main" {
		t.Errorf("launch.worktree = %+v, want the spawn's %+v", got, asked)
	}
}

func TestAStartThatFailsAfterMakingItsWorktreeLeavesNoneBehindWithTheLaunchTileOff(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	repo := newRepo(t, "shop")
	path := filepath.Join(filepath.Dir(repo), "shop--brisk-heron")
	deps := connectPlugin(t, w, "deps", "worktree.after_create")

	failed := sendWorktreeSpawn(app, string(fakeagent.Claude), repo, protocol.LaunchWorktree{Branch: "brisk-heron"})
	deps.fail(deps.expect("worktree.after_create", nil), "npm install failed")
	if result := awaitSpawnResult(app, failed); result.Success {
		t.Fatalf("spawn_result = %+v, want the after hook's failure", result)
	}

	again := sendWorktreeSpawn(app, string(fakeagent.Claude), repo, protocol.LaunchWorktree{Branch: "brisk-heron"})
	deps.answer(deps.expect("worktree.after_create", nil), map[string]any{})
	if result := awaitSpawnResult(app, again); !result.Success {
		t.Fatalf("starting brisk-heron again = %+v, want it started in a fresh worktree", result)
	}
	if run := w.Launched(again); run.Cwd != path {
		t.Errorf("Claude Code started in %s, want %s", run.Cwd, path)
	}
}

func TestClosingAFailedWorktreeLaunchLetsTheSameBranchStartAgain(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := launchTilesOn(t, w)
	repo := newRepo(t, "shop")
	path := filepath.Join(filepath.Dir(repo), "shop--brisk-heron")
	deps := connectPlugin(t, w, "deps", "worktree.after_create")

	failed := sendWorktreeSpawn(app, string(fakeagent.Claude), repo, protocol.LaunchWorktree{Branch: "brisk-heron"})
	deps.fail(deps.expect("worktree.after_create", nil), "npm install failed")
	awaitSpawnResult(app, failed)
	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(failed)})
	testworld.Await(app, protocol.EventSessionUnregistered, func(m protocol.SessionUnregisteredMessage) bool { return string(m.Session.ID) == failed })

	again := sendWorktreeSpawn(app, string(fakeagent.Claude), repo, protocol.LaunchWorktree{Branch: "brisk-heron"})
	deps.answer(deps.expect("worktree.after_create", nil), map[string]any{})
	if result := awaitSpawnResult(app, again); !result.Success {
		t.Fatalf("starting brisk-heron again = %+v, want it started in a fresh worktree", result)
	}
	if run := w.Launched(again); run.Cwd != path {
		t.Errorf("Claude Code started in %s, want %s", run.Cwd, path)
	}
}

func TestADroppedWorktreeLaunchKeepsItsWorktreeAndBranchWhenTheWorktreeHoldsChanges(t *testing.T) {
	for _, drop := range []struct {
		name       string
		launchTile bool
	}{
		{name: "its start failed with the launch tile off"},
		{name: "its failed launch tile was closed", launchTile: true},
	} {
		t.Run(drop.name, func(t *testing.T) {
			w := newWorld(t, fakeagent.Claude)
			app := w.App()
			if drop.launchTile {
				setSetting(t, app, "launch_tile_enabled", "true")
			}
			repo := newRepo(t, "shop")
			path := filepath.Join(filepath.Dir(repo), "shop--brisk-heron")
			deps := connectPlugin(t, w, "deps", "worktree.after_create")

			failed := sendWorktreeSpawn(app, string(fakeagent.Claude), repo, protocol.LaunchWorktree{Branch: "brisk-heron"})
			hook := deps.expect("worktree.after_create", nil)
			work := map[string]string{"README.md": "shop, half edited\n", "notes.txt": "not yet added\n"}
			for name, body := range work {
				if err := os.WriteFile(filepath.Join(path, name), []byte(body), 0o644); err != nil {
					t.Fatal(err)
				}
			}
			deps.fail(hook, "npm install failed")
			awaitSpawnResult(app, failed)
			if drop.launchTile {
				app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(failed)})
				testworld.Await(app, protocol.EventSessionUnregistered, func(m protocol.SessionUnregisteredMessage) bool { return string(m.Session.ID) == failed })
			}

			for name, body := range work {
				if kept, err := os.ReadFile(filepath.Join(path, name)); err != nil || string(kept) != body {
					t.Errorf("%s in the dropped launch's worktree = %q, %v; want %q kept", name, kept, err, body)
				}
			}
			if branch := strings.TrimSpace(runGit(t, path, "branch", "--show-current")); branch != "brisk-heron" {
				t.Errorf("the kept worktree at %s is on %q, want brisk-heron", path, branch)
			}
			if !strings.Contains(runGit(t, repo, "worktree", "list", "--porcelain"), "worktree "+path+"\n") {
				t.Errorf("git no longer lists the kept worktree %s", path)
			}
		})
	}
}

func TestClosingAFailedWorktreeLaunchKeepsTheWorktreeASessionStartedIn(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := launchTilesOn(t, w)
	repo := newRepo(t, "shop")
	path := filepath.Join(filepath.Dir(repo), "shop--brisk-heron")
	deps := connectPlugin(t, w, "deps", "worktree.after_create")

	failed := sendWorktreeSpawn(app, string(fakeagent.Claude), repo, protocol.LaunchWorktree{Branch: "brisk-heron"})
	deps.fail(deps.expect("worktree.after_create", nil), "npm install failed")
	awaitSpawnResult(app, failed)
	there := sendSpawn(t, app, fakeagent.Claude, path)
	if result := awaitSpawnResult(app, there); !result.Success {
		t.Fatalf("starting in the failed launch's worktree = %+v, want it started", result)
	}
	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(failed)})
	testworld.Await(app, protocol.EventSessionUnregistered, func(m protocol.SessionUnregisteredMessage) bool { return string(m.Session.ID) == failed })

	if branch := strings.TrimSpace(runGit(t, path, "branch", "--show-current")); branch != "brisk-heron" {
		t.Errorf("the worktree at %s is on %q, want brisk-heron kept for the session in it", path, branch)
	}
}

func TestRetryAfterAWorktreeProviderFailedPastItsCheckoutTakesTheWorktreeItMade(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := launchTilesOn(t, w)
	repo := newRepo(t, "shop")
	path := filepath.Join(filepath.Dir(repo), "checkouts", "brisk-heron")
	provider := connectPlugin(t, w, "checkouts", "worktree.create")

	id := sendWorktreeSpawn(app, string(fakeagent.Claude), repo, protocol.LaunchWorktree{Branch: "brisk-heron"})
	var asked pluginWorktreeCreate
	call := provider.expect("worktree.create", &asked)
	runGit(t, repo, "worktree", "add", "-q", "-b", asked.Branch, path, asked.StartingFrom)
	provider.fail(call, "install the toolchain: disk full")
	if result := awaitSpawnResult(app, id); result.Success {
		t.Fatalf("spawn_result = %+v, want the provider's failure", result)
	}

	requestID := uuid.NewString()
	app.Send(protocol.RetryLaunchMessage{Cmd: protocol.CmdRetryLaunch, RequestID: requestID, SessionID: protocol.SessionID(id)})
	provider.answer(provider.expect("worktree.create", nil), pluginWorktreeAnswer{Status: "handled", Path: path, Branch: "brisk-heron"})
	if retried := testworld.Await(app, protocol.EventRetryLaunchResult, func(r protocol.RetryLaunchResultMessage) bool { return r.RequestID == requestID }); !retried.Success {
		t.Fatalf("retry_launch = %+v, want the launch to take the worktree the provider made on the first run", retried)
	}
	if run := w.Launched(id); run.Cwd != path {
		t.Errorf("Claude Code started in %s, want the provider's worktree %s", run.Cwd, path)
	}
}

func TestAnOwnedCheckoutOfARemoteBranchIsClaimedOnItsLocalBranch(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	repo := newRepo(t, "shop")
	pluginWorktreeOrigin(t, repo, "feature/remote")
	path := filepath.Join(filepath.Dir(repo), "shop--feature-remote")

	result := testworld.Request(app, protocol.CreateWorktreeFromBranchMessage{
		Cmd: protocol.CmdCreateWorktreeFromBranch, MainRepo: repo, Branch: "origin/feature/remote",
		Owner: &protocol.DelegationWorktreeOwner{Token: uuid.NewString()},
	}, protocol.EventCreateWorktreeResult, func(protocol.CreateWorktreeResultMessage) bool { return true })
	if !result.Success || protocol.Deref(result.Path) != path {
		t.Fatalf("an owned checkout of origin/feature/remote = %s (%s), want it on feature/remote at %s", protocol.Deref(result.Path), protocol.Deref(result.Error), path)
	}
}

func TestAnOwnedCreateRetriedAfterItsAfterHookFailedAdoptsTheCheckoutAndRunsTheHookAgain(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	repo := newRepo(t, "shop")
	path := filepath.Join(filepath.Dir(repo), "shop--feat-hooked")
	deps := connectPlugin(t, w, "deps", "worktree.after_create")
	token := uuid.NewString()
	create := func(recovering bool) {
		app.Send(protocol.CreateWorktreeMessage{
			Cmd: protocol.CmdCreateWorktree, MainRepo: repo, Branch: "feat/hooked",
			Owner: &protocol.DelegationWorktreeOwner{Token: token, Recovering: recovering},
		})
	}

	create(false)
	deps.fail(deps.expect("worktree.after_create", nil), "npm install failed")
	failed := testworld.Await(app, protocol.EventCreateWorktreeResult, func(protocol.CreateWorktreeResultMessage) bool { return true })
	if failed.Success || protocol.Deref(failed.Path) != path || !strings.Contains(protocol.Deref(failed.Error), "npm install failed") {
		t.Fatalf("create answered %+v, want the checkout at %s with the after hook's failure", failed, path)
	}

	create(true)
	var created pluginWorktreeCreated
	call := deps.expect("worktree.after_create", &created)
	if created != (pluginWorktreeCreated{MainRepo: repo, Path: path, Branch: "feat/hooked"}) {
		t.Errorf("the retried after hook was told %+v, want the checkout the first run made at %s", created, path)
	}
	deps.answer(call, map[string]any{})
	retried := testworld.Await(app, protocol.EventCreateWorktreeResult, func(protocol.CreateWorktreeResultMessage) bool { return true })
	if !retried.Success || protocol.Deref(retried.Path) != path {
		t.Fatalf("the retried create answered %+v (%s), want the adopted checkout at %s", retried, protocol.Deref(retried.Error), path)
	}
}

func TestAnOwnedCreateRetriedAfterItsAfterHookFailedTakesItsProvidersCheckoutAndNoOtherOwnerDoes(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	repo := newRepo(t, "shop")
	path := filepath.Join(filepath.Dir(repo), "checkouts", "feat-hooked")
	provider := connectPlugin(t, w, "checkouts", "worktree.create")
	deps := connectPlugin(t, w, "deps", "worktree.after_create")
	owner, other := uuid.NewString(), uuid.NewString()
	create := func(token string, recovering bool) {
		app.Send(protocol.CreateWorktreeMessage{
			Cmd: protocol.CmdCreateWorktree, MainRepo: repo, Branch: "feat/hooked",
			Owner: &protocol.DelegationWorktreeOwner{Token: token, Recovering: recovering},
		})
		var asked pluginWorktreeCreate
		id := provider.expect("worktree.create", &asked)
		if !recovering {
			runGit(t, repo, "worktree", "add", "-q", "-b", asked.Branch, path, "HEAD")
		}
		provider.answer(id, pluginWorktreeAnswer{Status: "handled", Path: path, Branch: asked.Branch})
	}
	result := func() protocol.CreateWorktreeResultMessage {
		return testworld.Await(app, protocol.EventCreateWorktreeResult, func(protocol.CreateWorktreeResultMessage) bool { return true })
	}

	create(owner, false)
	deps.fail(deps.expect("worktree.after_create", nil), "npm install failed")
	if failed := result(); failed.Success || protocol.Deref(failed.Path) != path {
		t.Fatalf("create answered %+v (%s), want the provider's checkout at %s with the after hook's failure", failed, protocol.Deref(failed.Error), path)
	}

	create(other, true)
	if refused := result(); refused.Success || !strings.Contains(protocol.Deref(refused.Error), "ownership cannot be proven") {
		t.Errorf("a recovering create by another owner answered %+v (%s), want the checkout refused as not its own", refused, protocol.Deref(refused.Error))
	}

	create(owner, true)
	var created pluginWorktreeCreated
	call := deps.expect("worktree.after_create", &created)
	if created != (pluginWorktreeCreated{MainRepo: repo, Path: path, Branch: "feat/hooked"}) {
		t.Errorf("the retried after hook was told %+v, want the provider's checkout at %s", created, path)
	}
	deps.answer(call, map[string]any{})
	if retried := result(); !retried.Success || protocol.Deref(retried.Path) != path {
		t.Fatalf("the retried create answered %+v (%s), want the provider's checkout at %s", retried, protocol.Deref(retried.Error), path)
	}
}

func TestAnOwnedCreateNeverClaimsACheckoutOnAnotherBranchOrPath(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	repo := newRepo(t, "shop")
	root := filepath.Dir(repo)
	provider := connectPlugin(t, w, "checkouts", "worktree.create")

	for _, row := range []struct {
		name, branch, requested, made, madeBranch string
	}{
		{name: "another branch", branch: "feat/asked", made: filepath.Join(root, "other-branch"), madeBranch: "feat/other"},
		{name: "another path", branch: "feat/moved", requested: filepath.Join(root, "asked-path"), made: filepath.Join(root, "other-path"), madeBranch: "feat/moved"},
	} {
		token := uuid.NewString()
		msg := protocol.CreateWorktreeMessage{
			Cmd: protocol.CmdCreateWorktree, MainRepo: repo, Branch: row.branch,
			Owner: &protocol.DelegationWorktreeOwner{Token: token},
		}
		if row.requested != "" {
			msg.Path = protocol.Ptr(row.requested)
		}
		app.Send(msg)
		id := provider.expect("worktree.create", nil)
		runGit(t, repo, "worktree", "add", "-q", "-b", row.madeBranch, row.made)
		provider.answer(id, pluginWorktreeAnswer{Status: "handled", Path: row.made, Branch: row.madeBranch})

		refused := testworld.Await(app, protocol.EventCreateWorktreeResult, func(protocol.CreateWorktreeResultMessage) bool { return true })
		if refused.Success || !strings.Contains(protocol.Deref(refused.Error), "checkout was left in place") {
			t.Errorf("%s: create answered %+v (%s), want a refusal that leaves the checkout in place", row.name, refused, protocol.Deref(refused.Error))
		}
		if branch, listed := pluginWorktreeListedOn(app, repo, row.made); !listed || branch != row.madeBranch {
			t.Errorf("%s: the app lists %s on %q (listed %v), want the provider's checkout kept on %s", row.name, row.made, branch, listed, row.madeBranch)
		}

		app.Send(protocol.CreateWorktreeMessage{
			Cmd: protocol.CmdCreateWorktree, MainRepo: repo, Branch: row.madeBranch, Path: protocol.Ptr(row.made),
			Owner: &protocol.DelegationWorktreeOwner{Token: token, Recovering: true},
		})
		unclaimed := testworld.Await(app, protocol.EventCreateWorktreeResult, func(protocol.CreateWorktreeResultMessage) bool { return true })
		if unclaimed.Success || !strings.Contains(protocol.Deref(unclaimed.Error), "ownership cannot be proven") {
			t.Errorf("%s: a recovering create by the same owner at %s answered %+v (%s), want it refused because the refused checkout was never claimed", row.name, row.made, unclaimed, protocol.Deref(unclaimed.Error))
		}
	}
}

func TestAWorktreeStepThatRunsPastThirtySecondsCompletes(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app := launchTilesOn(t, w)
		repo := newRepo(t, "shop")
		path := filepath.Join(filepath.Dir(repo), "shop--slow-checkout")
		provider := connectPlugin(t, w, "slow-checkout", "worktree.create")

		id := sendWorktreeSpawn(app, protocol.AgentShellValue, repo, protocol.LaunchWorktree{Branch: "slow-checkout"})
		var asked pluginWorktreeCreate
		call := provider.expect("worktree.create", &asked)
		w.elapse(45 * time.Second)
		runGit(t, repo, "worktree", "add", "-q", "-b", asked.Branch, path, asked.StartingFrom)
		provider.answer(call, pluginWorktreeAnswer{Status: "handled", Path: path, Branch: asked.Branch})

		done := testworld.AwaitSession(app, id, func(s protocol.Session) bool {
			return launchShape(s.Launch) == "repository:done worktree:done terminal:running"
		})
		step := done.Launch.Steps[1]
		started, _ := time.Parse(time.RFC3339Nano, protocol.Deref(step.StartedAt))
		finished, _ := time.Parse(time.RFC3339Nano, protocol.Deref(step.FinishedAt))
		if took := finished.Sub(started); took < 45*time.Second {
			t.Errorf("the worktree step took %s, want the provider's 45 s", took)
		}
		if result := awaitSpawnResult(app, id); !result.Success {
			t.Fatalf("spawn_result = %+v, want the shell started once the 45 s checkout ends", result)
		}
	})
}
