package daemon_test

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAMergedPullRequestKeepsItsWorktreeMergedAfterGitHubStopsListingIt(t *testing.T) {
	pulls := newMergedPullRequests(t)
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	shop := newRepo(t, "shop")
	runGit(t, shop, "remote", "add", "origin", "https://github.test/acme/shop.git")
	runGit(t, shop, "update-ref", "refs/remotes/origin/main", "HEAD")
	path := createWorktree(t, app, shop, "feat-login")
	head := commitFile(t, path, "login.go", "package login\n")
	scratch := filepath.Join(path, "scratch.txt")
	if err := os.WriteFile(scratch, []byte("wip\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	pulls.list(mergedPullRequest{Number: 7, MergedAt: "2026-08-06T10:00:00Z", Head: ref{Ref: "feat-login", SHA: head}, Base: ref{Ref: "main"}})

	refreshWorktrees(t, cli)
	firstPass := pulls.awaitSweepAsking(t)
	refreshWorktrees(t, cli)
	close(firstPass)
	testworld.Await(app, protocol.EventWorktreeStateChanged, func(e protocol.WebSocketEvent) bool {
		return len(e.Worktrees) == 1 && e.Worktrees[0].Path == path && protocol.Deref(e.Worktrees[0].MergedSignal) == "pull_request"
	})

	secondPass := pulls.awaitSweepAsking(t)
	pulls.list()
	if err := os.Remove(scratch); err != nil {
		t.Fatal(err)
	}
	close(secondPass)
	swept := testworld.Await(app, protocol.EventWorktreeSwept, func(e protocol.WebSocketEvent) bool {
		return e.SweepEntry != nil && e.SweepEntry.Path == path
	}).SweepEntry
	if swept.Action != "removed" || !strings.Contains(protocol.Deref(swept.Reason), "pull_request") {
		t.Errorf("the sweep recorded %s (%s), want it removed as merged by its pull request", swept.Action, protocol.Deref(swept.Reason))
	}
}

func TestAPullRequestMergedInAnotherOriginURLDoesNotSweepTheWorktree(t *testing.T) {
	pulls := newMergedPullRequests(t)
	pulls.answerEveryAsk(t)
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	repo := newRepo(t, "ledger")
	runGit(t, repo, "remote", "add", "origin", "https://github.test/acme/ledger.git")
	runGit(t, repo, "config", "--add", "remote.origin.url", "https://github.test/acme/shop.git")
	runGit(t, repo, "update-ref", "refs/remotes/origin/main", "HEAD")
	path := createWorktree(t, app, repo, "feat-login")
	head := commitFile(t, path, "login.go", "package login\n")
	pulls.list(mergedPullRequest{Number: 7, MergedAt: "2026-08-06T10:00:00Z", Head: ref{Ref: "feat-login", SHA: head}, Base: ref{Ref: "main"}})

	refreshWorktrees(t, cli)
	testworld.Await(app, protocol.EventWorktreeStateChanged, func(e protocol.WebSocketEvent) bool {
		return len(e.Worktrees) == 1 && e.Worktrees[0].Path == path &&
			protocol.Deref(e.Worktrees[0].HeadSHA) == head && protocol.Deref(e.Worktrees[0].SweepStatus) == "kept_unmerged"
	})
	if !worktreeDeleteBranchExists(repo, "feat-login") {
		t.Error("the sweep deleted feat-login, which only the second origin URL's repository reports as merged")
	}
}

func TestAWorktreeOnlyOriginHEADHoldsWaitsForGitHubToLearnTheIntegrationBranch(t *testing.T) {
	pulls := newMergedPullRequests(t)
	pulls.answerEveryAsk(t)
	pulls.down.Store(true)
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	shop := newRepo(t, "shop")
	runGit(t, shop, "remote", "add", "origin", "https://github.test/acme/shop.git")
	path := createWorktree(t, app, shop, "feat-login")
	head := commitFile(t, path, "login.go", "package login\n")
	develop := commitFile(t, shop, "develop.go", "package develop\n")
	runGit(t, shop, "update-ref", "refs/remotes/origin/main", head)
	runGit(t, shop, "update-ref", "refs/remotes/origin/develop", develop)
	runGit(t, shop, "symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main")

	setSetting(t, app, "worktree_sweep_enabled", "false")
	refreshWorktrees(t, cli)
	offline := sweepAwaitState(app, path, func(wt protocol.Worktree) bool {
		return protocol.Deref(wt.HeadSHA) == head && protocol.Deref(wt.SweepReason) != ""
	})
	if reason := protocol.Deref(offline.SweepReason); !strings.Contains(reason, "merged pull requests unavailable") {
		t.Fatalf("while GitHub was down the sweep decided %q, want it undecided until GitHub says where pull requests merge", reason)
	}

	pulls.list(mergedPullRequest{Number: 3, MergedAt: "2026-08-06T10:00:00Z", Head: ref{Ref: "feat-billing", SHA: develop}, Base: ref{Ref: "develop"}})
	pulls.down.Store(false)
	setSetting(t, app, "worktree_sweep_enabled", "true")
	refreshWorktrees(t, cli)
	kept := sweepAwaitState(app, path, func(wt protocol.Worktree) bool {
		return protocol.Deref(wt.SweepStatus) == "kept_unmerged"
	})
	if reason := protocol.Deref(kept.SweepReason); !strings.Contains(reason, "develop") {
		t.Errorf("kept feat-login because %q, want it judged against develop, where pull requests merge", reason)
	}

	pulls.list(
		mergedPullRequest{Number: 3, MergedAt: "2026-08-06T10:00:00Z", Head: ref{Ref: "feat-billing", SHA: develop}, Base: ref{Ref: "develop"}},
		mergedPullRequest{Number: 4, MergedAt: "2026-08-07T10:00:00Z", Head: ref{Ref: "feat-login", SHA: head}, Base: ref{Ref: "develop"}},
	)
	refreshWorktrees(t, cli)
	if swept := sweepAwaitSwept(app, path); swept.Action != "removed" {
		t.Errorf("the sweep recorded %s (%s), want feat-login removed once its pull request merged", swept.Action, protocol.Deref(swept.Reason))
	}
}

func TestAGitHubWorktreeWaitsForASignedInClientToLearnWhereItsPullRequestsMerge(t *testing.T) {
	signOutOfGitHub(t)
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	shop := newRepo(t, "shop")
	runGit(t, shop, "remote", "add", "origin", "https://github.com/acme/shop.git")
	path := createWorktree(t, app, shop, "feat-login")
	head := commitFile(t, path, "login.go", "package login\n")
	develop := commitFile(t, shop, "develop.go", "package develop\n")
	runGit(t, shop, "update-ref", "refs/remotes/origin/main", head)
	runGit(t, shop, "update-ref", "refs/remotes/origin/develop", develop)
	runGit(t, shop, "symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main")

	setSetting(t, app, "worktree_sweep_enabled", "false")
	refreshWorktrees(t, cli)
	signedOut := sweepAwaitState(app, path, func(wt protocol.Worktree) bool {
		return protocol.Deref(wt.HeadSHA) == head && protocol.Deref(wt.SweepReason) != ""
	})
	if reason := protocol.Deref(signedOut.SweepReason); !strings.Contains(reason, "no GitHub client for github.com") {
		t.Fatalf("signed out of GitHub, the sweep decided %q, want feat-login undecided until GitHub says where pull requests merge", reason)
	}

	pulls := newMergedPullRequests(t)
	pulls.answerEveryAsk(t)
	t.Setenv("ATTN_MOCK_GH_HOST", "github.com")
	pulls.list(mergedPullRequest{Number: 3, MergedAt: "2026-08-06T10:00:00Z", Head: ref{Ref: "feat-billing", SHA: develop}, Base: ref{Ref: "develop"}})
	w.restart()
	app, cli = w.App(), w.Client()
	setSetting(t, app, "worktree_sweep_enabled", "true")
	refreshWorktrees(t, cli)
	signedIn := sweepAwaitState(app, path, func(wt protocol.Worktree) bool {
		return protocol.Deref(wt.SweepStatus) == "kept_unmerged"
	})
	if reason := protocol.Deref(signedIn.SweepReason); !strings.Contains(reason, "develop") {
		t.Fatalf("signed in, the sweep kept feat-login because %q, want it judged against develop, where pull requests merge", reason)
	}

	signOutOfGitHub(t)
	w.restart()
	app, cli = w.App(), w.Client()
	base := strings.TrimSpace(runGit(t, shop, "rev-parse", "main"))
	merge := strings.TrimSpace(runGit(t, shop, "commit-tree", head+"^{tree}", "-p", develop, "-p", head, "-m", "Merge feat-login into develop"))
	runGit(t, shop, "update-ref", "refs/remotes/origin/develop", merge)
	runGit(t, shop, "update-ref", "refs/remotes/origin/main", base)
	refreshWorktrees(t, cli)
	if swept := sweepAwaitSwept(app, path); swept.Action != "removed" {
		t.Errorf("signed out after feat-login merged into develop, the sweep recorded %s (%s), want it removed against develop, the branch GitHub named", swept.Action, protocol.Deref(swept.Reason))
	}
}

func TestAGitHubEnterpriseHostStaysGitHubAfterSigningOutWhileOtherHostsKeepOriginHEAD(t *testing.T) {
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	pulls := newMergedPullRequests(t)
	pulls.answerEveryAsk(t)
	t.Setenv("ATTN_MOCK_GH_HOST", "ghe.test")
	w := newWorld(t)
	app := w.App()
	if !slices.Contains(app.Initial.GithubHosts, "ghe.test") {
		testworld.Await(app, protocol.EventGitHubHostsUpdated, func(e protocol.GitHubHostsUpdatedMessage) bool {
			return slices.Contains(e.GithubHosts, "ghe.test")
		})
	}

	signOutOfGitHub(t)
	w.restart()
	app, cli := w.App(), w.Client()
	enterprise := newRepo(t, "enterprise")
	runGit(t, enterprise, "remote", "add", "origin", "https://ghe.test/acme/enterprise.git")
	forge := newRepo(t, "forge")
	runGit(t, forge, "remote", "add", "origin", "git@forge.test:acme/forge.git")
	merged := make(map[string]string)
	for _, repo := range []string{enterprise, forge} {
		path := createWorktree(t, app, repo, "feat-login")
		head := commitFile(t, path, "login.go", "package login\n")
		runGit(t, repo, "update-ref", "refs/remotes/origin/main", head)
		runGit(t, repo, "symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main")
		merged[repo] = path
	}

	refreshWorktrees(t, cli)
	if swept := sweepAwaitSwept(app, merged[forge]); swept.Action != "removed" {
		t.Errorf("the sweep recorded %s (%s) on a host attn never had a GitHub client for, want feat-login removed against origin/HEAD", swept.Action, protocol.Deref(swept.Reason))
	}
	undecided := sweepAwaitState(app, merged[enterprise], func(wt protocol.Worktree) bool {
		return protocol.Deref(wt.SweepReason) != ""
	})
	if reason := protocol.Deref(undecided.SweepReason); !strings.Contains(reason, "no GitHub client for ghe.test") || !strings.Contains(reason, "--hostname ghe.test") {
		t.Errorf("signed out of ghe.test, the sweep decided %q, want feat-login undecided with the sign-in that fixes it", reason)
	}
	if !worktreeDeleteBranchExists(enterprise, "feat-login") {
		t.Error("the sweep deleted feat-login on a GitHub host while signed out of it")
	}
}

func signOutOfGitHub(t *testing.T) {
	t.Helper()
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	for _, key := range []string{"GH_CONFIG_DIR", "ATTN_MOCK_GH_URL", "ATTN_MOCK_GH_TOKEN", "ATTN_MOCK_GH_HOST", "GH_TOKEN", "GITHUB_TOKEN", "GH_ENTERPRISE_TOKEN", "GITHUB_ENTERPRISE_TOKEN", "GH_HOST"} {
		t.Setenv(key, "")
	}
}

type ref struct {
	Ref string `json:"ref"`
	SHA string `json:"sha,omitempty"`
}

type mergedPullRequest struct {
	Number   int    `json:"number"`
	MergedAt string `json:"merged_at"`
	Head     ref    `json:"head"`
	Base     ref    `json:"base"`
}

type mergedPullRequests struct {
	down   atomic.Bool
	pulls  []mergedPullRequest
	asking chan chan struct{}
	server *httptest.Server
}

func newMergedPullRequests(t *testing.T) *mergedPullRequests {
	t.Helper()
	m := &mergedPullRequests{asking: make(chan chan struct{})}
	m.server = httptest.NewServer(http.HandlerFunc(func(rw http.ResponseWriter, r *http.Request) {
		rw.Header().Set("Content-Type", "application/json")
		if m.down.Load() {
			rw.WriteHeader(http.StatusServiceUnavailable)
			_, _ = rw.Write([]byte(`{"message":"service unavailable"}`))
			return
		}
		if r.URL.Path == "/repos/acme/ledger/pulls" {
			_, _ = rw.Write([]byte(`[]`))
			return
		}
		if r.URL.Path != "/repos/acme/shop/pulls" {
			rw.WriteHeader(http.StatusNotFound)
			_, _ = rw.Write([]byte(`{"message":"Not Found"}`))
			return
		}
		answer := make(chan struct{})
		select {
		case m.asking <- answer:
		case <-r.Context().Done():
			return
		}
		select {
		case <-answer:
		case <-r.Context().Done():
			return
		}
		_ = json.NewEncoder(rw).Encode(append([]mergedPullRequest{}, m.pulls...))
	}))
	t.Cleanup(m.server.Close)
	t.Setenv("ATTN_MOCK_GH_URL", m.server.URL)
	t.Setenv("ATTN_MOCK_GH_TOKEN", "test-token")
	t.Setenv("ATTN_MOCK_GH_HOST", "github.test")
	return m
}

func (m *mergedPullRequests) awaitSweepAsking(t *testing.T) chan<- struct{} {
	t.Helper()
	select {
	case answer := <-m.asking:
		return answer
	case <-time.After(fakeagent.HangGuard):
		t.Fatalf("no sweep pass asked GitHub for merged pull requests within %s", fakeagent.HangGuard)
		return nil
	}
}

func (m *mergedPullRequests) answerEveryAsk(t *testing.T) {
	done := make(chan struct{})
	t.Cleanup(func() { close(done) })
	go func() {
		for {
			select {
			case answer := <-m.asking:
				close(answer)
			case <-done:
				return
			}
		}
	}()
}

func (m *mergedPullRequests) list(pulls ...mergedPullRequest) {
	m.pulls = pulls
}

func repoInfoWorktrees(app *testworld.Peer, repo string) []protocol.Worktree {
	app.T.Helper()
	info := testworld.Request(app, protocol.GetRepoInfoMessage{Cmd: protocol.CmdGetRepoInfo, Repo: repo},
		protocol.EventGetRepoInfoResult, func(protocol.GetRepoInfoResultMessage) bool { return true })
	if !info.Success || info.Info == nil {
		app.T.Fatalf("repository query for %s = %+v", repo, info)
	}
	return info.Info.Worktrees
}

func refreshWorktrees(t *testing.T, cli *client.Client) {
	t.Helper()
	result, err := cli.WorktreeRefresh()
	if err != nil || !result.Queued {
		t.Fatalf("worktree refresh = %+v, %v", result, err)
	}
}

func createWorktree(t *testing.T, app *testworld.Peer, repo, branch string) string {
	t.Helper()
	path := filepath.Join(filepath.Dir(repo), filepath.Base(repo)+"--"+branch)
	result := testworld.Request(app, protocol.CreateWorktreeMessage{
		Cmd: protocol.CmdCreateWorktree, MainRepo: repo, Branch: branch, Path: protocol.Ptr(path),
	}, protocol.EventCreateWorktreeResult, func(r protocol.CreateWorktreeResultMessage) bool {
		return protocol.Deref(r.Path) == path
	})
	if !result.Success {
		t.Fatalf("create worktree %s: %s", branch, protocol.Deref(result.Error))
	}
	return path
}

func newRepo(t *testing.T, name string) string {
	t.Helper()
	root, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	repo := filepath.Join(root, name)
	if err := os.MkdirAll(repo, 0o755); err != nil {
		t.Fatal(err)
	}
	runGit(t, repo, "init", "-b", "main")
	commitFile(t, repo, "README.md", name+"\n")
	return repo
}

func commitFile(t *testing.T, dir, name, body string) string {
	t.Helper()
	if err := os.WriteFile(filepath.Join(dir, name), []byte(body), 0o644); err != nil {
		t.Fatal(err)
	}
	runGit(t, dir, "add", name)
	runGit(t, dir, "commit", "-m", "add "+name)
	return strings.TrimSpace(runGit(t, dir, "rev-parse", "HEAD"))
}

func runGit(t *testing.T, dir string, args ...string) string {
	t.Helper()
	cmd := exec.Command("git", append([]string{"-c", "user.name=attn", "-c", "user.email=attn@example.test", "-c", "commit.gpgsign=false"}, args...)...)
	cmd.Dir = dir
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("git %v in %s: %v\n%s", args, dir, err, out)
	}
	return string(out)
}

func sweptPaths(entries []protocol.WorktreeSweepEntry) []string {
	paths := make([]string, 0, len(entries))
	for _, entry := range entries {
		paths = append(paths, entry.Path)
	}
	return paths
}

func TestTheWorktreeLogPagesNewestFirstPerRepository(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	shop, ledger := newRepo(t, "shop"), newRepo(t, "ledger")
	var removed []string
	for _, wt := range []struct{ repo, branch string }{
		{shop, "feat-one"}, {shop, "feat-two"}, {shop, "feat-three"}, {ledger, "feat-other"},
	} {
		path := createWorktree(t, app, wt.repo, wt.branch)
		if err := cli.DeleteWorktree(path); err != nil {
			t.Fatalf("delete %s: %v", path, err)
		}
		removed = append(removed, path)
	}

	page, err := cli.WorktreeSweepLog(shop, 2)
	if err != nil {
		t.Fatal(err)
	}
	if got := sweptPaths(page.Entries); !slices.Equal(got, []string{removed[2], removed[1]}) || page.Omitted != 1 {
		t.Errorf("shop's page of 2 = %v with %d omitted, want the two newest shop removals and one omitted", got, page.Omitted)
	}
	all, err := cli.WorktreeSweepLog("", 100)
	if err != nil {
		t.Fatal(err)
	}
	if got := sweptPaths(all.Entries); !slices.Equal(got, []string{removed[3], removed[2], removed[1], removed[0]}) || all.Omitted != 0 {
		t.Errorf("the whole log = %v with %d omitted, want every removal newest first", got, all.Omitted)
	}
}

func TestASessionShowsTheBranchItsFolderMovesTo(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	repo := newRepo(t, "shop")
	session := w.Spawn(app, fakeagent.Claude, repo)
	w.Launched(session)
	onBranch := func(branch string) {
		t.Helper()
		w.advance(15 * time.Second)
		testworld.AwaitSession(app, session, func(s protocol.Session) bool { return protocol.Deref(s.Branch) == branch })
	}
	onBranch("main")
	runGit(t, repo, "checkout", "-q", "-b", "feat/moved")
	onBranch("feat/moved")
}
