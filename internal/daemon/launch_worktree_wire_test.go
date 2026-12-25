package daemon_test

import (
	"os"
	"os/exec"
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

func sendWorktreeSpawn(app *testworld.Peer, agent, repo string, worktree protocol.LaunchWorktree, opts ...func(*protocol.SpawnSessionMessage)) string {
	id := uuid.NewString()
	msg := protocol.SpawnSessionMessage{
		Cmd: protocol.CmdSpawnSession, ID: protocol.SessionID(id), Agent: agent, Cwd: repo,
		ProfileID: app.SelectedProfile(), Placement: &protocol.SessionPlacement{}, Cols: 100, Rows: 30, Worktree: &worktree,
	}
	for _, opt := range opts {
		opt(&msg)
	}
	app.Send(msg)
	return id
}

// sendPullRequestSpawn opens branch of the repository at cloneURL in checkout as the pull request
// picker does with the resolver off: cloning or fetching it first.
func sendPullRequestSpawn(app *testworld.Peer, checkout, cloneURL, branch string) string {
	return sendWorktreeSpawn(app, string(fakeagent.Claude), checkout, protocol.LaunchWorktree{
		Branch: "origin/" + branch, Existing: protocol.Ptr(true), CloneURL: protocol.Ptr(cloneURL),
	})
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
	app := w.App()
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

func TestRetryAfterAFailedWorktreeHookRunsThatHookAgainAndStartsTheSession(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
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

	mark := len(app.Log())
	requestID := uuid.NewString()
	app.Send(protocol.RetryLaunchMessage{Cmd: protocol.CmdRetryLaunch, RequestID: requestID, SessionID: protocol.SessionID(id)})
	var created pluginWorktreeCreated
	call := deps.expect("worktree.after_create", &created)
	if created != (pluginWorktreeCreated{MainRepo: repo, Path: path, Branch: "brisk-heron"}) {
		t.Errorf("the retried after hook was told %+v, want the worktree the first run made at %s", created, path)
	}
	rerun := testworld.AwaitSessionSince(app, mark, id, func(s protocol.Session) bool {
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

func TestRetryOfAnExistingBranchCheckoutAfterAFailedAfterHookRunsTheHookAgainAndKeepsOwnership(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	repo := newRepo(t, "shop")
	pluginWorktreeOrigin(t, repo, "feature/remote")
	path := filepath.Join(filepath.Dir(repo), "shop--feature-remote")
	deps := connectPlugin(t, w, "deps", "worktree.after_create")

	id := sendWorktreeSpawn(app, string(fakeagent.Claude), repo, protocol.LaunchWorktree{Branch: "origin/feature/remote", Existing: protocol.Ptr(true)})
	deps.fail(deps.expect("worktree.after_create", nil), "npm install failed")
	if result := awaitSpawnResult(app, id); result.Success {
		t.Fatalf("spawn_result = %+v, want the after hook's failure", result)
	}
	failed := testworld.AwaitSession(app, id, func(s protocol.Session) bool {
		return strings.Contains(launchShape(s.Launch), "worktree_hook:failed(")
	})
	if made := protocol.Deref(failed.Launch.MadeWorktree); made != path {
		t.Fatalf("the failed checkout names %q as MadeWorktree, want %s", made, path)
	}

	mark := len(app.Log())
	requestID := uuid.NewString()
	app.Send(protocol.RetryLaunchMessage{Cmd: protocol.CmdRetryLaunch, RequestID: requestID, SessionID: protocol.SessionID(id)})
	var created pluginWorktreeCreated
	call := deps.expect("worktree.after_create", &created)
	if created != (pluginWorktreeCreated{MainRepo: repo, Path: path, Branch: "feature/remote"}) {
		t.Errorf("the retried after hook was told %+v, want %s on feature/remote", created, path)
	}
	rerun := testworld.AwaitSessionSince(app, mark, id, func(s protocol.Session) bool {
		return launchShape(s.Launch) == "harness:done repository:done worktree:done worktree_hook:running terminal:pending"
	})
	for i := range 3 {
		before, after := failed.Launch.Steps[i], rerun.Launch.Steps[i]
		if before.Label != after.Label || protocol.Deref(before.FinishedAt) != protocol.Deref(after.FinishedAt) {
			t.Errorf("retry changed step %d from %q (%s) to %q (%s), want it adopted unchanged", i, before.Label, protocol.Deref(before.FinishedAt), after.Label, protocol.Deref(after.FinishedAt))
		}
	}
	deps.fail(call, "still broken")
	if retried := testworld.Await(app, protocol.EventRetryLaunchResult, func(r protocol.RetryLaunchResultMessage) bool { return r.RequestID == requestID }); retried.Success {
		t.Fatalf("retry_launch = %+v, want the after hook's failure", retried)
	}
	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(id)})
	testworld.Await(app, protocol.EventSessionUnregistered, func(m protocol.SessionUnregisteredMessage) bool { return string(m.Session.ID) == id })

	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Errorf("closing the retried existing-branch launch left its worktree at %s (%v), want it removed", path, err)
	}
}

func TestARetryWithAnotherHarnessGoesOnInTheWorktreeTheLaunchMadeAndRunsItsFailedHookAgain(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Plug)
	app := w.App()
	awaitTerminalOffered(app, "plug")
	repo := newRepo(t, "shop")
	path := filepath.Join(filepath.Dir(repo), "shop--brisk-heron")
	deps := connectPlugin(t, w, "deps", "worktree.after_create")

	id := sendWorktreeSpawn(app, string(fakeagent.Claude), repo, protocol.LaunchWorktree{Branch: "brisk-heron"})
	deps.fail(deps.expect("worktree.after_create", nil), "npm install failed")
	awaitSpawnResult(app, id)
	failed := testworld.AwaitSession(app, id, func(s protocol.Session) bool { return strings.Contains(launchShape(s.Launch), "worktree_hook:failed(") })
	repoStep := failed.Launch.Steps[slices.IndexFunc(failed.Launch.Steps, func(s protocol.LaunchStep) bool { return s.Kind == protocol.LaunchStepKindRepository })]
	made := failed.Launch.Steps[slices.IndexFunc(failed.Launch.Steps, func(s protocol.LaunchStep) bool { return s.Kind == protocol.LaunchStepKindWorktree })]

	mark := len(app.Log())
	requestID := uuid.NewString()
	app.Send(protocol.RetryLaunchMessage{Cmd: protocol.CmdRetryLaunch, RequestID: requestID, SessionID: protocol.SessionID(id), Choices: &protocol.LaunchChoices{Agent: string(fakeagent.Plug)}})
	var created pluginWorktreeCreated
	call := deps.expect("worktree.after_create", &created)
	if created.Path != path {
		t.Errorf("the hook ran again in %s, want the worktree the first run made at %s", created.Path, path)
	}
	rerun := testworld.AwaitSessionSince(app, mark, id, func(s protocol.Session) bool {
		return launchShape(s.Launch) == "repository:done worktree:done worktree_hook:running terminal:pending"
	})
	if rerun.Agent != string(fakeagent.Plug) {
		t.Errorf("the session runs again as %q, want plug", rerun.Agent)
	}
	if again := rerun.Launch.Steps[0]; protocol.Deref(again.FinishedAt) != protocol.Deref(repoStep.FinishedAt) {
		t.Errorf("the repository step ran again (finished %s, then %s), want it kept from the first run", protocol.Deref(repoStep.FinishedAt), protocol.Deref(again.FinishedAt))
	}
	if again := rerun.Launch.Steps[1]; protocol.Deref(again.FinishedAt) != protocol.Deref(made.FinishedAt) {
		t.Errorf("the worktree step ran again (finished %s, then %s), want the worktree the first run made kept", protocol.Deref(made.FinishedAt), protocol.Deref(again.FinishedAt))
	}
	deps.answer(call, map[string]any{})

	if retried := testworld.Await(app, protocol.EventRetryLaunchResult, func(r protocol.RetryLaunchResultMessage) bool { return r.RequestID == requestID }); !retried.Success {
		t.Fatalf("retry_launch with plug = %+v, want the session started", retried)
	}
	if run := w.Launched(id); run.Cwd != path {
		t.Errorf("plug started in %s, want the worktree %s", run.Cwd, path)
	}
}

func TestARetryWithAHarnessThatHasNoAdapterForTheSessionsKindIsRefusedAndLeavesTheFailedLaunchAsItWas(t *testing.T) {
	for _, c := range []struct {
		retried fakeagent.Harness
		kind    protocol.SessionKind
	}{
		{fakeagent.Agy, protocol.SessionKindTerminal},
		{fakeagent.Plug, protocol.SessionKindChat},
	} {
		t.Run(string(c.kind), func(t *testing.T) {
			w := newWorld(t, fakeagent.Claude, c.retried)
			app := w.App()
			setSetting(t, app, "chat_agents_enabled", "true")
			repo := newRepo(t, "shop")
			deps := connectPlugin(t, w, "deps", "worktree.after_create")

			id := sendWorktreeSpawn(app, string(fakeagent.Claude), repo, protocol.LaunchWorktree{Branch: "brisk-heron"}, func(m *protocol.SpawnSessionMessage) { m.Kind = protocol.Ptr(c.kind) })
			deps.fail(deps.expect("worktree.after_create", nil), "npm install failed")
			awaitSpawnResult(app, id)
			testworld.AwaitSession(app, id, func(s protocol.Session) bool { return strings.Contains(launchShape(s.Launch), "worktree_hook:failed(") })

			requestID := uuid.NewString()
			refused := testworld.Request(app, protocol.RetryLaunchMessage{Cmd: protocol.CmdRetryLaunch, RequestID: requestID, SessionID: protocol.SessionID(id), Choices: &protocol.LaunchChoices{Agent: string(c.retried)}},
				protocol.EventRetryLaunchResult, func(r protocol.RetryLaunchResultMessage) bool { return r.RequestID == requestID })
			if refused.Success || !strings.Contains(protocol.Deref(refused.Error), "does not run in a "+string(c.kind)+" session") {
				t.Fatalf("retry_launch of a %s session with %s = %q, want a refusal that names the session's kind", c.kind, c.retried, protocol.Deref(refused.Error))
			}
			after := queriedSession(t, w.Client(), id)
			if after.Agent != string(fakeagent.Claude) || after.Kind != c.kind || !strings.Contains(launchShape(after.Launch), "worktree_hook:failed(") {
				t.Fatalf("after the refused retry the session is %s, kind %s, launch %s; want claude, %s and the failed launch it had", after.Agent, after.Kind, launchShape(after.Launch), c.kind)
			}
		})
	}
}

func TestAFailedWorktreeLaunchShowsTheFolderAndWorktreeItsSpawnAskedFor(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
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

func TestClosingAFailedWorktreeLaunchRemovesItsWorktreeAndBranchWithWhatItsHooksWrote(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	repo := newRepo(t, "shop")
	path := filepath.Join(filepath.Dir(repo), "shop--brisk-heron")
	deps := connectPlugin(t, w, "deps", "worktree.after_create")

	failed := sendWorktreeSpawn(app, string(fakeagent.Claude), repo, protocol.LaunchWorktree{Branch: "brisk-heron"})
	hook := deps.expect("worktree.after_create", nil)
	for name, body := range map[string]string{"README.md": "shop, rewritten by the hook\n", "deps.lock": "half written\n"} {
		if err := os.WriteFile(filepath.Join(path, name), []byte(body), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	deps.fail(hook, "npm install failed")
	awaitSpawnResult(app, failed)
	shown := testworld.AwaitSession(app, failed, func(s protocol.Session) bool {
		return s.Launch != nil && strings.Contains(launchShape(s.Launch), ":failed")
	})
	if made := protocol.Deref(shown.Launch.MadeWorktree); made != path {
		t.Errorf("the failed launch names %q as the worktree it made, want %s, which its close removes", made, path)
	}
	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(failed)})
	testworld.Await(app, protocol.EventSessionUnregistered, func(m protocol.SessionUnregisteredMessage) bool { return string(m.Session.ID) == failed })

	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Errorf("the dropped launch's worktree %s is still there (%v), want it removed with what its hook wrote", path, err)
	}
	if listed := runGit(t, repo, "worktree", "list", "--porcelain"); strings.Contains(listed, "worktree "+path+"\n") {
		t.Errorf("git still lists the dropped launch's worktree %s", path)
	}
	if branches := runGit(t, repo, "branch", "--list", "brisk-heron"); strings.TrimSpace(branches) != "" {
		t.Errorf("the branch brisk-heron the dropped launch made is still there")
	}
}

func TestClosingAFailedStartThatAdoptedAnExistingWorktreeKeepsIt(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Plug)
	app := w.App()
	awaitTerminalOffered(app, "plug")
	repo := newRepo(t, "shop")
	pluginWorktreeOrigin(t, repo, "feature/remote")
	path := filepath.Join(filepath.Dir(repo), "shop--feature-remote")
	checkout := protocol.LaunchWorktree{Branch: "origin/feature/remote", Existing: protocol.Ptr(true)}
	first := sendWorktreeSpawn(app, string(fakeagent.Claude), repo, checkout)
	if result := awaitSpawnResult(app, first); !result.Success {
		t.Fatalf("the first checkout = %+v, want it started", result)
	}
	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(first)})
	testworld.Await(app, protocol.EventSessionUnregistered, func(m protocol.SessionUnregisteredMessage) bool { return string(m.Session.ID) == first })

	allow := w.RefusePlugLaunches("plug could not start: the model provider is unreachable")
	second := sendWorktreeSpawn(app, string(fakeagent.Plug), repo, checkout)
	if result := awaitSpawnResult(app, second); result.Success {
		t.Fatalf("the second checkout = %+v, want its terminal step to fail", result)
	}
	allow()
	if shown := testworld.AwaitSession(app, second, func(s protocol.Session) bool { return s.Launch != nil }); shown.Launch.MadeWorktree != nil {
		t.Errorf("the start that adopted %s names %q as a worktree it made, want none", path, *shown.Launch.MadeWorktree)
	}
	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(second)})
	testworld.Await(app, protocol.EventSessionUnregistered, func(m protocol.SessionUnregisteredMessage) bool { return string(m.Session.ID) == second })

	if branch := strings.TrimSpace(runGit(t, path, "branch", "--show-current")); branch != "feature/remote" {
		t.Errorf("the worktree at %s is on %q after the failed start that adopted it was closed, want it kept", path, branch)
	}
}

func TestALaunchWhoseGitFailedOnceKeepsTheUsersOwnBranchWhenItIsClosed(t *testing.T) {
	realGit, err := exec.LookPath("git")
	if err != nil {
		t.Fatal(err)
	}
	onPath := t.TempDir()
	armed := filepath.Join(onPath, "armed")
	failsOnce := "#!/bin/sh\n" +
		"if [ \"$*\" = 'rev-parse --verify --quiet --end-of-options refs/heads/feature/mine^{commit}' ] && mv '" + armed + "' '" + armed + ".taken' 2>/dev/null; then\n" +
		"  echo 'fatal: too many open files' >&2; exit 128\n" +
		"fi\n" +
		"exec '" + realGit + "' \"$@\"\n"
	if err := fakeagent.WriteExecutable(filepath.Join(onPath, "git"), []byte(failsOnce), 0o755); err != nil {
		t.Fatal(err)
	}
	t.Setenv("PATH", onPath+string(os.PathListSeparator)+os.Getenv("PATH"))
	w := newWorld(t, fakeagent.Plug)
	app := w.App()
	awaitTerminalOffered(app, "plug")
	repo := newRepo(t, "shop")
	runGit(t, repo, "branch", "feature/mine")
	mine := runGit(t, repo, "rev-parse", "feature/mine")
	w.RefusePlugLaunches("plug could not start: the model provider is unreachable")
	if err := os.WriteFile(armed, nil, 0o600); err != nil {
		t.Fatal(err)
	}

	failed := sendWorktreeSpawn(app, string(fakeagent.Plug), repo, protocol.LaunchWorktree{Branch: "feature/mine", Existing: protocol.Ptr(true)})
	if result := awaitSpawnResult(app, failed); result.Success {
		t.Fatalf("spawn_result = %+v, want the launch to fail", result)
	}
	if _, err := os.Stat(armed); !os.IsNotExist(err) {
		t.Fatalf("the launch never asked git for its branch (%v), so nothing failed", err)
	}
	if path := filepath.Join(filepath.Dir(repo), "shop--feature-mine"); !os.IsNotExist(statError(path)) {
		t.Errorf("the launch made %s although git could not say whether feature/mine was there", path)
	}
	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(failed)})
	testworld.Await(app, protocol.EventSessionUnregistered, func(m protocol.SessionUnregisteredMessage) bool { return string(m.Session.ID) == failed })

	if kept := strings.TrimSpace(runGit(t, repo, "for-each-ref", "--format=%(objectname)", "refs/heads/feature/mine")); kept != strings.TrimSpace(mine) {
		t.Errorf("feature/mine is at %q after its failed launch was closed, want the user's branch kept at %s", kept, mine)
	}
}

func statError(path string) error {
	_, err := os.Stat(path)
	return err
}

func TestClosingAFailedWorktreeLaunchKeepsTheWorktreeASessionStartedIn(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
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
	app := w.App()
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

func TestASecondCheckoutOfTheSameBranchStartsInItsExistingWorktree(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	repo := newRepo(t, "shop")
	pluginWorktreeOrigin(t, repo, "feature/remote")
	path := filepath.Join(filepath.Dir(repo), "shop--feature-remote")
	checkout := protocol.LaunchWorktree{Branch: "origin/feature/remote", Existing: protocol.Ptr(true)}

	first := sendWorktreeSpawn(app, string(fakeagent.Claude), repo, checkout)
	if result := awaitSpawnResult(app, first); !result.Success {
		t.Fatalf("the first checkout = %+v, want it started", result)
	}
	second := sendWorktreeSpawn(app, string(fakeagent.Claude), repo, checkout)
	if result := awaitSpawnResult(app, second); !result.Success {
		t.Fatalf("the second checkout of feature/remote = %+v, want it started in the first one's worktree", result)
	}
	if run := w.Launched(second); run.Cwd != path {
		t.Errorf("the second session started in %s, want the existing worktree %s", run.Cwd, path)
	}
	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(second)})
	testworld.Await(app, protocol.EventSessionUnregistered, func(m protocol.SessionUnregisteredMessage) bool { return string(m.Session.ID) == second })
	if branch := strings.TrimSpace(runGit(t, path, "branch", "--show-current")); branch != "feature/remote" {
		t.Errorf("the worktree at %s is on %q after the second session closed, want feature/remote kept for the first", path, branch)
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
	inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
		app := w.App()
		repo := newRepo(t, "shop")
		path := filepath.Join(filepath.Dir(repo), "shop--slow-checkout")
		provider := connectPlugin(t, w, "slow-checkout", "worktree.create")

		id := sendWorktreeSpawn(app, protocol.AgentShellValue, repo, protocol.LaunchWorktree{Branch: "slow-checkout"})
		var asked pluginWorktreeCreate
		call := provider.expect("worktree.create", &asked)
		w.elapse(45 * time.Second)
		runGit(t, repo, "worktree", "add", "-q", "-b", asked.Branch, path, asked.StartingFrom)
		provider.answer(call, pluginWorktreeAnswer{Status: "handled", Path: path, Branch: asked.Branch})

		testworld.AwaitSession(app, id, func(s protocol.Session) bool {
			return launchShape(s.Launch) == "repository:done worktree:done terminal:running"
		})
		if result := awaitSpawnResult(app, id); !result.Success {
			t.Fatalf("spawn_result = %+v, want the shell started once the 45 s checkout ends", result)
		}
	})
}
