package daemon_test

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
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

type savedWorktree struct {
	repo, worktree, cwd, branch, session string
	conversation                         string
}

func worktreeTender(t *testing.T, w *world, repo, branch string) (worktree string, driver *driverPeer, delegated *protocol.DelegateResult) {
	t.Helper()
	worktree = w.Path("tender")
	runGit(t, repo, "worktree", "add", "-q", "-b", branch, worktree)
	driver, delegated = pluginTenderDelegatedBy(t, w, map[string]bool{"resume": true, "initial_prompt": true, "state_reporting": true}, func() *protocol.DelegateResult {
		request := brief(worktree, "Investigate the tracked task.")
		request.Agent = protocol.Ptr(string(scriptedAgent))
		request.Checkout = &protocol.DelegateCheckout{Kind: protocol.DelegateCheckoutKindReuse, Branch: branch}
		delegated, err := w.Client().Delegate(request)
		if err != nil {
			t.Errorf("delegate in %s: %v", worktree, err)
		}
		return delegated
	})
	waitingAndClosed(t, w, w.Client(), delegated, nil)
	w.settle()
	return worktree, driver, delegated
}

func TestSeedMailForAWorktreeThatCannotComeBackSaysWhy(t *testing.T) {
	t.Run("another_head_is_registered_at_its_path", func(t *testing.T) {
		inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
			app, cli := w.App(), w.Client()
			repo := reopenRepoWithOrigin(t)
			worktree, _, delegated := worktreeTender(t, w, repo, "feat/tended")
			if err := os.Mkdir(filepath.Join(filepath.Dir(worktree), ".git"), 0o755); err != nil {
				t.Fatal(err)
			}
			runGit(t, worktree, "switch", "-q", "--detach")
			onlyHere := commitFile(t, worktree, "later.md", "kept by the registration alone\n")
			removeOutsideAttn(t, worktree)

			reason := "a detached HEAD registered at " + worktree
			if sent := sendAgentMessage(t, cli, "sender", delegated.SeedID, "the pull request is approved"); !strings.Contains(sent.Detail, reason) {
				t.Fatalf("mail for a worktree attn cannot put back = %+v, want it queued naming %q", sent, reason)
			}
			resumeBlockedNotice(t, app, cli, delegated.SeedID, reason)
			stillClosed(t, cli, delegated, "a refused return")
			if listed := runGit(t, repo, "worktree", "list", "--porcelain"); !strings.Contains(listed, "HEAD "+onlyHere) {
				t.Errorf("the refused return dropped the detached registration holding %s:\n%s", onlyHere, listed)
			}
		})
	})
	t.Run("its_machine_refuses_it_after_the_mail_was_queued", func(t *testing.T) {
		inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
			app, cli := w.App(), w.Client()
			repo := reopenRepoWithOrigin(t)
			worktree, _, delegated := worktreeTender(t, w, repo, "feat/tended")
			removeOutsideAttn(t, worktree)
			starting := w.PauseEvery(pausepoint.WorktreeReturnStarting)
			ended := w.PauseEvery(pausepoint.TenderWorktreeReturnEnded)

			sendAgentMessage(t, cli, "sender", delegated.SeedID, "the pull request is approved")
			for attempt := 1; attempt <= inbox.MaxAttempts; attempt++ {
				starting.Await()
				runGit(t, repo, "worktree", "prune")
				runGit(t, repo, "worktree", "add", "-q", "--detach", worktree)
				if err := os.RemoveAll(worktree); err != nil {
					t.Fatal(err)
				}
				starting.Release()
				ended.Await()
				ended.Release()
				w.settle()
				runGit(t, repo, "worktree", "prune")
				if attempt < inbox.MaxAttempts {
					noResumeBlocked(t, app, cli, delegated.SeedID)
					w.advance(inbox.AttemptDelay)
				}
			}
			resumeBlockedNotice(t, app, cli, delegated.SeedID, "a detached HEAD registered at "+worktree)
			stillClosed(t, cli, delegated, "a refused return")
		})
	})
	t.Run("its_setup_hook_fails_until_it_recovers", func(t *testing.T) {
		inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
			app, cli := w.App(), w.Client()
			repo := reopenRepoWithOrigin(t)
			worktree, driver, delegated := worktreeTender(t, w, repo, "feat/tended")
			removeOutsideAttn(t, worktree)
			setup := connectPlugin(t, w, "setup", "worktree.before_create")
			ended := w.PauseEvery(pausepoint.TenderWorktreeReturnEnded)
			returnsEnded := func(count int) {
				t.Helper()
				for range count {
					ended.Await()
					ended.Release()
				}
				w.settle()
			}

			sendAgentMessage(t, cli, "sender", delegated.SeedID, "the pull request is approved")
			held := setup.expect("worktree.before_create", nil)
			sendAgentMessage(t, cli, "sender", delegated.SeedID, "the checks passed too")
			w.settle()
			reason := "the package cache is gone"
			setup.fail(held, reason)
			bothMessagesWaitedForTheFirstReturn := 2
			returnsEnded(bothMessagesWaitedForTheFirstReturn)
			for range inbox.MaxAttempts {
				noResumeBlocked(t, app, cli, delegated.SeedID)
				w.advance(inbox.AttemptDelay)
				setup.fail(setup.expect("worktree.before_create", nil), reason)
				returnsEnded(1)
			}
			noResumeBlocked(t, app, cli, delegated.SeedID)
			stillClosed(t, cli, delegated, "a failed setup hook")
			naming := slices.DeleteFunc(lifeShow(t, cli, delegated.SeedID).Notes, func(n protocol.SeedNote) bool { return !strings.Contains(n.Body, reason) })
			if len(naming) != 1 {
				t.Errorf("the seed notes naming %q are %+v, want one however often the return failed", reason, naming)
			}

			w.advance(inbox.AttemptDelay)
			setup.answer(setup.expect("worktree.before_create", nil), map[string]any{})
			if retried := driver.launched(); retried.Method != "driver.resume" {
				t.Fatalf("the return after the hook recovered launched %+v, want the tender resumed", retried)
			}
			if _, err := os.Stat(filepath.Join(worktree, "README.md")); err != nil {
				t.Errorf("the tender resumed without its worktree: %v", err)
			}
		})
	})
}

func deleteThroughAttn(t *testing.T, app *testworld.Peer, path string) protocol.DeleteWorktreeResultMessage {
	t.Helper()
	return testworld.Request(app, protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Path: path, CloseSessions: protocol.Ptr(true)},
		protocol.EventDeleteWorktreeResult, func(r protocol.DeleteWorktreeResultMessage) bool { return r.Path == path })
}

func TestABlockedTenderResumeIsAnnouncedOnceAcrossADaemonRestart(t *testing.T) {
	inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		repo := reopenRepoWithOrigin(t)
		worktree, _, delegated := worktreeTender(t, w, repo, "feat/tended")
		runGit(t, worktree, "switch", "-q", "--detach")
		commitFile(t, worktree, "later.md", "kept by the registration alone\n")
		removeOutsideAttn(t, worktree)
		reason := "a detached HEAD registered at " + worktree
		if sent := sendAgentMessage(t, cli, "sender", delegated.SeedID, "the pull request is approved"); !strings.Contains(sent.Detail, reason) {
			t.Fatalf("mail for a worktree attn cannot put back = %+v, want it queued naming %q", sent, reason)
		}
		blockAnnouncedOnce(t, app, cli, delegated.SeedID, reason)

		installPluginTheTestPlays(t, w, "never-connects")
		w.restart()
		app, cli = w.App(), w.Client()
		registerSessions(t, w, cli, "sender")
		blockedOnItsWorktree := func(when string) {
			t.Helper()
			w.settle()
			if wait := lifeShow(t, cli, delegated.SeedID).Seed.Wait; wait == nil || !strings.Contains(protocol.Deref(wait.ResumeBlocked), reason) {
				t.Fatalf("%s the wait of %s is %+v, want resume_blocked naming %q", when, delegated.SeedID, wait, reason)
			}
		}
		blockedOnItsWorktree("after the restart, before the tender's harness registered,")
		connectDriver(t, w, "snipe-plugin", "snipe", map[string]bool{"resume": true, "initial_prompt": true, "state_reporting": true})
		awaitDriverAvailable(app, "snipe")
		blockedOnItsWorktree("once the tender's harness registered")
		if sent := sendAgentMessage(t, cli, "sender", delegated.SeedID, "the checks passed too"); !strings.Contains(sent.Detail, reason) {
			t.Fatalf("mail after the restart = %+v, want it queued naming %q", sent, reason)
		}
		blockAnnouncedOnce(t, app, cli, delegated.SeedID, reason)
	})
}

func blockAnnouncedOnce(t *testing.T, app *testworld.Peer, cli *client.Client, seed, reason string) {
	t.Helper()
	notes := 0
	for _, note := range lifeShow(t, cli, seed).Notes {
		if strings.Contains(note.Body, reason) {
			notes++
		}
	}
	critical := 0
	for _, notification := range listNotifications(app).Notifications {
		if notification.Severity == protocol.NotificationSeverityCritical && strings.Contains(notification.Body, reason) {
			critical++
		}
	}
	if notes != 1 || critical != 1 {
		t.Fatalf("seed %s has %d notes and %d critical notifications naming %q, want one of each", seed, notes, critical, reason)
	}
}

func TestSeedMailForAWorktreeWhoseRestoreStoppedPartwayBlocksAndSaysWhy(t *testing.T) {
	inWorldWithFakeTerminals(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		repo := reopenRepoWithOrigin(t)
		worktree, _, delegated := worktreeTender(t, w, repo, "feat/tended")
		if deleted := deleteThroughAttn(t, app, worktree); !deleted.Success {
			t.Fatalf("deleting %s: %s", worktree, protocol.Deref(deleted.Error))
		}
		stopBreaking := breakRestoreVerification(t, repo)
		if _, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: delegated.SessionID}); err == nil {
			t.Fatalf("the restore of %s passed its verification with a stray file in it", worktree)
		}
		stopBreaking()

		reason := "putting " + worktree + " back stopped partway"
		if sent := sendAgentMessage(t, cli, "sender", delegated.SeedID, "the pull request is approved"); !strings.Contains(sent.Detail, reason) || strings.Contains(sent.Detail, "git restore") {
			t.Fatalf("mail for a tender whose restore stopped partway = %+v, want it queued naming %q without git restore", sent, reason)
		}
		sendAgentMessage(t, cli, "sender", delegated.SeedID, "the checks passed too")
		for range inbox.MaxAttempts {
			w.settle()
			noResumeBlocked(t, app, cli, delegated.SeedID)
			w.advance(inbox.AttemptDelay)
		}
		w.settle()
		resumeBlockedNotice(t, app, cli, delegated.SeedID, reason)
		stillClosed(t, cli, delegated, "a restore that stopped partway")
	})
}

func savedCheckoutRefs(t *testing.T, repo string) []string {
	t.Helper()
	return strings.Fields(runGit(t, repo, "for-each-ref", "--format=%(refname)", "refs/attn/worktrees/"))
}

func closedNestedSession(t *testing.T, w *testworld.World, app *testworld.Peer, cli *client.Client, repo, branch string) savedWorktree {
	t.Helper()
	worktree, cwd := nestedWorktree(t, repo, branch)
	w.SetCodexFolderTrust(cwd, "trusted")
	session := w.Spawn(app, fakeagent.Codex, cwd)
	first := w.Launched(session)
	takeTurn(app, first, session)
	closeSession(t, cli, session, "done for now")
	awaitClosed(app, session)
	first.AwaitGone()
	return savedWorktree{repo: repo, worktree: worktree, cwd: cwd, branch: branch, session: session, conversation: first.ConversationID}
}

func savedNestedSession(t *testing.T, w *testworld.World, app *testworld.Peer, cli *client.Client, repo, branch string) savedWorktree {
	t.Helper()
	saved := closedNestedSession(t, w, app, cli, repo, branch)
	if deleted := deleteThroughAttn(t, app, saved.worktree); !deleted.Success {
		t.Fatalf("deleting %s: %s", saved.worktree, protocol.Deref(deleted.Error))
	}
	if _, err := os.Stat(saved.worktree); !os.IsNotExist(err) {
		t.Fatalf("the deleted worktree is still on disk: %v", err)
	}
	return saved
}

func TestADeletedWorktreeComesBackFromItsSavedCheckoutOnAPlainReopen(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	repo := reopenRepoWithOrigin(t)
	saved := savedNestedSession(t, w.World, app, cli, repo, "feat/saved")
	if refs := savedCheckoutRefs(t, repo); len(refs) != 1 {
		t.Fatalf("saved checkout refs after the delete = %v, want one", refs)
	}
	tip := strings.TrimSpace(runGit(t, repo, "rev-parse", "refs/heads/feat/saved"))

	verdict := reopenVerdict(t, cli, saved.session)
	if !verdict.Reopenable || !slices.Equal(verdict.Actions, []protocol.SessionReopenAction{protocol.SessionReopenActionReopen}) ||
		!strings.Contains(protocol.Deref(verdict.Warning), "saved") {
		t.Fatalf("verdict for a deleted worktree attn saved: %+v (reason %q, warning %q), want a plain reopen from the saved checkout",
			verdict, protocol.Deref(verdict.Reason), protocol.Deref(verdict.Warning))
	}
	reopened, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(saved.session)})
	if err != nil {
		t.Fatalf("reopen: %v", err)
	}
	resumed := w.Launched(saved.session)
	if reopened.Directory != saved.cwd || resumed.Cwd != saved.cwd || !resumed.Resumed || resumed.ConversationID != saved.conversation {
		t.Fatalf("reopened in %q, agent in %q resuming %v %q; want %s resuming %s", reopened.Directory, resumed.Cwd, resumed.Resumed, resumed.ConversationID, saved.cwd, saved.conversation)
	}
	if head := strings.TrimSpace(runGit(t, saved.cwd, "rev-parse", "HEAD")); head != tip {
		t.Errorf("the worktree came back at %s, want %s", head, tip)
	}
	if body, err := os.ReadFile(filepath.Join(saved.cwd, "app.txt")); err != nil || string(body) != "first\n" {
		t.Errorf("web/app.txt came back as %q, %v", body, err)
	}
	if status := runGit(t, saved.cwd, "status", "--porcelain"); status != "" {
		t.Errorf("the restored worktree is not clean:\n%s", status)
	}
	if refs := savedCheckoutRefs(t, repo); len(refs) != 0 {
		t.Errorf("saved checkout refs after the restore = %v, want none", refs)
	}
}

func TestASavedCheckoutCannotBeBypassed(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	repo := reopenRepoWithOrigin(t)
	cases := map[string]savedWorktree{"moved": savedNestedSession(t, w.World, app, cli, repo, "feat/moved")}
	movedRefs := savedCheckoutRefs(t, repo)
	cases["missing"] = savedNestedSession(t, w.World, app, cli, repo, "feat/missing")
	for _, ref := range savedCheckoutRefs(t, repo) {
		if !slices.Contains(movedRefs, ref) {
			runGit(t, repo, "update-ref", "-d", ref)
		}
	}
	movedTip := strings.TrimSpace(runGit(t, repo, "rev-parse", "refs/heads/feat/moved"))
	advanced := strings.TrimSpace(runGit(t, repo, "commit-tree", movedTip+"^{tree}", "-p", movedTip, "-m", "advance"))
	runGit(t, repo, "update-ref", "refs/heads/feat/moved", advanced)
	if refs := savedCheckoutRefs(t, repo); len(refs) != 1 {
		t.Fatalf("saved checkout refs after dropping the missing one = %v, want only feat/moved's", refs)
	}

	for name, reason := range map[string]string{"moved": "moved", "missing": "missing"} {
		saved := cases[name]
		verdict := reopenVerdict(t, cli, saved.session)
		if verdict.Reopenable || len(verdict.Actions) != 0 || !strings.Contains(protocol.Deref(verdict.Reason), reason) {
			t.Errorf("%s: reopenable %v offering %v (%q); want nothing offered and the reason naming %q",
				name, verdict.Reopenable, verdict.Actions, protocol.Deref(verdict.Reason), reason)
		}
		for _, action := range []protocol.SessionReopenAction{protocol.SessionReopenActionReopen, protocol.SessionReopenActionRecreateWorktreeAndReopen} {
			if _, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(saved.session), Action: string(action)}); err == nil {
				t.Errorf("%s: reopen with %s was accepted", name, action)
			}
		}
		if _, err := os.Stat(saved.worktree); !os.IsNotExist(err) {
			t.Errorf("%s: a refused reopen put %s back: %v", name, saved.worktree, err)
		}
	}
}

func TestAnInterruptedSaveIsRedoneAndARefusedRestoreStaysSaved(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	repo := reopenRepoWithOrigin(t)
	parent := filepath.Dir(repo)
	lock := func() {
		if err := os.Chmod(parent, 0o555); err != nil {
			t.Fatal(err)
		}
	}
	unlock := func() {
		if err := os.Chmod(parent, 0o755); err != nil {
			t.Fatal(err)
		}
	}
	t.Cleanup(unlock)
	saved := closedNestedSession(t, w.World, app, cli, repo, "feat/interrupted")

	lock()
	if deleted := deleteThroughAttn(t, app, saved.worktree); deleted.Success {
		t.Fatal("deleting a worktree whose folder cannot be moved succeeded")
	}
	unlock()
	if _, err := os.Stat(filepath.Join(saved.cwd, "app.txt")); err != nil {
		t.Fatalf("the interrupted delete lost the worktree: %v", err)
	}
	if deleted := deleteThroughAttn(t, app, saved.worktree); !deleted.Success {
		t.Fatalf("deleting again: %s", protocol.Deref(deleted.Error))
	}
	if refs := savedCheckoutRefs(t, repo); len(refs) != 1 {
		t.Fatalf("saved checkout refs after the redone delete = %v, want one", refs)
	}

	lock()
	if _, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(saved.session)}); err == nil {
		t.Fatal("reopening into a folder that cannot be written succeeded")
	}
	unlock()
	if verdict := reopenVerdict(t, cli, saved.session); !verdict.Reopenable || len(savedCheckoutRefs(t, repo)) != 1 {
		t.Fatalf("after a refused restore the verdict is %+v (%q) with refs %v; want it still saved and reopenable",
			verdict, protocol.Deref(verdict.Reason), savedCheckoutRefs(t, repo))
	}
	if _, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(saved.session)}); err != nil {
		t.Fatalf("reopening once the folder is writable again: %v", err)
	}
	if resumed := w.Launched(saved.session); resumed.Cwd != saved.cwd {
		t.Errorf("resumed in %s, want %s", resumed.Cwd, saved.cwd)
	}
	if refs := savedCheckoutRefs(t, repo); len(refs) != 0 {
		t.Errorf("saved checkout refs after the restore = %v, want none", refs)
	}
}

func TestAWorktreeHoldingIgnoredFilesIsKeptBeforeAnySessionCloses(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	repo := reopenRepoWithOrigin(t)
	worktree, cwd := nestedWorktree(t, repo, "feat/cache")
	commitFile(t, worktree, ".gitignore", "node_modules/\n")
	if err := os.MkdirAll(filepath.Join(cwd, "node_modules", "left-pad"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(cwd, "node_modules", "left-pad", "index.js"), []byte("module.exports = 1\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	w.SetCodexFolderTrust(cwd, "trusted")
	session := w.Spawn(app, fakeagent.Codex, cwd)
	w.Launched(session)

	result := deleteThroughAttn(t, app, worktree)
	if result.Success || result.ReasonKind != "kept" || !strings.Contains(protocol.Deref(result.Error), "ignored") {
		t.Fatalf("deleting a worktree with ignored files answered %+v (%s); want it kept for its ignored files", result, protocol.Deref(result.Error))
	}
	if sessions, err := cli.Query(""); err != nil || len(sessions) != 1 || string(sessions[0].ID) != session {
		t.Errorf("sessions after the refused delete = %+v, %v; want %s still running", sessions, err, session)
	}
	if _, err := os.Stat(filepath.Join(cwd, "node_modules", "left-pad", "index.js")); err != nil {
		t.Errorf("the refused delete lost an ignored file: %v", err)
	}
	if refs := savedCheckoutRefs(t, repo); len(refs) != 0 {
		t.Errorf("the refused delete left saved checkout refs %v", refs)
	}
}

func TestADeleteThatStoppedAfterTheCheckoutLeftItsPathFinishesWhenRetried(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	repo := reopenRepoWithOrigin(t)
	saved := closedNestedSession(t, w.World, app, cli, repo, "feat/stuck")
	if err := os.Chmod(saved.cwd, 0o555); err != nil {
		t.Fatal(err)
	}
	stuck := ""
	t.Cleanup(func() {
		if stuck != "" {
			_ = os.Chmod(stuck, 0o755)
		}
	})

	if deleted := deleteThroughAttn(t, app, saved.worktree); deleted.Success {
		t.Fatal("a delete that could not empty its removed folder succeeded")
	}
	leftovers, err := filepath.Glob(filepath.Join(filepath.Dir(saved.worktree), "."+filepath.Base(saved.worktree)+".attn-*", "web"))
	if err != nil || len(leftovers) != 1 {
		t.Fatalf("leftover folders after the stopped delete = %v, %v; want the moved checkout", leftovers, err)
	}
	stuck = leftovers[0]
	if _, err := os.Stat(saved.worktree); !os.IsNotExist(err) {
		t.Fatalf("the checkout is still at its path after the stopped delete: %v", err)
	}
	if err := os.Chmod(stuck, 0o755); err != nil {
		t.Fatal(err)
	}

	if deleted := deleteThroughAttn(t, app, saved.worktree); !deleted.Success {
		t.Fatalf("retrying the delete: %s", protocol.Deref(deleted.Error))
	}
	if leftovers, _ := filepath.Glob(filepath.Join(filepath.Dir(saved.worktree), "."+filepath.Base(saved.worktree)+".attn-*")); len(leftovers) != 0 {
		t.Errorf("the finished delete left %v", leftovers)
	}
	if refs := savedCheckoutRefs(t, repo); len(refs) != 1 {
		t.Fatalf("saved checkout refs after the finished delete = %v, want one", refs)
	}
	if _, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(saved.session)}); err != nil {
		t.Fatalf("reopen after the finished delete: %v", err)
	}
	if resumed := w.Launched(saved.session); resumed.Cwd != saved.cwd {
		t.Errorf("resumed in %s, want %s", resumed.Cwd, saved.cwd)
	}
}

func TestARecoverableSessionWhoseWorktreeWasRemovedIsRevivedInsideItsWorktreeBroughtBack(t *testing.T) {
	terminalsEndWithDaemon(t)
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	repo := reopenRepoWithOrigin(t)
	worktree, cwd := nestedWorktree(t, repo, "feat/revived")
	tip := strings.TrimSpace(runGit(t, repo, "rev-parse", "refs/heads/feat/revived"))
	w.SetCodexFolderTrust(cwd, "trusted")
	session := w.Spawn(app, fakeagent.Codex, cwd)
	first := w.Launched(session)
	app = attachReviveMakeRecoverable(t, w, app, session, first, false)
	removeOutsideAttn(t, worktree)

	revived := attachRevive(app, session, 80, 24)
	if !revived.Success || !protocol.Deref(revived.Revived) {
		t.Fatalf("reviving a session whose worktree was removed answered %+v (%s), want it revived", revived, protocol.Deref(revived.Error))
	}
	relaunched := w.Launched(session)
	if relaunched.Cwd != cwd || !relaunched.Resumed || relaunched.ConversationID != first.ConversationID {
		t.Fatalf("revived in %s resuming %v %s, want %s resuming %s", relaunched.Cwd, relaunched.Resumed, relaunched.ConversationID, cwd, first.ConversationID)
	}
	if head := strings.TrimSpace(runGit(t, cwd, "rev-parse", "HEAD")); head != tip {
		t.Errorf("the worktree came back at %s, want %s", head, tip)
	}
}

func TestRevivingARecoverableSessionRefusesAnUnfinishedCheckout(t *testing.T) {
	terminalsEndWithDaemon(t)
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	repo := reopenRepoWithOrigin(t)
	worktree, cwd := nestedWorktree(t, repo, "feat/revive-unfinished")
	w.SetCodexFolderTrust(cwd, "trusted")
	session := w.Spawn(app, fakeagent.Codex, cwd)
	first := w.Launched(session)
	app = attachReviveMakeRecoverable(t, w, app, session, first, false)

	recorded := w.PauseAt(pausepoint.SavedCheckoutRecorded)
	app.Send(protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Path: worktree, CloseSessions: protocol.Ptr(true)})
	recorded.Await()
	revived := attachRevive(app, session, 80, 24)
	if revived.Success || !strings.Contains(protocol.Deref(revived.Error), "has not finished") {
		t.Errorf("reviving a session in a checkout being removed = %+v; want refusal naming unfinished checkout", revived)
	}
	recorded.Release()
	deleted := testworld.Await(app, protocol.EventDeleteWorktreeResult, func(r protocol.DeleteWorktreeResultMessage) bool {
		return r.Path == worktree
	})
	if !deleted.Success {
		t.Fatalf("deleting %s after revive refusal: %s", worktree, protocol.Deref(deleted.Error))
	}
}

func TestANewWorktreeOverSavedWorkPutsItBackOnlyForItsBranchAtItsPath(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	repo := reopenRepoWithOrigin(t)
	saved := savedNestedSession(t, w.World, app, cli, repo, "feat/held")
	create := func(msg any) protocol.CreateWorktreeResultMessage {
		t.Helper()
		return testworld.Request(app, msg, protocol.EventCreateWorktreeResult, func(protocol.CreateWorktreeResultMessage) bool { return true })
	}
	for name, msg := range map[string]any{
		"the saved branch at another path": protocol.CreateWorktreeFromBranchMessage{
			Cmd: protocol.CmdCreateWorktreeFromBranch, MainRepo: repo, Branch: "feat/held",
		},
		"a new branch at the saved path": protocol.CreateWorktreeMessage{
			Cmd: protocol.CmdCreateWorktree, MainRepo: repo, Branch: "feat/squatter", Path: protocol.Ptr(saved.worktree), StartingFrom: protocol.Ptr("main"),
		},
	} {
		if result := create(msg); result.Success || !strings.Contains(protocol.Deref(result.Error), "saved work") {
			t.Errorf("%s answered %+v (%s), want it refused for the saved work", name, result, protocol.Deref(result.Error))
		}
		if _, err := os.Stat(saved.worktree); !os.IsNotExist(err) {
			t.Errorf("%s put something at %s: %v", name, saved.worktree, err)
		}
	}
	if refs := savedCheckoutRefs(t, repo); len(refs) != 1 {
		t.Fatalf("saved checkout refs after the refused creates = %v, want the one saved", refs)
	}

	result := create(protocol.CreateWorktreeFromBranchMessage{
		Cmd: protocol.CmdCreateWorktreeFromBranch, MainRepo: repo, Branch: "feat/held", Path: protocol.Ptr(saved.worktree),
	})
	if !result.Success || protocol.Deref(result.Path) != saved.worktree {
		t.Fatalf("the saved branch at the saved path answered %+v (%s), want the saved checkout back at %s", result, protocol.Deref(result.Error), saved.worktree)
	}
	if body, err := os.ReadFile(filepath.Join(saved.cwd, "app.txt")); err != nil || string(body) != "first\n" {
		t.Errorf("web/app.txt came back as %q, %v", body, err)
	}
	if refs := savedCheckoutRefs(t, repo); len(refs) != 0 {
		t.Errorf("saved checkout refs after putting it back = %v, want none", refs)
	}
}

func TestASavedCheckoutOfADeletedProfilesSessionStaysSaved(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	side := createProfile(app, "Archived")
	repo := reopenRepoWithOrigin(t)
	saved := savedNestedSession(t, w.World, w.AppOn(string(side.ID)), cli, repo, "feat/archived")
	for _, current := range w.AppOn(string(side.ID)).Initial.Profiles {
		if current.ID == side.ID {
			side = current
		}
	}
	if deleted := profileRequest(app, protocol.ProfileDeleteMessage{Cmd: protocol.CmdProfileDelete, RequestID: "archive", ProfileID: side.ID, ExpectedRevision: side.Revision}, "archive"); !deleted.Success {
		t.Fatalf("delete the profile: %+v", deleted)
	}

	if verdict := reopenVerdict(t, cli, saved.session); verdict.Reopenable || !verdict.ProfileDeleted {
		t.Errorf("verdict for a deleted profile's saved session = %+v (%q), want it refused for the deleted profile", verdict, protocol.Deref(verdict.Reason))
	}
	if _, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(saved.session)}); err == nil {
		t.Error("a deleted profile's session reopened")
	}
	if _, err := os.Stat(saved.worktree); !os.IsNotExist(err) {
		t.Errorf("the refused reopen put %s back: %v", saved.worktree, err)
	}
	if refs := savedCheckoutRefs(t, repo); len(refs) != 1 {
		t.Errorf("saved checkout refs after the refused reopen = %v, want the one saved", refs)
	}
}

func TestNothingStartsInACheckoutUntilItsRemovalAndRestoreFinish(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	repo := reopenRepoWithOrigin(t)
	worktree := reopenWorktree(t, repo, "feat/unfinished")
	commitFile(t, worktree, "app.txt", "first\n")
	w.SetCodexFolderTrust(worktree, "trusted")
	request := brief(worktree, "Investigate the tracked task.")
	request.Agent = protocol.Ptr(string(fakeagent.Codex))
	request.Checkout = &protocol.DelegateCheckout{Kind: protocol.DelegateCheckoutKindReuse, Branch: "feat/unfinished"}
	delegated, err := cli.Delegate(request)
	if err != nil {
		t.Fatalf("delegate: %v", err)
	}
	tender := w.Launched(string(delegated.SessionID))
	tender.Prompted()
	waitingAndClosed(t, w, cli, delegated, tender)
	session := closedReopenCodex(t, w, app, cli, worktree)

	reopen := func() error {
		_, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(session)})
		return err
	}
	refused := func(when, naming string) {
		t.Helper()
		if err := reopen(); err == nil || !strings.Contains(err.Error(), naming) {
			t.Errorf("%s a reopen answered %v; want it refused naming %q", when, err, naming)
		}
		if result := seedResumeRequest(app, delegated.SeedID); result.Success || !strings.Contains(protocol.Deref(result.Error), naming) {
			t.Errorf("%s a seed resume answered success %v (%s); want it refused naming %q", when, result.Success, protocol.Deref(result.Error), naming)
		}
		if spawned, _, _ := w.RequestSpawn(app, fakeagent.Codex, worktree); spawned.Success || !strings.Contains(protocol.Deref(spawned.Error), naming) {
			t.Errorf("%s a spawn answered success %v (%s); want it refused naming %q", when, spawned.Success, protocol.Deref(spawned.Error), naming)
		}
	}

	begun := w.PauseAt(pausepoint.SavedCheckoutBegun)
	recorded := w.PauseAt(pausepoint.SavedCheckoutRecorded)
	app.Send(protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Path: worktree})
	begun.Await()
	refused("while the worktree save has begun", "has not finished")
	begun.Release()
	recorded.Await()
	refused("while the worktree is being removed", "has not finished")
	recorded.Release()
	deleted := testworld.Await(app, protocol.EventDeleteWorktreeResult, func(r protocol.DeleteWorktreeResultMessage) bool { return r.Path == worktree })
	if !deleted.Success {
		t.Fatalf("deleting %s: %s", worktree, protocol.Deref(deleted.Error))
	}

	restored := w.PauseAt(pausepoint.SavedCheckoutRestored)
	awaited := w.PauseAt(pausepoint.WorktreeReturnAwaited)
	reopened := make(chan error, 1)
	go func() { reopened <- reopen() }()
	restored.Await()
	resumed := make(chan protocol.SeedResumeResultMessage, 1)
	go func() { resumed <- seedResumeRequest(app, delegated.SeedID) }()
	awaited.Await()
	awaited.Release()
	restored.Release()
	if err := <-reopened; err != nil {
		t.Fatalf("reopen: %v", err)
	}
	if result := <-resumed; !result.Success {
		t.Fatalf("a second session resumed during a restore answered %s; want it started once the restore finished", protocol.Deref(result.Error))
	}
	w.Launched(session)
	w.Launched(string(delegated.SessionID))
	for _, started := range []string{session, string(delegated.SessionID)} {
		closeSession(t, cli, started, "done again")
		awaitClosed(app, started)
	}

	if deleted := deleteThroughAttn(t, app, worktree); !deleted.Success {
		t.Fatalf("deleting %s again: %s", worktree, protocol.Deref(deleted.Error))
	}
	stopBreaking := breakRestoreVerification(t, repo)
	if err := reopen(); err == nil || !strings.Contains(err.Error(), "did not verify") {
		t.Fatalf("a restore that cannot finish answered %v; want it reported as not verified", err)
	}
	refused("after a restore that failed partway", "stopped partway")

	stopBreaking()
	runGit(t, worktree, "clean", "-qfd")
	if deleted := deleteThroughAttn(t, app, worktree); !deleted.Success {
		t.Fatalf("deleting the repaired checkout: %s", protocol.Deref(deleted.Error))
	}
	if err := reopen(); err != nil {
		t.Fatalf("reopen after deleting the repaired checkout: %v", err)
	}
	w.Launched(session)
}

func TestTheSweepLeavesACheckoutWhoseRestoreStoppedPartway(t *testing.T) {
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	repo := reopenRepoWithOrigin(t)
	commitFile(t, repo, "app.txt", "first\n")
	runGit(t, repo, "push", "-q", "origin", "main")
	worktree := reopenWorktree(t, repo, "feat/halfway")
	w.SetCodexFolderTrust(worktree, "trusted")
	session := closedReopenCodex(t, w, app, cli, worktree)
	if deleted := deleteThroughAttn(t, app, worktree); !deleted.Success {
		t.Fatalf("deleting %s: %s", worktree, protocol.Deref(deleted.Error))
	}
	stopBreaking := breakRestoreVerification(t, repo)
	if _, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(session)}); err == nil {
		t.Fatal("a restore that cannot finish was reported as done")
	}
	stopBreaking()
	runGit(t, worktree, "clean", "-qfd")

	createWorktree(t, app, repo, "feat/made-by-attn")
	refreshWorktrees(t, cli)
	kept := sweepAwaitState(app, worktree, func(wt protocol.Worktree) bool { return protocol.Deref(wt.SweepReason) != "" })
	if protocol.Deref(kept.SweepStatus) != "" || !strings.Contains(protocol.Deref(kept.SweepReason), "stopped partway") {
		t.Errorf("the sweep reads %q for %q; want nothing decided, and the unfinished restore named", protocol.Deref(kept.SweepStatus), protocol.Deref(kept.SweepReason))
	}
	w.awaitJobsSettled()
	if _, err := os.Stat(worktree); err != nil {
		t.Errorf("the sweep removed a checkout whose restore stopped partway: %v", err)
	}
}

func TestACheckoutMadeAgainAtASavedPathCanBeDeletedAndTheSessionStillReturns(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	repo := reopenRepoWithOrigin(t)
	saved := savedNestedSession(t, w.World, app, cli, repo, "feat/again")
	older := savedCheckoutRefs(t, repo)

	runGit(t, repo, "worktree", "add", "-q", saved.worktree, "feat/again")
	commitFile(t, saved.worktree, "web/app.txt", "second\n")
	if deleted := deleteThroughAttn(t, app, saved.worktree); !deleted.Success {
		t.Fatalf("deleting the checkout made again: %s", protocol.Deref(deleted.Error))
	}
	runGit(t, repo, "worktree", "add", "-q", "-b", "feat/other", saved.worktree)
	if deleted := deleteThroughAttn(t, app, saved.worktree); !deleted.Success {
		t.Fatalf("deleting another branch checked out at the saved path: %s", protocol.Deref(deleted.Error))
	}

	if _, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(saved.session)}); err != nil {
		t.Fatalf("reopen: %v", err)
	}
	if resumed := w.Launched(saved.session); resumed.Cwd != saved.cwd {
		t.Errorf("resumed in %s, want %s", resumed.Cwd, saved.cwd)
	}
	if body, err := os.ReadFile(filepath.Join(saved.cwd, "app.txt")); err != nil || string(body) != "second\n" {
		t.Errorf("web/app.txt came back as %q, %v; want what the later delete saved", body, err)
	}
	if branch := strings.TrimSpace(runGit(t, saved.cwd, "branch", "--show-current")); branch != "feat/again" {
		t.Errorf("the worktree came back on %q", branch)
	}
	if refs := savedCheckoutRefs(t, repo); !slices.Contains(refs, older[0]) {
		t.Errorf("saved checkout refs = %v; want the superseded save %s still in the repository", refs, older[0])
	}
}

func TestABranchCheckedOutOverAnUnfinishedRestoreCanBeDeletedAndBothComeBack(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	repo := reopenRepoWithOrigin(t)
	saved := savedNestedSession(t, w.World, app, cli, repo, "feat/under")
	stopBreaking := breakRestoreVerification(t, repo)
	reopen := func() error {
		_, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(saved.session)})
		return err
	}
	if err := reopen(); err == nil {
		t.Fatal("a restore that cannot finish was reported as done")
	}
	stopBreaking()
	runGit(t, repo, "worktree", "remove", "--force", saved.worktree)
	runGit(t, repo, "worktree", "add", "-q", "-b", "feat/over", saved.worktree)

	if deleted := deleteThroughAttn(t, app, saved.worktree); !deleted.Success {
		t.Fatalf("deleting the branch checked out over it: %s", protocol.Deref(deleted.Error))
	}
	if err := reopen(); err != nil {
		t.Fatalf("reopen once the path is free again: %v", err)
	}
	if resumed := w.Launched(saved.session); resumed.Cwd != saved.cwd {
		t.Errorf("resumed in %s, want %s", resumed.Cwd, saved.cwd)
	}
	if branch := strings.TrimSpace(runGit(t, saved.cwd, "branch", "--show-current")); branch != "feat/under" {
		t.Errorf("the worktree came back on %q", branch)
	}
}

// breakRestoreVerification makes every checkout git writes in repo gain a file the saved one did not
// have, so a restore fails its verification and leaves the folder there.
func breakRestoreVerification(t *testing.T, repo string) (stop func()) {
	t.Helper()
	hook := filepath.Join(repo, ".git", "hooks", "post-index-change")
	if err := fakeagent.WriteExecutable(hook, []byte("#!/bin/sh\necho stray > stray.txt\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	return func() {
		t.Helper()
		if err := os.Remove(hook); err != nil {
			t.Fatal(err)
		}
	}
}

func TestDeletingAWorktreeWaitsForASessionStartingInsideIt(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, deleter := w.App(), w.App()
	repo := reopenRepoWithOrigin(t)
	worktree := reopenWorktree(t, repo, "feat/start-vs-delete")
	w.SetCodexFolderTrust(worktree, "trusted")

	activating := w.PauseAt(pausepoint.AgentLaunchActivating)
	claimWaited := w.PauseAt(pausepoint.WorktreeClaimAwaited)

	var spawned protocol.SpawnResultMessage
	spawnClosed := make(chan struct{})
	go func() {
		defer close(spawnClosed)
		spawned, _, _ = w.RequestSpawn(app, fakeagent.Codex, worktree)
	}()
	activating.Await()

	var deleted protocol.DeleteWorktreeResultMessage
	deleteClosed := make(chan struct{})
	go func() {
		defer close(deleteClosed)
		deleted = testworld.Request(deleter, protocol.DeleteWorktreeMessage{
			Cmd:           protocol.CmdDeleteWorktree,
			Path:          worktree,
			CloseSessions: protocol.Ptr(true),
		}, protocol.EventDeleteWorktreeResult, func(r protocol.DeleteWorktreeResultMessage) bool {
			return r.Path == worktree
		})
	}()

	waited := claimWaited.AwaitBefore(deleteClosed)
	if waited {
		claimWaited.Release()
	}
	activating.Release()

	<-spawnClosed
	<-deleteClosed
	if !waited {
		t.Fatalf("delete did not wait for the session starting inside %s (spawn=%+v, delete=%+v)", worktree, spawned, deleted)
	}
	if !spawned.Success {
		t.Fatalf("starting session failed while delete waited: %s", protocol.Deref(spawned.Error))
	}
	if !deleted.Success {
		t.Fatalf("delete after session finished starting failed: %s", protocol.Deref(deleted.Error))
	}
	if _, err := os.Stat(worktree); !os.IsNotExist(err) {
		t.Errorf("worktree %s still exists after delete: %v", worktree, err)
	}
	awaitClosed(app, string(spawned.ID))
}

func TestReopenRevalidatesSavedCheckoutAfterAcquiringTheCheckoutLease(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	repo := reopenRepoWithOrigin(t)

	moved := savedNestedSession(t, w.World, app, cli, repo, "feat/recheck-moved")
	claiming := w.PauseEvery(pausepoint.WorktreeReturnClaiming)
	reopenErr := make(chan error, 1)
	go func() {
		_, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(moved.session)})
		reopenErr <- err
	}()
	claiming.Await()
	parent := strings.TrimSpace(runGit(t, repo, "rev-parse", "refs/heads/feat/recheck-moved"))
	tree := strings.TrimSpace(runGit(t, repo, "rev-parse", parent+"^{tree}"))
	nextCommit := strings.TrimSpace(runGit(t, repo, "commit-tree", tree, "-p", parent, "-m", "moved before claim"))
	runGit(t, repo, "update-ref", "refs/heads/feat/recheck-moved", nextCommit)
	claiming.Release()

	if err := <-reopenErr; err == nil || !strings.Contains(err.Error(), "moved") {
		t.Fatalf("reopen after branch moved before claim = %v; want refusal naming moved branch", err)
	}
	if _, err := os.Stat(moved.worktree); !os.IsNotExist(err) {
		t.Errorf("refused reopen put %s back on disk: %v", moved.worktree, err)
	}
	if refs := savedCheckoutRefs(t, repo); len(refs) != 1 {
		t.Errorf("saved checkout refs after refused reopen = %v; want saved ref preserved", refs)
	}

	discarded := savedNestedSession(t, w.World, app, cli, repo, "feat/recheck-discarded")
	reopenErr2 := make(chan error, 1)
	go func() {
		_, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(discarded.session)})
		reopenErr2 <- err
	}()
	claiming.Await()
	drop := discardWorktree(app, discarded.worktree, "")
	if !drop.Success && drop.Loss != nil {
		drop = discardWorktree(app, discarded.worktree, drop.Loss.Token)
	}
	if !drop.Success {
		claiming.Release()
		t.Fatalf("discarding %s before claim: %+v", discarded.worktree, drop)
	}
	claiming.Release()

	if err := <-reopenErr2; err != nil {
		t.Fatalf("reopen after saved checkout was discarded before claim failed: %v", err)
	}
	if resumed := w.Launched(discarded.session); resumed.Cwd != discarded.cwd {
		t.Errorf("resumed in %s, want %s", resumed.Cwd, discarded.cwd)
	}
}
