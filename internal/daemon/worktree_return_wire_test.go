package daemon_test

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
)

func nestedWorktree(t *testing.T, repo, branch string) (worktree, cwd string) {
	t.Helper()
	worktree = reopenWorktree(t, repo, branch)
	if err := os.MkdirAll(filepath.Join(worktree, "web"), 0o755); err != nil {
		t.Fatal(err)
	}
	commitFile(t, worktree, "web/app.txt", "first\n")
	return worktree, filepath.Join(worktree, "web")
}

func removeOutsideAttn(t *testing.T, worktree string) {
	t.Helper()
	if err := os.RemoveAll(worktree); err != nil {
		t.Fatal(err)
	}
}

func TestReopenPutsBackAWorktreeRemovedOutsideAttnAndStartsInItsSubfolder(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	repo := reopenRepoWithOrigin(t)
	worktree, cwd := nestedWorktree(t, repo, "feat/nested")
	w.SetCodexFolderTrust(cwd, "trusted")
	session := w.Spawn(app, fakeagent.Codex, cwd)
	first := w.Launched(session)
	takeTurn(app, first, session)
	closeSession(t, cli, session, "done for now")
	awaitClosed(app, session)
	removeOutsideAttn(t, worktree)
	bystander := reopenWorktree(t, repo, "feat/bystander")
	removeOutsideAttn(t, bystander)
	tip := strings.TrimSpace(runGit(t, repo, "rev-parse", "refs/heads/feat/nested"))

	verdict := reopenVerdict(t, cli, session)
	if !verdict.Reopenable || !slices.Equal(verdict.Actions, []protocol.SessionReopenAction{protocol.SessionReopenActionReopen}) ||
		!strings.Contains(protocol.Deref(verdict.Warning), "feat/nested") {
		t.Fatalf("verdict for a removed worktree whose branch is here: %+v (reason %q, warning %q), want a plain reopen naming the branch",
			verdict, protocol.Deref(verdict.Reason), protocol.Deref(verdict.Warning))
	}

	reopened, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(session)})
	if err != nil {
		t.Fatalf("reopen: %v", err)
	}
	resumed := w.Launched(session)
	if reopened.Directory != cwd || resumed.Cwd != cwd || !resumed.Resumed || resumed.ConversationID != first.ConversationID {
		t.Fatalf("reopened in %q, agent in %q resuming %v %q; want %s resuming %s", reopened.Directory, resumed.Cwd, resumed.Resumed, resumed.ConversationID, cwd, first.ConversationID)
	}
	if protocol.Deref(reopened.WorktreeCreated) != worktree {
		t.Errorf("worktree_created = %q, want %s", protocol.Deref(reopened.WorktreeCreated), worktree)
	}
	if branch := strings.TrimSpace(runGit(t, cwd, "branch", "--show-current")); branch != "feat/nested" {
		t.Errorf("the worktree came back on %q", branch)
	}
	if head := strings.TrimSpace(runGit(t, cwd, "rev-parse", "HEAD")); head != tip {
		t.Errorf("the worktree came back at %s, want the branch tip %s", head, tip)
	}
	if listed := runGit(t, repo, "worktree", "list", "--porcelain"); !strings.Contains(listed, "worktree "+bystander+"\n") {
		t.Errorf("putting feat/nested back dropped the registration of another missing worktree:\n%s", listed)
	}
}

func TestAWorktreeComesBackOnlyFromAFreeLocalBranchAtAFreePath(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	repo := reopenRepoWithOrigin(t)
	sessions := map[string]string{}
	worktrees := map[string]string{}
	for name, in := range map[string]string{"tagged": "", "elsewhere": "", "occupied": "web", "unsaved": "scratch", "unknown": "web"} {
		worktree, _ := nestedWorktree(t, repo, "feat/"+name)
		cwd := filepath.Join(worktree, in)
		if err := os.MkdirAll(cwd, 0o755); err != nil {
			t.Fatal(err)
		}
		worktrees[name] = worktree
		sessions[name] = closedReopenCodex(t, w, app, cli, cwd)
		if name == "occupied" {
			removeOutsideAttn(t, cwd)
		} else {
			removeOutsideAttn(t, worktree)
		}
		if name != "unsaved" && name != "occupied" {
			runGit(t, repo, "worktree", "remove", worktree)
		}
	}
	runGit(t, repo, "tag", "feat/tagged", "refs/heads/feat/tagged")
	runGit(t, repo, "branch", "-q", "-D", "feat/tagged")
	runGit(t, repo, "worktree", "add", "-q", filepath.Join(filepath.Dir(repo), "elsewhere"), "feat/elsewhere")

	for name, want := range map[string]struct {
		actions []protocol.SessionReopenAction
		reason  string
	}{
		"tagged":    {nil, "gone"},
		"elsewhere": {nil, "checked out somewhere else"},
		"occupied":  {nil, "still there"},
		"unsaved":   {[]protocol.SessionReopenAction{protocol.SessionReopenActionRecreateWorktreeAndReopen}, "has no scratch"},
		"unknown":   {nil, "not a worktree attn can put back"},
	} {
		verdict := reopenVerdict(t, cli, sessions[name])
		if verdict.Reopenable || !slices.Equal(verdict.Actions, want.actions) || !strings.Contains(protocol.Deref(verdict.Reason), want.reason) {
			t.Errorf("%s: reopenable %v offering %v (%q), want no plain reopen, offering %v and naming %q",
				name, verdict.Reopenable, verdict.Actions, protocol.Deref(verdict.Reason), want.actions, want.reason)
		}
		if _, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(sessions[name])}); err == nil {
			t.Errorf("%s: a plain reopen was accepted", name)
		}
	}
	if _, err := os.Stat(filepath.Join(worktrees["occupied"], "README.md")); err != nil {
		t.Errorf("the refused reopen touched the checkout left at the path: %v", err)
	}
	if _, err := os.Stat(worktrees["unknown"]); !os.IsNotExist(err) {
		t.Errorf("a refused reopen created %s: %v", worktrees["unknown"], err)
	}
}

func TestSeedResumeAndSeedMailPutBackTheTendersWorktree(t *testing.T) {
	for _, by := range []string{"resume", "mail"} {
		t.Run(by, func(t *testing.T) {
			w := newWorld(t, fakeagent.Codex)
			app, cli := w.App(), w.Client()
			registerSessions(t, w, cli, "sender")
			repo := reopenRepoWithOrigin(t)
			worktree, cwd := nestedWorktree(t, repo, "feat/tended")
			w.SetCodexFolderTrust(cwd, "trusted")
			request := brief(cwd, "Investigate the tracked task.")
			request.Agent = protocol.Ptr(string(fakeagent.Codex))
			request.Checkout = &protocol.DelegateCheckout{Kind: protocol.DelegateCheckoutKindReuse, Branch: "feat/tended"}
			delegated, err := cli.Delegate(request)
			if err != nil {
				t.Fatalf("delegate: %v", err)
			}
			session, seed := string(delegated.SessionID), delegated.SeedID
			first := w.Launched(session)
			first.Prompted()
			waitingAndClosed(t, w, cli, delegated, first)
			removeOutsideAttn(t, worktree)

			shown := lifeShow(t, cli, seed)
			if c := shown.Seed.Continuation; c == nil || !c.ResumeAvailable || c.DirectoryState != "missing" {
				t.Fatalf("continuation after the worktree went: %+v, want resume available from a missing directory", c)
			}

			switch by {
			case "resume":
				if result := seedResumeRequest(app, seed); !result.Success {
					t.Fatalf("seed resume: %s", protocol.Deref(result.Error))
				}
			case "mail":
				sendAgentMessage(t, cli, "sender", seed, "the pull request is approved")
			}
			resumed := w.Launched(session)
			if resumed.Cwd != cwd || !resumed.Resumed || resumed.ConversationID != first.ConversationID {
				t.Fatalf("the tender came back in %q resuming %v %q, want %s resuming %s", resumed.Cwd, resumed.Resumed, resumed.ConversationID, cwd, first.ConversationID)
			}
			if by == "mail" {
				if got := resumed.DeliveredPrompt(); !strings.Contains(got, waitNote) {
					t.Fatalf("the woken tender received %q, want the wait note", got)
				}
				if mail := seedMail(t, cli, session, seed); len(mail) != 1 || mail[0].Content != "the pull request is approved" {
					t.Fatalf("the woken tender reads %+v, want the message once", mail)
				}
			}
		})
	}
}

func TestTwoReopensAtOnceBringTheWorktreeBackOnce(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	repo := reopenRepoWithOrigin(t)
	worktree, cwd := nestedWorktree(t, repo, "feat/raced")
	w.SetCodexFolderTrust(cwd, "trusted")
	session := closedReopenCodex(t, w, app, cli, cwd)
	removeOutsideAttn(t, worktree)

	results := make(chan *protocol.SessionReopenResult, 2)
	errs := make(chan error, 2)
	for range 2 {
		go func() {
			reopened, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(session)})
			results <- reopened
			errs <- err
		}()
	}
	running := 0
	for range 2 {
		if err := <-errs; err != nil {
			t.Fatalf("a concurrent reopen failed: %v", err)
		}
		reopened := <-results
		if reopened.Directory != cwd {
			t.Errorf("a concurrent reopen landed in %q, want %s", reopened.Directory, cwd)
		}
		if protocol.Deref(reopened.AlreadyRunning) {
			running++
		}
	}
	if running != 1 {
		t.Errorf("%d of 2 concurrent reopens found the session already running, want exactly 1", running)
	}
	if resumed := w.Launched(session); resumed.Cwd != cwd || !resumed.Resumed {
		t.Errorf("the reopened agent runs in %q (resumed %v), want %s", resumed.Cwd, resumed.Resumed, cwd)
	}
	if listed := strings.Count(runGit(t, repo, "worktree", "list", "--porcelain"), "branch refs/heads/feat/raced\n"); listed != 1 {
		t.Errorf("feat/raced is checked out in %d worktrees, want 1", listed)
	}
}

func TestAWorktreeReplacedByAnotherCheckoutIsNotPutBackInsideIt(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	repo := reopenRepoWithOrigin(t)
	worktree, cwd := nestedWorktree(t, repo, "feat/replaced")
	session := closedReopenCodex(t, w, app, cli, cwd)
	runGit(t, repo, "worktree", "remove", "--force", worktree)
	runGit(t, filepath.Dir(repo), "clone", "-q", repo, worktree)

	verdict := reopenVerdict(t, cli, session)
	if slices.Contains(verdict.Actions, protocol.SessionReopenActionReopen) {
		t.Fatalf("a worktree replaced by another checkout offers %v (%q), want no plain reopen", verdict.Actions, protocol.Deref(verdict.Reason))
	}
	if _, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(session)}); err == nil {
		t.Fatal("a plain reopen was accepted")
	}
	if _, err := os.Stat(cwd); !os.IsNotExist(err) {
		t.Errorf("the refused reopen put a checkout at %s inside the other one: %v", cwd, err)
	}
}
