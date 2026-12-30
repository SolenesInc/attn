package daemon_test

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAWorktreeLaunchCutShortAfterItsCheckoutAdoptsTheWorktreeAfterTheRestart(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude, fakeagent.Plug))
	s.HookWorktreesWithPlug()
	s.StartCrashingAt("launch-worktree-made-crash")
	app := s.App()
	awaitTerminalOffered(app, "plug")
	repo := newRepo(t, "shop")
	path := filepath.Join(filepath.Dir(repo), "shop--brisk-heron")

	id := sendWorktreeSpawn(app, string(fakeagent.Claude), repo, protocol.LaunchWorktree{Branch: "brisk-heron"})
	s.AwaitCrash()
	if err := os.Remove(filepath.Join(path, "README.md")); err != nil {
		t.Fatalf("the crashed launch left no checkout at %s to cut short: %v", path, err)
	}
	if calls := s.PlugWorktreeHookCalls(); len(calls) != 1 || calls[0].Surface != "worktree.before_create" {
		t.Fatalf("plug's hooks ran %+v before the crash, want only worktree.before_create", calls)
	}

	hello := s.PauseAt(fakeagent.PlugHelloPause)
	s.Start()
	hello.Await()
	app = s.App()
	testworld.AwaitSessionFromConnect(app, id, func(x protocol.Session) bool {
		return strings.HasSuffix(launchShape(x.Launch), " worktree:done worktree_hook:running terminal:pending")
	})
	hello.Release()
	resumed := testworld.AwaitSession(app, id, func(x protocol.Session) bool { return x.Launch == nil })
	if string(resumed.Directory) != path {
		t.Errorf("the resumed session runs in %s, want the adopted worktree %s", resumed.Directory, path)
	}
	if run := s.Launched(id); run.Cwd != path {
		t.Errorf("Claude Code started in %s, want the adopted worktree %s", run.Cwd, path)
	}
	if _, err := os.Stat(filepath.Join(path, "README.md")); err != nil {
		t.Errorf("the resumed launch left the cut-short checkout unfinished: %v", err)
	}
	calls := s.PlugWorktreeHookCalls()
	want := fakeagent.PlugWorktreeHookCall{Surface: "worktree.after_create", MainRepo: repo, Path: path, Branch: "brisk-heron"}
	if len(calls) != 2 || calls[1] != want {
		t.Errorf("plug's hooks ran %+v, want the before hook once and then %+v after the restart", calls, want)
	}
}

func TestAWorktreeLaunchResumedAfterARestartWaitsForItsProviderAndTakesTheWorktreeItMade(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude, fakeagent.Plug))
	s.ProvideWorktreesWithPlug()
	s.StartCrashingAt("launch-worktree-made-crash")
	app := s.App()
	awaitTerminalOffered(app, "plug")
	repo := newRepo(t, "shop")
	path := filepath.Join(filepath.Dir(repo), "plug-brisk-heron")

	id := sendWorktreeSpawn(app, string(fakeagent.Claude), repo, protocol.LaunchWorktree{Branch: "brisk-heron"})
	s.AwaitCrash()

	hello := s.PauseAt(fakeagent.PlugHelloPause)
	s.Start()
	hello.Await()
	app = s.App()
	testworld.AwaitSessionFromConnect(app, id, func(x protocol.Session) bool {
		return strings.HasSuffix(launchShape(x.Launch), " worktree:running terminal:pending")
	})
	hello.Release()
	resumed := testworld.AwaitSession(app, id, func(x protocol.Session) bool { return x.Launch == nil })
	if string(resumed.Directory) != path {
		t.Errorf("the resumed session runs in %s, want the worktree plug made at %s", resumed.Directory, path)
	}
	if run := s.Launched(id); run.Cwd != path {
		t.Errorf("Claude Code started in %s, want the worktree plug made at %s", run.Cwd, path)
	}
	if calls := s.PlugWorktreeHookCalls(); len(calls) != 2 || calls[0].Surface != "worktree.create" || calls[1].Surface != "worktree.create" {
		t.Errorf("plug was asked %+v, want worktree.create once before the crash and once after the restart", calls)
	}
}

func TestAWorktreeLaunchCutShortAfterItsProviderMadeTheWorktreeStillAsksThatProviderToSaveIt(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude, fakeagent.Plug))
	s.ProvideWorktreesAtTheirGitPathWithPlug()
	s.RestoreWorktreesWithPlug()
	s.StartCrashingAt("launch-worktree-made-crash")
	app := s.App()
	awaitTerminalOffered(app, "plug")
	repo := newRepo(t, "shop")
	path := filepath.Join(filepath.Dir(repo), "shop--brisk-heron")

	id := sendWorktreeSpawn(app, string(fakeagent.Claude), repo, protocol.LaunchWorktree{Branch: "brisk-heron"})
	s.AwaitCrash()
	s.Start()
	app = s.App()
	resumed := testworld.AwaitSessionFromConnect(app, id, func(x protocol.Session) bool { return x.Launch == nil })
	if string(resumed.Directory) != path {
		t.Fatalf("the resumed session runs in %s, want the worktree plug made at %s", resumed.Directory, path)
	}
	closeSession(t, s.Client(), id, "done for now")
	awaitClosed(app, id)

	if deleted := deleteThroughAttn(t, app, path); !deleted.Success {
		t.Fatalf("deleting %s: %s", path, protocol.Deref(deleted.Error))
	}
	calls := s.PlugWorktreeHookCalls()
	if last := calls[len(calls)-1]; last.Surface != "worktree.capture" || last.Path != path {
		t.Errorf("plug was asked %+v, want the delete to ask it to capture %s, the worktree it made", calls, path)
	}
}
