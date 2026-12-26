package main_test

import (
	"fmt"
	"maps"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// practiceWorktrees are the git worktrees on one machine of the practice. An agent works in one through every change. Each
// daemon also leaves one for the next daemon to delete, and deletes one for the next daemon to restore.
type practiceWorktrees struct {
	*testworld.Stack
	home *practiceHome
	host string
	// attn runs a command on the machine as an agent there does.
	attn    func(args ...string) testworld.Result
	repo    string
	kept    string
	was     map[string]string
	agent   *fakeagent.Run
	left    string
	deleted string
	had     map[string]string
}

// newPracticeWorktrees makes the worktrees on the machine s, which the home knows as host, or on the home without one.
func newPracticeWorktrees(t *testing.T, h *practiceHome, s *testworld.Stack, host string, attn func(args ...string) testworld.Result) *practiceWorktrees {
	t.Helper()
	w := &practiceWorktrees{Stack: s, home: h, host: host, attn: attn, repo: s.Path("code"), kept: s.Path("code--discount")}
	gitRepo(t, w.repo)
	id := "discount-" + host
	created := testworld.Request(h.app, protocol.CreateWorktreeMessage{Cmd: protocol.CmdCreateWorktree, Host: w.onHost(), MainRepo: w.repo, Branch: "discount", Path: protocol.Ptr(w.kept), RequestID: protocol.Ptr(id)},
		protocol.EventCreateWorktreeResult, func(r protocol.CreateWorktreeResultMessage) bool { return protocol.Deref(r.RequestID) == id })
	if !created.Success {
		t.Fatalf("create the worktree: %s", protocol.Deref(created.Error))
	}
	agentID := h.Spawn(h.app, fakeagent.Claude, w.kept, func(m *protocol.SpawnSessionMessage) { m.Host = w.onHost() })
	w.agent = s.LaunchedCarrying(h.app.Terminal(agentID))
	w.agent.Input("Add a discount.")
	w.agent.Prompted()
	commitFile(t, w.kept, "discount.go", "package shop\n")
	leaveUnfinished(t, w.kept, "discount.go")
	w.agent.Reply("The discount is five.")
	w.was = checkoutOf(t, w.kept)
	w.use(t, 0)
	return w
}

func (w *practiceWorktrees) onHost() *string {
	if w.host == "" {
		return nil
	}
	return &w.host
}

// use has the running daemons delete the worktree that the daemons before them left, restore the one that those deleted,
// and leave and delete one of their own.
func (w *practiceWorktrees) use(t *testing.T, change int) {
	t.Helper()
	if w.left != "" {
		w.requireListed(t, w.left)
		w.delete(t, w.left)
		requireStdout(t, w.attn("worktree", "restore", w.deleted), w.deleted)
		w.requireListed(t, w.deleted)
		requireSameCheckout(t, w.deleted, w.had)
	}
	w.deleted = w.delegate(t, fmt.Sprintf("deleted-%d", change))
	leaveUnfinished(t, w.deleted, fmt.Sprintf("deleted-%d.txt", change))
	w.had = checkoutOf(t, w.deleted)
	w.delete(t, w.deleted)
	w.left = w.delegate(t, fmt.Sprintf("left-%d", change))
}

// delegate has the agent of the home start another agent in a new worktree on the machine, and commits there.
func (w *practiceWorktrees) delegate(t *testing.T, branch string) string {
	t.Helper()
	started, err := w.home.Client().Delegate(protocol.DelegateMessage{
		Cmd: protocol.CmdDelegate, RequestID: branch + "-" + w.host, Host: w.onHost(), Cwd: w.repo, Agent: protocol.Ptr("claude"),
		SourceSessionID: protocol.Ptr(protocol.SessionID(w.home.agentID)),
		Checkout:        &protocol.DelegateCheckout{Kind: protocol.DelegateCheckoutKindNewWorktree, Branch: branch, From: protocol.Ptr("main")},
		Assignment:      protocol.DelegateAssignment{Kind: protocol.DelegateAssignmentKindNew, Brief: protocol.Ptr("Work on " + branch)},
	})
	if err != nil {
		t.Fatalf("delegate into the new worktree %s: %v", branch, err)
	}
	w.LaunchedCarrying(w.home.app.Terminal(string(started.SessionID)))
	commitFile(t, started.Directory, branch+".txt", "work on "+branch+"\n")
	w.requireListed(t, started.Directory)
	return started.Directory
}

// leaveUnfinished changes, stages, deletes and adds files in a checkout whose last commit has the file committed.
func leaveUnfinished(t *testing.T, dir, committed string) {
	t.Helper()
	writeFileAt(t, filepath.Join(dir, committed), "changed after the commit\n")
	writeFileAt(t, filepath.Join(dir, "staged.txt"), "staged\r\nwithout an end")
	gitIn(t, dir, "add", "staged.txt")
	writeFileAt(t, filepath.Join(dir, "staged.txt"), "changed after it was staged\n")
	saveModuleFile(t, filepath.Join(dir, "new", "bytes.bin"), "\x00\xff\x01", 0o755)
	if err := os.Remove(filepath.Join(dir, "README.md")); err != nil {
		t.Fatal(err)
	}
}

var saveChangesToken = regexp.MustCompile(`--save-changes (\S+)`)

// delete removes a worktree as its user does: attn refuses one with unfinished changes and prints the token that
// saves them.
func (w *practiceWorktrees) delete(t *testing.T, path string) {
	t.Helper()
	branch := strings.TrimPrefix(filepath.Base(path), "code--")
	commit := gitIn(t, w.repo, "rev-parse", branch)
	unfinished := gitIn(t, path, "status", "--porcelain") != ""
	remove := func(more ...string) testworld.Result {
		return w.attn(slices.Concat([]string{"worktree", "delete", "--close-sessions"}, more, []string{path})...)
	}
	got := remove()
	if unfinished {
		token := saveChangesToken.FindStringSubmatch(got.Stdout + got.Stderr)
		if got.Code == 0 || token == nil {
			t.Fatalf("attn worktree delete %s with unfinished changes: %+v, want it refused with a token", path, got)
		}
		got = remove("--save-changes", token[1])
	}
	if got.Code != 0 {
		t.Fatalf("attn worktree delete %s: %+v", path, got)
	}
	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Fatalf("the deleted worktree %s is still there: %v", path, err)
	}
	if w.lists(t, path) {
		t.Errorf("attn still lists the deleted worktree %s", path)
	}
	if now := gitIn(t, w.repo, "rev-parse", branch); now != commit {
		t.Errorf("after its worktree was deleted, the branch %s is at %s, want %s", branch, now, commit)
	}
}

func (w *practiceWorktrees) lists(t *testing.T, path string) bool {
	t.Helper()
	var listed protocol.WorktreeListResult
	got := w.attn("worktree", "list", "--json")
	if got.Code != 0 {
		t.Fatalf("attn worktree list: %+v", got)
	}
	got.JSON(t, &listed)
	return slices.ContainsFunc(listed.Worktrees, func(row protocol.Worktree) bool { return row.Path == path })
}

func (w *practiceWorktrees) requireListed(t *testing.T, path string) {
	t.Helper()
	if !w.lists(t, path) {
		t.Errorf("attn does not list the worktree %s", path)
	}
}

func (w *practiceWorktrees) requireAsItWas(t *testing.T) {
	t.Helper()
	w.agent.Input("Is it still five?")
	w.agent.Prompted()
	w.agent.Reply("Still five.")
	w.requireListed(t, w.kept)
	requireSameCheckout(t, w.kept, w.was)
}

// checkoutOf reads each file of a checkout and what git says of it: the branch, the commit, and what is staged and not.
func checkoutOf(t *testing.T, dir string) map[string]string {
	t.Helper()
	out := map[string]string{}
	for _, args := range [][]string{{"rev-parse", "HEAD"}, {"branch", "--show-current"}, {"status", "--porcelain=v2", "--untracked-files=all"}, {"diff", "--binary"}, {"diff", "--cached", "--binary"}} {
		out["git "+strings.Join(args, " ")] = gitIn(t, dir, args...)
	}
	for path, raw := range moduleFolder(t, dir) {
		if path != ".git" {
			out[path] = raw
		}
	}
	return out
}

func requireSameCheckout(t *testing.T, dir string, want map[string]string) {
	t.Helper()
	got := checkoutOf(t, dir)
	if !maps.Equal(got, want) {
		t.Errorf("the worktree %s is\n%q\nwant\n%q", dir, got, want)
	}
}

func commitFile(t *testing.T, dir, name, text string) {
	t.Helper()
	writeFileAt(t, filepath.Join(dir, name), text)
	gitIn(t, dir, "add", name)
	gitIn(t, dir, "commit", "-q", "-m", "Add "+name)
}

func gitIn(t *testing.T, dir string, args ...string) string {
	t.Helper()
	cmd := exec.Command("git", append([]string{"--no-optional-locks", "-C", dir, "-c", "user.name=attn", "-c", "user.email=attn@example.invalid"}, args...)...)
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("git %s: %v: %s", strings.Join(args, " "), err, out)
	}
	return string(out)
}
