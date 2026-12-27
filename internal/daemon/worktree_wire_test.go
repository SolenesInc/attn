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
	pulls.answerEveryAsk(t)
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "worktree_sweep_enabled", "false")
	shop := newRepo(t, "shop")
	runGit(t, shop, "remote", "add", "origin", "https://github.test/acme/shop.git")
	runGit(t, shop, "update-ref", "refs/remotes/origin/main", "HEAD")
	path := createWorktree(t, app, shop, "feat-login")
	head := commitFile(t, path, "login.go", "package login\n")
	pulls.list(mergedPullRequest{Number: 7, MergedAt: "2026-08-06T10:00:00Z", Head: ref{Ref: "feat-login", SHA: head}, Base: ref{Ref: "main"}})

	if seen := lookedAt(t, w, cli, shop, path); protocol.Deref(seen.MergedSignal) != "pull_request" {
		t.Fatalf("the worktree whose pull request merged reads %+v; want it merged by its pull request", seen)
	}
	pulls.list()
	if seen := lookedAt(t, w, cli, shop, path); protocol.Deref(seen.MergedSignal) != "pull_request" {
		t.Errorf("once GitHub stopped listing the pull request the worktree reads %+v; want it still merged", seen)
	}
}

func TestTheListLearnsWhatChangedInAWorktreeThatIsUsedAgain(t *testing.T) {
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "14")
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "worktree_sweep_enabled", "false")
	shop := newRepo(t, "shop")
	path := createWorktree(t, app, shop, "feat-again")
	w.advance(15 * 24 * time.Hour)
	if seen := lookedAt(t, w, cli, shop, path); protocol.Deref(seen.MergedSignal) != "ancestor" {
		t.Fatalf("the idle worktree reads %+v; want it merged", seen)
	}

	t.Setenv("GIT_COMMITTER_DATE", w.clock.Now().Format(time.RFC3339))
	commitFile(t, path, "more.go", "package more\n")
	seen := lookedAt(t, w, cli, shop, path)
	if seen.MergedSignal != nil || protocol.Deref(seen.Unpushed) != 1 || !strings.Contains(protocol.Deref(seen.SweepReason), "the idle window is 14 days") {
		t.Errorf("used again, with one new commit, the worktree reads %+v; want one unmerged commit and a new idle window", seen)
	}
}

// lookedAt gives what the worktree list shows once the sweep looks at the worktree again, which it does once a day.
func lookedAt(t *testing.T, w *world, cli *client.Client, repo, path string) protocol.Worktree {
	t.Helper()
	w.advance(24 * time.Hour)
	refreshWorktrees(t, cli)
	w.awaitJobsSettled()
	return sweepListed(t, cli, repo, path)
}

func TestAPullRequestMergedInAnotherOriginURLDoesNotMarkTheWorktreeMerged(t *testing.T) {
	pulls := newMergedPullRequests(t)
	pulls.answerEveryAsk(t)
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "worktree_sweep_enabled", "false")
	repo := newRepo(t, "ledger")
	runGit(t, repo, "remote", "add", "origin", "https://github.test/acme/ledger.git")
	runGit(t, repo, "config", "--add", "remote.origin.url", "https://github.test/acme/shop.git")
	runGit(t, repo, "update-ref", "refs/remotes/origin/main", "HEAD")
	path := createWorktree(t, app, repo, "feat-login")
	head := commitFile(t, path, "login.go", "package login\n")
	pulls.list(mergedPullRequest{Number: 7, MergedAt: "2026-08-06T10:00:00Z", Head: ref{Ref: "feat-login", SHA: head}, Base: ref{Ref: "main"}})

	if seen := lookedAt(t, w, cli, repo, path); protocol.Deref(seen.HeadSHA) != head || seen.MergedSignal != nil || protocol.Deref(seen.Unpushed) != 1 {
		t.Errorf("the worktree reads %+v; want its one commit unmerged, because only the second origin URL's repository reports feat-login as merged", seen)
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
	if offline := lookedAt(t, w, cli, shop, path); offline.MergedSignal != nil || !strings.Contains(protocol.Deref(offline.RefreshError), "merged pull requests unavailable") {
		t.Fatalf("while GitHub was down the worktree read %+v, want it undecided until GitHub says where pull requests merge", offline)
	}

	billing := mergedPullRequest{Number: 3, MergedAt: "2026-08-06T10:00:00Z", Head: ref{Ref: "feat-billing", SHA: develop}, Base: ref{Ref: "develop"}}
	pulls.list(billing)
	pulls.down.Store(false)
	if seen := lookedAt(t, w, cli, shop, path); seen.RefreshError != nil || seen.MergedSignal != nil {
		t.Errorf("feat-login reads %+v, want it unmerged against develop, where pull requests merge", seen)
	}

	pulls.list(billing, mergedPullRequest{Number: 4, MergedAt: "2026-08-07T10:00:00Z", Head: ref{Ref: "feat-login", SHA: head}, Base: ref{Ref: "develop"}})
	if seen := lookedAt(t, w, cli, shop, path); protocol.Deref(seen.MergedSignal) != "pull_request" {
		t.Errorf("feat-login reads %+v, want it merged once its pull request merged", seen)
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
	if signedOut := lookedAt(t, w, cli, shop, path); signedOut.MergedSignal != nil || !strings.Contains(protocol.Deref(signedOut.RefreshError), "no GitHub client for github.com") {
		t.Fatalf("signed out of GitHub the worktree read %+v, want it undecided until GitHub says where pull requests merge", signedOut)
	}

	pulls := newMergedPullRequests(t)
	pulls.answerEveryAsk(t)
	t.Setenv("ATTN_MOCK_GH_HOST", "github.com")
	pulls.list(mergedPullRequest{Number: 3, MergedAt: "2026-08-06T10:00:00Z", Head: ref{Ref: "feat-billing", SHA: develop}, Base: ref{Ref: "develop"}})
	w.restart()
	cli = w.Client()
	if signedIn := lookedAt(t, w, cli, shop, path); signedIn.RefreshError != nil || signedIn.MergedSignal != nil {
		t.Fatalf("signed in, feat-login reads %+v, want it unmerged against develop, where pull requests merge", signedIn)
	}

	signOutOfGitHub(t)
	w.restart()
	cli = w.Client()
	base := strings.TrimSpace(runGit(t, shop, "rev-parse", "main"))
	merge := strings.TrimSpace(runGit(t, shop, "commit-tree", head+"^{tree}", "-p", develop, "-p", head, "-m", "Merge feat-login into develop"))
	runGit(t, shop, "update-ref", "refs/remotes/origin/develop", merge)
	runGit(t, shop, "update-ref", "refs/remotes/origin/main", base)
	if seen := lookedAt(t, w, cli, shop, path); protocol.Deref(seen.MergedSignal) != "ancestor" {
		t.Errorf("signed out after feat-login merged into develop it reads %+v, want it merged into develop, the branch GitHub named", seen)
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
	setSetting(t, app, "worktree_sweep_enabled", "false")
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

	if seen := lookedAt(t, w, cli, forge, merged[forge]); protocol.Deref(seen.MergedSignal) != "ancestor" {
		t.Errorf("on a host attn never had a GitHub client for feat-login reads %+v, want it merged against origin/HEAD", seen)
	}
	undecided := lookedAt(t, w, cli, enterprise, merged[enterprise])
	if reason := protocol.Deref(undecided.RefreshError); undecided.MergedSignal != nil || !strings.Contains(reason, "no GitHub client for ghe.test") || !strings.Contains(reason, "--hostname ghe.test") {
		t.Errorf("signed out of ghe.test feat-login reads %+v, want it undecided with the sign-in that fixes it", undecided)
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
