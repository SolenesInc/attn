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

// practiceWorktrees are the git worktrees of the practice home. An agent works in one through every change. Each daemon
// also leaves one for the next daemon to delete, and deletes one for the next daemon to restore.
type practiceWorktrees struct {
	repo    string
	kept    string
	was     map[string]string
	agentID string
	agent   *fakeagent.Run
	left    string
	deleted string
	had     map[string]string
}

func (h *practiceHome) fillWorktrees(t *testing.T) {
	t.Helper()
	w := &h.worktrees
	w.repo = h.Path("code")
	gitRepo(t, w.repo)
	w.kept = h.Path("code--discount")
	created := testworld.Request(h.app, protocol.CreateWorktreeMessage{Cmd: protocol.CmdCreateWorktree, MainRepo: w.repo, Branch: "discount", Path: protocol.Ptr(w.kept), RequestID: protocol.Ptr("discount")},
		protocol.EventCreateWorktreeResult, func(r protocol.CreateWorktreeResultMessage) bool { return protocol.Deref(r.RequestID) == "discount" })
	if !created.Success {
		t.Fatalf("create the worktree: %s", protocol.Deref(created.Error))
	}
	w.agentID = h.Spawn(h.app, fakeagent.Claude, w.kept)
	w.agent = h.Launched(w.agentID)
	w.agent.Input("Add a discount.")
	w.agent.Prompted()
	commitFile(t, w.kept, "discount.go", "package shop\n")
	leaveUnfinished(t, w.kept, "discount.go")
	w.agent.Reply("The discount is five.")
	w.was = checkoutOf(t, w.kept)
	h.useWorktrees(t, 0)
}

// useWorktrees has the running daemon delete the worktree that the daemon before it left, restore the one that it deleted,
// and leave and delete one of its own.
func (h *practiceHome) useWorktrees(t *testing.T, change int) {
	t.Helper()
	w := &h.worktrees
	if w.left != "" {
		h.requireListed(t, w.left)
		h.deleteWorktree(t, w.left)
		requireStdout(t, h.Run(testworld.Invocation{Args: []string{"worktree", "restore", w.deleted}, Session: h.agentID}), w.deleted)
		h.requireListed(t, w.deleted)
		requireSameCheckout(t, w.deleted, w.had)
	}
	w.deleted = h.delegateIntoWorktree(t, fmt.Sprintf("deleted-%d", change))
	leaveUnfinished(t, w.deleted, fmt.Sprintf("deleted-%d.txt", change))
	w.had = checkoutOf(t, w.deleted)
	h.deleteWorktree(t, w.deleted)
	w.left = h.delegateIntoWorktree(t, fmt.Sprintf("left-%d", change))
}

// delegateIntoWorktree has an agent start in a new worktree and commit there.
func (h *practiceHome) delegateIntoWorktree(t *testing.T, branch string) string {
	t.Helper()
	started, err := h.Client().Delegate(protocol.DelegateMessage{
		Cmd: protocol.CmdDelegate, RequestID: branch, Cwd: h.worktrees.repo, Agent: protocol.Ptr("claude"),
		SourceSessionID: protocol.Ptr(protocol.SessionID(h.agentID)),
		Checkout:        &protocol.DelegateCheckout{Kind: protocol.DelegateCheckoutKindNewWorktree, Branch: branch, From: protocol.Ptr("main")},
		Assignment:      protocol.DelegateAssignment{Kind: protocol.DelegateAssignmentKindNew, Brief: protocol.Ptr("Work on " + branch)},
	})
	if err != nil {
		t.Fatalf("delegate into the new worktree %s: %v", branch, err)
	}
	commitFile(t, started.Directory, branch+".txt", "work on "+branch+"\n")
	h.requireListed(t, started.Directory)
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

// deleteWorktree deletes a worktree as its user does: attn refuses one with unfinished changes and prints the token that
// saves them.
func (h *practiceHome) deleteWorktree(t *testing.T, path string) {
	t.Helper()
	branch := strings.TrimPrefix(filepath.Base(path), "code--")
	commit := gitIn(t, h.worktrees.repo, "rev-parse", branch)
	unfinished := gitIn(t, path, "status", "--porcelain") != ""
	remove := func(more ...string) testworld.Result {
		return h.Run(testworld.Invocation{Args: slices.Concat([]string{"worktree", "delete", "--close-sessions"}, more, []string{path}), Session: h.agentID})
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
	if h.listsWorktree(t, path) {
		t.Errorf("attn still lists the deleted worktree %s", path)
	}
	if now := gitIn(t, h.worktrees.repo, "rev-parse", branch); now != commit {
		t.Errorf("after its worktree was deleted, the branch %s is at %s, want %s", branch, now, commit)
	}
}

func (h *practiceHome) listsWorktree(t *testing.T, path string) bool {
	t.Helper()
	var listed protocol.WorktreeListResult
	h.asAgent(t, &listed, "worktree", "list", "--json")
	return slices.ContainsFunc(listed.Worktrees, func(row protocol.Worktree) bool { return row.Path == path })
}

func (h *practiceHome) requireListed(t *testing.T, path string) {
	t.Helper()
	if !h.listsWorktree(t, path) {
		t.Errorf("attn does not list the worktree %s", path)
	}
}

func (h *practiceHome) requireWorktreeAsItWas(t *testing.T) {
	t.Helper()
	w := &h.worktrees
	w.agent.Input("Is it still five?")
	w.agent.Prompted()
	w.agent.Reply("Still five.")
	h.requireListed(t, w.kept)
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
