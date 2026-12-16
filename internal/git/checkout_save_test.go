package git

import (
	"context"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

type checkoutFixture struct {
	t        *testing.T
	main, wt string
}

func newCheckoutFixture(t *testing.T) *checkoutFixture {
	t.Helper()
	base := canonicalFixturePath(t, t.TempDir())
	fx := &checkoutFixture{t: t, main: filepath.Join(base, "main"), wt: filepath.Join(base, "wt")}
	if err := os.MkdirAll(fx.main, 0o755); err != nil {
		t.Fatal(err)
	}
	runGit(t, fx.main, "init", "-q", "-b", "main")
	fx.write(fx.main, "a/text.txt", "one\ntwo\n")
	fx.write(fx.main, "a/bin.dat", "\x00\x01\xff binary\x00")
	fx.write(fx.main, "a/tool.sh", "#!/bin/sh\n")
	if err := os.Chmod(filepath.Join(fx.main, "a/tool.sh"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink("text.txt", filepath.Join(fx.main, "a/link")); err != nil {
		t.Fatal(err)
	}
	fx.write(fx.main, "b/keep.txt", "keep\n")
	fx.write(fx.main, "web/page.html", "<p>\n")
	runGit(t, fx.main, "add", "-A")
	runGit(t, fx.main, "commit", "-q", "-m", "init")
	runGit(t, fx.main, "worktree", "add", "-q", "-b", "feature", fx.wt)
	fx.write(fx.wt, "a/text.txt", "stashed\n")
	runGit(t, fx.wt, "stash", "push", "-q", "-m", "kept stash")
	return fx
}

func (fx *checkoutFixture) write(dir, path, content string) {
	fx.t.Helper()
	full := filepath.Join(dir, path)
	if err := os.MkdirAll(filepath.Dir(full), 0o755); err != nil {
		fx.t.Fatal(err)
	}
	if err := os.WriteFile(full, []byte(content), 0o644); err != nil {
		fx.t.Fatal(err)
	}
}

func (fx *checkoutFixture) git(dir string, args ...string) string {
	fx.t.Helper()
	out, err := fx.gitTry(dir, args...)
	if err != nil {
		fx.t.Fatalf("git %v: %v\n%s", args, err, out)
	}
	return out
}

func (fx *checkoutFixture) gitTry(dir string, args ...string) (string, error) {
	cmd := exec.Command("git", args...)
	cmd.Dir = dir
	cmd.Env = append(os.Environ(), "GIT_AUTHOR_NAME=test", "GIT_AUTHOR_EMAIL=test@test.com", "GIT_COMMITTER_NAME=test", "GIT_COMMITTER_EMAIL=test@test.com")
	out, err := cmd.CombinedOutput()
	return string(out), err
}

func (fx *checkoutFixture) observe() map[string]string {
	fx.t.Helper()
	gitDir := strings.TrimSpace(fx.git(fx.wt, "rev-parse", "--absolute-git-dir"))
	branch, _ := fx.gitTry(fx.wt, "symbolic-ref", "-q", "HEAD")
	seen := map[string]string{
		"HEAD":            fx.git(fx.wt, "rev-parse", "HEAD"),
		"branch":          branch,
		"branches":        fx.git(fx.main, "for-each-ref", "refs/heads"),
		"stash":           fx.git(fx.main, "stash", "list", "--format=%H %gs"),
		"index":           fx.git(fx.wt, "ls-files", "--stage", "-v", "--sparse"),
		"status":          fx.git(fx.wt, "status", "--porcelain=v1", "--untracked-files=all"),
		"untracked":       fx.git(fx.wt, "ls-files", "--others", "--exclude-standard"),
		"sparse":          readOrEmpty(filepath.Join(gitDir, "info", "sparse-checkout")),
		"config.worktree": readOrEmpty(filepath.Join(gitDir, "config.worktree")),
	}
	err := filepath.WalkDir(fx.wt, func(path string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		rel, _ := filepath.Rel(fx.wt, path)
		if rel == ".git" {
			return nil
		}
		info, err := d.Info()
		if err != nil {
			return err
		}
		switch {
		case d.IsDir():
			seen["dir "+rel] = ""
		case info.Mode()&fs.ModeSymlink != 0:
			target, err := os.Readlink(path)
			seen["link "+rel] = target
			return err
		default:
			content, err := os.ReadFile(path)
			if errors.Is(err, fs.ErrPermission) {
				content, err = []byte("<unreadable>"), nil
			}
			seen[fmt.Sprintf("file %s mode=%v", rel, info.Mode())] = string(content)
			return err
		}
		return nil
	})
	if err != nil {
		fx.t.Fatal(err)
	}
	return seen
}

func readOrEmpty(path string) string {
	content, _ := os.ReadFile(path)
	return string(content)
}

func assertSameCheckout(t *testing.T, want, got map[string]string) {
	t.Helper()
	for key, value := range want {
		if got[key] != value {
			t.Errorf("%s = %q, want %q", key, got[key], value)
		}
	}
	for key := range got {
		if _, ok := want[key]; !ok {
			t.Errorf("unexpected %s = %q", key, got[key])
		}
	}
}

func refuses(t *testing.T, err error, reason string) {
	t.Helper()
	var refusal *Refusal
	if !errors.As(err, &refusal) {
		t.Fatalf("err = %v, want a refusal mentioning %q", err, reason)
	}
	if !strings.Contains(refusal.Error(), reason) {
		t.Fatalf("refusal = %v, want it to mention %q", refusal, reason)
	}
}

func (fx *checkoutFixture) refExists(ref string) bool {
	return strings.TrimSpace(fx.git(fx.main, "for-each-ref", ref)) != ""
}

func TestSavedCheckoutRoundTripsThroughRemovalAndGC(t *testing.T) {
	cases := []struct {
		name    string
		cwd     string
		prepare func(fx *checkoutFixture)
	}{
		{name: "clean"},
		{name: "partial staging and staged deletion", prepare: func(fx *checkoutFixture) {
			fx.write(fx.wt, "a/text.txt", "one\nstaged\n")
			runGit(fx.t, fx.wt, "add", "a/text.txt")
			fx.write(fx.wt, "a/text.txt", "one\nstaged\nthen edited\n")
			runGit(fx.t, fx.wt, "rm", "-q", "b/keep.txt")
			if err := os.Remove(filepath.Join(fx.wt, "web/page.html")); err != nil {
				fx.t.Fatal(err)
			}
		}},
		{name: "binary symlink executable and untracked", cwd: "web/empty", prepare: func(fx *checkoutFixture) {
			fx.write(fx.wt, "a/bin.dat", "\x00\x02\xfe changed\x00")
			if err := os.Chmod(filepath.Join(fx.wt, "a/tool.sh"), 0o644); err != nil {
				fx.t.Fatal(err)
			}
			if err := os.Remove(filepath.Join(fx.wt, "a/link")); err != nil {
				fx.t.Fatal(err)
			}
			if err := os.Symlink("../b/keep.txt", filepath.Join(fx.wt, "a/link")); err != nil {
				fx.t.Fatal(err)
			}
			fx.write(fx.wt, "notes/deep/new.bin", "\x00untracked\xff")
			if err := os.Symlink("../a/text.txt", filepath.Join(fx.wt, "notes/alias")); err != nil {
				fx.t.Fatal(err)
			}
			if err := os.MkdirAll(filepath.Join(fx.wt, "web/empty"), 0o755); err != nil {
				fx.t.Fatal(err)
			}
		}},
		{name: "branch named like a tag", prepare: func(fx *checkoutFixture) {
			runGit(fx.t, fx.main, "tag", "feature", "main")
			fx.write(fx.wt, "a/text.txt", "edit\n")
		}},
		{name: "sparse selection with config.worktree", prepare: func(fx *checkoutFixture) {
			runGit(fx.t, fx.wt, "sparse-checkout", "set", "--no-cone", "/a/", "/web/")
			fx.write(fx.wt, "a/text.txt", "sparse edit\n")
		}},
		{name: "cone sparse selection with a sparse index", prepare: func(fx *checkoutFixture) {
			runGit(fx.t, fx.wt, "sparse-checkout", "init", "--cone", "--sparse-index")
			runGit(fx.t, fx.wt, "sparse-checkout", "set", "a")
			fx.write(fx.wt, "a/text.txt", "sparse index edit\n")
		}},
		{name: "index.sparse in the repository without a sparse checkout", prepare: func(fx *checkoutFixture) {
			runGit(fx.t, fx.main, "config", "index.sparse", "true")
			fx.write(fx.wt, "a/text.txt", "edit\n")
		}},
		{name: "main checkout has its own setup", prepare: func(fx *checkoutFixture) {
			runGit(fx.t, fx.main, "config", "extensions.worktreeConfig", "true")
			runGit(fx.t, fx.main, "config", "--worktree", "user.email", "main@example.com")
			runGit(fx.t, fx.main, "sparse-checkout", "set", "a")
			fx.write(fx.wt, "a/text.txt", "edit\n")
		}},
		{name: "clean checkout while main has its own setup", prepare: func(fx *checkoutFixture) {
			runGit(fx.t, fx.main, "config", "extensions.worktreeConfig", "true")
			runGit(fx.t, fx.main, "config", "--worktree", "user.email", "main@example.com")
			runGit(fx.t, fx.main, "sparse-checkout", "set", "a")
		}},
		{name: "exact permission bits", prepare: func(fx *checkoutFixture) {
			fx.write(fx.wt, "secret.txt", "untracked secret\n")
			fx.write(fx.wt, "group.txt", "untracked shared\n")
			for path, perm := range map[string]os.FileMode{"secret.txt": 0o600, "group.txt": 0o664, "a/text.txt": 0o640, "a/tool.sh": 0o700} {
				if err := os.Chmod(filepath.Join(fx.wt, path), perm); err != nil {
					fx.t.Fatal(err)
				}
			}
		}},
		{name: "tracked directory replaced by a symlink", prepare: func(fx *checkoutFixture) {
			elsewhere := filepath.Join(filepath.Dir(fx.wt), "elsewhere")
			fx.write(elsewhere, "keep.txt", "outside bytes\n")
			if err := os.RemoveAll(filepath.Join(fx.wt, "b")); err != nil {
				fx.t.Fatal(err)
			}
			if err := os.Symlink(elsewhere, filepath.Join(fx.wt, "b")); err != nil {
				fx.t.Fatal(err)
			}
		}},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			fx := newCheckoutFixture(t)
			if tc.prepare != nil {
				tc.prepare(fx)
			}
			before := fx.observe()
			ctx := context.Background()
			c := NewClient()
			ref := "refs/attn/worktrees/g1"

			saved, err := c.SaveCheckout(ctx, fx.wt, ref, tc.cwd)
			if err != nil {
				t.Fatal(err)
			}
			if saved.Branch != "feature" || saved.Head != strings.TrimSpace(before["HEAD"]) {
				t.Fatalf("saved = %+v", saved)
			}
			if err := c.RemoveSavedCheckout(ctx, saved); err != nil {
				t.Fatal(err)
			}
			if _, err := os.Lstat(fx.wt); !errors.Is(err, fs.ErrNotExist) {
				t.Fatalf("checkout still on disk: %v", err)
			}
			if worktrees := fx.git(fx.main, "worktree", "list", "--porcelain"); strings.Contains(worktrees, fx.wt) {
				t.Fatalf("registration kept:\n%s", worktrees)
			}
			if leftovers, _ := filepath.Glob(filepath.Join(filepath.Dir(fx.wt), ".wt.attn-removing-*")); len(leftovers) > 0 {
				t.Fatalf("moved-aside copy kept: %v", leftovers)
			}
			if got := fx.git(fx.main, "for-each-ref", "refs/heads"); got != before["branches"] {
				t.Fatalf("branches = %q, want %q", got, before["branches"])
			}
			runGit(t, fx.main, "gc", "-q", "--prune=now")

			if err := c.RestoreSavedCheckout(ctx, fx.main, saved); err != nil {
				t.Fatal(err)
			}
			assertSameCheckout(t, before, fx.observe())
			if err := c.ReleaseSavedCheckout(ctx, fx.main, saved); err != nil {
				t.Fatal(err)
			}
			if fx.refExists(ref) {
				t.Fatal("ref kept after release")
			}
			if err := c.ReleaseSavedCheckout(ctx, fx.main, saved); err != nil {
				t.Fatalf("second release: %v", err)
			}
		})
	}
}

func TestSaveCheckoutRefusesStateItCannotReproduce(t *testing.T) {
	cases := []struct {
		name    string
		reason  string
		prepare func(fx *checkoutFixture)
	}{
		{name: "intent-to-add", reason: "intent-to-add", prepare: func(fx *checkoutFixture) {
			fx.write(fx.wt, "planned.txt", "later\n")
			runGit(fx.t, fx.wt, "add", "-N", "planned.txt")
		}},
		{name: "worktree-local ref", reason: "worktree-local refs/worktree/x", prepare: func(fx *checkoutFixture) {
			runGit(fx.t, fx.wt, "update-ref", "refs/worktree/x", "HEAD")
		}},
		{name: "assume-unchanged", reason: "index flag", prepare: func(fx *checkoutFixture) {
			runGit(fx.t, fx.wt, "update-index", "--assume-unchanged", "a/text.txt")
		}},
		{name: "skip-worktree without sparse checkout", reason: "skip-worktree without a sparse checkout", prepare: func(fx *checkoutFixture) {
			runGit(fx.t, fx.wt, "update-index", "--skip-worktree", "a/text.txt")
		}},
		{name: "private configuration", reason: "private setting user.email", prepare: func(fx *checkoutFixture) {
			runGit(fx.t, fx.wt, "config", "extensions.worktreeConfig", "true")
			runGit(fx.t, fx.wt, "config", "--worktree", "user.email", "me@example.com")
		}},
		{name: "commit reachable only from the worktree reflog", reason: "reachable only from this worktree's HEAD reflog", prepare: func(fx *checkoutFixture) {
			runGit(fx.t, fx.wt, "checkout", "-q", "--detach")
			runGit(fx.t, fx.wt, "commit", "-q", "--allow-empty", "-m", "orphan")
			runGit(fx.t, fx.wt, "checkout", "-q", "feature")
		}},
		{name: "unresolved conflict", reason: "unresolved conflict in a/text.txt", prepare: func(fx *checkoutFixture) {
			runGit(fx.t, fx.main, "checkout", "-q", "-b", "other")
			fx.write(fx.main, "a/text.txt", "theirs\n")
			runGit(fx.t, fx.main, "commit", "-q", "-am", "theirs")
			fx.write(fx.wt, "a/text.txt", "ours\n")
			runGit(fx.t, fx.wt, "commit", "-q", "-am", "ours")
			fx.gitTry(fx.wt, "merge", "-q", "other")
		}},
		{name: "nested repository", reason: "nested repository vendor/", prepare: func(fx *checkoutFixture) {
			runGit(fx.t, fx.wt, "init", "-q", "vendor")
		}},
		{name: "invalid nested .git directory", reason: "proj/.git/precious.txt is on disk", prepare: func(fx *checkoutFixture) {
			fx.write(fx.wt, "proj/.git/precious.txt", "my only copy\n")
		}},
		{name: "invalid nested .git directory beside other work", reason: "proj/.git/precious.txt is on disk", prepare: func(fx *checkoutFixture) {
			fx.write(fx.wt, "notes/draft.txt", "visible\n")
			fx.write(fx.wt, "proj/.git/precious.txt", "my only copy\n")
		}},
		{name: "broken gitfile", reason: "other/.git is on disk", prepare: func(fx *checkoutFixture) {
			fx.write(fx.wt, "other/.git", "gitdir: /nonexistent/modules/other\n")
			fx.write(fx.wt, "other/src.go", "package other\n")
		}},
		{name: "submodule", reason: "submodule mod is not supported", prepare: func(fx *checkoutFixture) {
			head := strings.TrimSpace(fx.git(fx.wt, "rev-parse", "HEAD"))
			runGit(fx.t, fx.wt, "update-index", "--add", "--cacheinfo", "160000,"+head+",mod")
		}},
		{name: "locked", reason: "locked", prepare: func(fx *checkoutFixture) {
			runGit(fx.t, fx.main, "worktree", "lock", fx.wt)
		}},
		{name: "path git cannot read from stdin", reason: "cannot be named to git hash-object", prepare: func(fx *checkoutFixture) {
			fx.write(fx.wt, `"quoted.txt`, "x")
		}},
		{name: "unreadable file", reason: "cannot read secret.txt", prepare: func(fx *checkoutFixture) {
			fx.write(fx.wt, "secret.txt", "x")
			if err := os.Chmod(filepath.Join(fx.wt, "secret.txt"), 0); err != nil {
				fx.t.Fatal(err)
			}
			fx.t.Cleanup(func() { os.Chmod(filepath.Join(fx.wt, "secret.txt"), 0o600) })
		}},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			fx := newCheckoutFixture(t)
			tc.prepare(fx)
			before := fx.observe()
			_, err := NewClient().SaveCheckout(context.Background(), fx.wt, "refs/attn/worktrees/g1", "")
			refuses(t, err, tc.reason)
			if fx.refExists("refs/attn/worktrees/g1") {
				t.Fatal("refused save left a ref")
			}
			assertSameCheckout(t, before, fx.observe())
		})
	}
}

func TestSaveCheckoutLeavesOutWhatGitLeavesBehindOrRunsBeside(t *testing.T) {
	cases := []struct {
		name    string
		prepare func(fx *checkoutFixture, gitDir string)
		refusal string
	}{
		{name: "AUTO_MERGE a finished merge left", prepare: func(fx *checkoutFixture, gitDir string) {
			fx.write(gitDir, "AUTO_MERGE", fx.git(fx.wt, "rev-parse", "HEAD^{tree}"))
		}},
		{name: "file watcher state", prepare: func(fx *checkoutFixture, gitDir string) {
			fx.write(gitDir, "fsmonitor--daemon/cookies/1-2", "")
			fx.write(gitDir, "fsmonitor--daemon.ipc", "")
		}},
		{name: "REBASE_HEAD a finished rebase left", prepare: func(fx *checkoutFixture, gitDir string) {
			fx.write(gitDir, "REBASE_HEAD", fx.git(fx.wt, "rev-parse", "HEAD"))
		}},
		{name: "leftovers beside a rebase under way", prepare: func(fx *checkoutFixture, gitDir string) {
			fx.write(gitDir, "AUTO_MERGE", fx.git(fx.wt, "rev-parse", "HEAD^{tree}"))
			fx.write(gitDir, "REBASE_HEAD", fx.git(fx.wt, "rev-parse", "HEAD"))
			fx.write(gitDir, "rebase-merge/head-name", "refs/heads/feature\n")
		}, refusal: "a Git operation is in progress (rebase-merge)"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			fx := newCheckoutFixture(t)
			tc.prepare(fx, strings.TrimSpace(fx.git(fx.wt, "rev-parse", "--absolute-git-dir")))
			ctx := context.Background()
			c := NewClient()
			saved, err := c.SaveCheckout(ctx, fx.wt, "refs/attn/worktrees/g1", "")
			if tc.refusal != "" {
				refuses(t, err, tc.refusal)
				return
			}
			if err != nil {
				t.Fatal(err)
			}
			if err := c.RemoveSavedCheckout(ctx, saved); err != nil {
				t.Fatal(err)
			}
			if err := c.RestoreSavedCheckout(ctx, fx.main, saved); err != nil {
				t.Fatal(err)
			}
		})
	}
}

func TestSaveCheckoutRefusesMainCheckoutAndExistingRef(t *testing.T) {
	fx := newCheckoutFixture(t)
	c := NewClient()
	_, err := c.SaveCheckout(context.Background(), fx.main, "refs/attn/worktrees/g1", "")
	refuses(t, err, "main checkout")
	runGit(t, fx.main, "update-ref", "refs/attn/worktrees/taken", "HEAD")
	_, err = c.SaveCheckout(context.Background(), fx.wt, "refs/attn/worktrees/taken", "")
	refuses(t, err, "already exists")
	_, err = c.SaveCheckout(context.Background(), fx.wt, "refs/attn/worktrees/g1", "../outside")
	refuses(t, err, "not inside the checkout")
}

func TestRemoveSavedCheckoutHandlesRelativeRegistration(t *testing.T) {
	fx := newCheckoutFixture(t)
	runGit(t, fx.main, "worktree", "remove", "--force", fx.wt)
	runGit(t, fx.main, "worktree", "add", "-q", "--relative-paths", fx.wt, "feature")
	fx.write(fx.wt, "a/text.txt", "unsaved edit\n")
	before := fx.observe()
	ctx := context.Background()
	c := NewClient()
	saved, err := c.SaveCheckout(ctx, fx.wt, "refs/attn/worktrees/g1", "")
	if err != nil {
		t.Fatal(err)
	}
	if err := c.RemoveSavedCheckout(ctx, saved); err != nil {
		t.Fatal(err)
	}
	if err := c.RestoreSavedCheckout(ctx, fx.main, saved); err != nil {
		t.Fatal(err)
	}
	assertSameCheckout(t, before, fx.observe())
}

func TestSavedCheckoutLeavesUnfetchedBlobsInAPartialClone(t *testing.T) {
	origin := newCheckoutFixture(t)
	runGit(t, origin.main, "config", "uploadpack.allowFilter", "true")
	base := filepath.Dir(origin.main)
	fx := &checkoutFixture{t: t, main: filepath.Join(base, "clone"), wt: filepath.Join(base, "clone-wt")}
	runGit(t, base, "clone", "-q", "--filter=blob:none", "--no-checkout", "file://"+origin.main, fx.main)
	runGit(t, fx.main, "worktree", "add", "-q", "--no-checkout", "-b", "feature", fx.wt, "origin/main")
	runGit(t, fx.wt, "sparse-checkout", "set", "--no-cone", "/a/")
	runGit(t, fx.wt, "reset", "-q", "--hard")
	fx.write(fx.wt, "a/text.txt", "edit\n")
	missing := func() string {
		return fx.git(fx.main, "rev-list", "--objects", "--missing=print", "origin/main")
	}
	unfetched := missing()
	if !strings.Contains(unfetched, "?") {
		t.Fatalf("fixture fetched every blob:\n%s", unfetched)
	}
	before := fx.observe()
	ctx := context.Background()
	c := NewClient()
	saved, err := c.SaveCheckout(ctx, fx.wt, "refs/attn/worktrees/g1", "")
	if err != nil {
		t.Fatal(err)
	}
	if err := c.RemoveSavedCheckout(ctx, saved); err != nil {
		t.Fatal(err)
	}
	if err := c.RestoreSavedCheckout(ctx, fx.main, saved); err != nil {
		t.Fatal(err)
	}
	assertSameCheckout(t, before, fx.observe())
	if got := missing(); got != unfetched {
		t.Fatalf("blobs were fetched:\n%s\nwant still missing:\n%s", got, unfetched)
	}
}

func TestRemoveSavedCheckoutKeepsWorkThatChangedOrCannotBeVerified(t *testing.T) {
	cases := []struct {
		name   string
		dirty  bool
		reason string
		change func(fx *checkoutFixture, saved SavedCheckout)
	}{
		{name: "new file in a clean checkout", reason: "untracked files has late.txt", change: func(fx *checkoutFixture, _ SavedCheckout) {
			fx.write(fx.wt, "late.txt", "late\n")
		}},
		{name: "new file in a dirty checkout", dirty: true, reason: "untracked files has late.txt", change: func(fx *checkoutFixture, _ SavedCheckout) {
			fx.write(fx.wt, "late.txt", "late\n")
		}},
		{name: "open writer appends", dirty: true, reason: "working tree differs at a/text.txt", change: func(fx *checkoutFixture, _ SavedCheckout) {
			file, err := os.OpenFile(filepath.Join(fx.wt, "a/text.txt"), os.O_APPEND|os.O_WRONLY, 0)
			if err != nil {
				fx.t.Fatal(err)
			}
			defer file.Close()
			if _, err := file.WriteString("appended\n"); err != nil {
				fx.t.Fatal(err)
			}
		}},
		{name: "staged after saving", dirty: true, reason: "index differs at a/text.txt", change: func(fx *checkoutFixture, _ SavedCheckout) {
			runGit(fx.t, fx.wt, "add", "a/text.txt")
		}},
		{name: "ignored path not disposable", reason: "ignored build/ is not disposable", change: func(fx *checkoutFixture, _ SavedCheckout) {
			fx.write(fx.wt, "build/out.o", "obj")
			common := strings.TrimSpace(fx.git(fx.wt, "rev-parse", "--path-format=absolute", "--git-common-dir"))
			fx.write(common, "info/exclude", "build/\n")
		}},
		{name: "invalid nested .git in a clean checkout", reason: "proj/.git/precious.txt is on disk", change: func(fx *checkoutFixture, _ SavedCheckout) {
			fx.write(fx.wt, "proj/.git/precious.txt", "my only copy\n")
		}},
		{name: "invalid nested .git in a dirty checkout", dirty: true, reason: "proj/.git/precious.txt is on disk", change: func(fx *checkoutFixture, _ SavedCheckout) {
			fx.write(fx.wt, "proj/.git/precious.txt", "my only copy\n")
		}},
		{name: "permission changed after saving", dirty: true, reason: "working tree differs at a/text.txt", change: func(fx *checkoutFixture, _ SavedCheckout) {
			if err := os.Chmod(filepath.Join(fx.wt, "a/text.txt"), 0o600); err != nil {
				fx.t.Fatal(err)
			}
		}},
		{name: "taken move-aside path", dirty: true, reason: "already exists", change: func(fx *checkoutFixture, saved SavedCheckout) {
			fx.write(filepath.Dir(fx.wt), ".wt.attn-removing-"+saved.Commit[:12]+"/x", "someone else's")
		}},
		{name: "generation lost an object", dirty: true, reason: "incomplete", change: func(fx *checkoutFixture, _ SavedCheckout) {
			oid := strings.TrimSpace(fx.git(fx.wt, "hash-object", "--no-filters", "a/text.txt"))
			common := strings.TrimSpace(fx.git(fx.main, "rev-parse", "--path-format=absolute", "--git-common-dir"))
			if err := os.Remove(filepath.Join(common, "objects", oid[:2], oid[2:])); err != nil {
				fx.t.Fatal(err)
			}
		}},
		{name: "ref moved", reason: "points at", change: func(fx *checkoutFixture, saved SavedCheckout) {
			runGit(fx.t, fx.main, "update-ref", saved.Ref, saved.Head)
		}},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			fx := newCheckoutFixture(t)
			if tc.dirty {
				fx.write(fx.wt, "a/text.txt", "unsaved edit\n")
			}
			ctx := context.Background()
			c := NewClient()
			saved, err := c.SaveCheckout(ctx, fx.wt, "refs/attn/worktrees/g1", "")
			if err != nil {
				t.Fatal(err)
			}
			tc.change(fx, saved)
			before := fx.observe()
			err = c.RemoveSavedCheckout(ctx, saved)
			refuses(t, err, tc.reason)
			assertSameCheckout(t, before, fx.observe())
		})
	}
}

func TestRemoveSavedCheckoutDropsOnlyWhatABuildRecreates(t *testing.T) {
	const tag = "Signature: 8a477f597d28d172789f06886806bc55\n# cargo\n"
	cases := []struct {
		name    string
		ignore  string
		setup   func(fx *checkoutFixture, outside string)
		dropped []string
		kept    string
	}{
		{name: "cargo target beside its manifest", ignore: "/target/\n", setup: func(fx *checkoutFixture, _ string) {
			fx.write(fx.wt, "target/CACHEDIR.TAG", tag)
			fx.write(fx.wt, "target/debug/app", "binary")
		}, dropped: []string{"target"}},
		{name: "pnpm install beside package.json and finder litter", ignore: "node_modules/\n.DS_Store\n", setup: func(fx *checkoutFixture, _ string) {
			fx.write(fx.wt, "web/package.json", "{}")
			fx.write(fx.wt, "web/node_modules/.modules.yaml", "x")
			fx.write(fx.wt, "web/node_modules/left-pad/index.js", "x")
			fx.write(fx.wt, ".DS_Store", "x")
		}, dropped: []string{"web/node_modules", ".DS_Store"}},
		{name: "symlinked install drops only the link", ignore: "node_modules\n", setup: func(fx *checkoutFixture, outside string) {
			fx.write(fx.wt, "package.json", "{}")
			fx.write(outside, "shared/left-pad/index.js", "shared cache")
			if err := os.Symlink(filepath.Join(outside, "shared"), filepath.Join(fx.wt, "node_modules")); err != nil {
				fx.t.Fatal(err)
			}
		}, dropped: []string{"node_modules"}},
		{name: "bazel convenience links beside the workspace file", ignore: "/bazel-*\n", setup: func(fx *checkoutFixture, outside string) {
			fx.write(fx.wt, "MODULE.bazel", "module(name = \"shop\")")
			fx.write(outside, "execroot/shop/bazel-out/app", "binary")
			for _, link := range []string{"bazel-bin", "bazel-out", "bazel-testlogs", "bazel-shop"} {
				if err := os.Symlink(filepath.Join(outside, "execroot/shop"), filepath.Join(fx.wt, link)); err != nil {
					fx.t.Fatal(err)
				}
			}
		}, dropped: []string{"bazel-bin", "bazel-out", "bazel-testlogs", "bazel-shop"}},
		{name: "bazel link with no workspace file", ignore: "/bazel-*\n", setup: func(fx *checkoutFixture, outside string) {
			fx.write(outside, "notes", "x")
			if err := os.Symlink(filepath.Join(outside, "notes"), filepath.Join(fx.wt, "bazel-notes")); err != nil {
				fx.t.Fatal(err)
			}
		}, kept: "ignored bazel-notes is not disposable"},
		{name: "pnpm workspace member install and compiled python", ignore: "node_modules/\n__pycache__/\n", setup: func(fx *checkoutFixture, _ string) {
			fx.write(fx.wt, "pnpm-workspace.yaml", "packages: ['services/*']")
			fx.write(fx.wt, "package.json", "{}")
			fx.write(fx.wt, "node_modules/.modules.yaml", "x")
			fx.write(fx.wt, "services/auth/package.json", "{}")
			fx.write(fx.wt, "tools/lint.py", "pass")
			fx.write(fx.wt, "services/auth/node_modules/left-pad/index.js", "x")
			fx.write(fx.wt, "tools/__pycache__/lint.cpython-312.pyc", "x")
		}, dropped: []string{"node_modules", "services/auth/node_modules", "tools/__pycache__"}},
		{name: "member install outside any pnpm workspace", ignore: "node_modules/\n", setup: func(fx *checkoutFixture, _ string) {
			fx.write(fx.wt, "package.json", "{}")
			fx.write(fx.wt, "node_modules/.modules.yaml", "x")
			fx.write(fx.wt, "services/auth/package.json", "{}")
			fx.write(fx.wt, "services/auth/node_modules/left-pad/index.js", "x")
		}, kept: "ignored services/auth/node_modules/ is not disposable"},
		{name: "pycache holding a note", ignore: "__pycache__/\n", setup: func(fx *checkoutFixture, _ string) {
			fx.write(fx.wt, "tools/lint.py", "pass")
			fx.write(fx.wt, "tools/__pycache__/lint.cpython-312.pyc", "x")
			fx.write(fx.wt, "tools/__pycache__/notes.txt", "mine")
		}, kept: "ignored tools/__pycache__/ is not disposable"},
		{name: "cache that ignores itself", ignore: "", setup: func(fx *checkoutFixture, _ string) {
			fx.write(fx.wt, ".ruff_cache/.gitignore", "*\n")
			fx.write(fx.wt, ".ruff_cache/CACHEDIR.TAG", tag)
			fx.write(fx.wt, ".ruff_cache/0.17.0/12345", "x")
		}, dropped: []string{".ruff_cache/0.17.0", ".ruff_cache/CACHEDIR.TAG"}},
		{name: "private env file", ignore: ".env\n", setup: func(fx *checkoutFixture, _ string) {
			fx.write(fx.wt, ".env", "TOKEN=only-copy")
		}, kept: "ignored .env is not disposable"},
		{name: "folder mixing build output with notes", ignore: "scratch/\n", setup: func(fx *checkoutFixture, _ string) {
			fx.write(fx.wt, "scratch/target/CACHEDIR.TAG", tag)
			fx.write(fx.wt, "scratch/notes.md", "my only copy")
		}, kept: "ignored scratch/ is not disposable"},
		{name: "target without the cache tag", ignore: "/target/\n", setup: func(fx *checkoutFixture, _ string) {
			fx.write(fx.wt, "Cargo.toml", "[package]")
			fx.write(fx.wt, "target/release-notes.md", "hand written")
		}, kept: "ignored target/ is not disposable"},
		{name: "install with no manifest beside it", ignore: "node_modules/\n", setup: func(fx *checkoutFixture, _ string) {
			fx.write(fx.wt, "node_modules/.package-lock.json", "{}")
		}, kept: "ignored node_modules/ is not disposable"},
		{name: "symlink under a private name", ignore: ".env\n", setup: func(fx *checkoutFixture, outside string) {
			fx.write(outside, "secrets.env", "TOKEN=x")
			if err := os.Symlink(filepath.Join(outside, "secrets.env"), filepath.Join(fx.wt, ".env")); err != nil {
				fx.t.Fatal(err)
			}
		}, kept: "ignored .env is not disposable"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			fx := newCheckoutFixture(t)
			outside := canonicalFixturePath(t, t.TempDir())
			fx.write(fx.wt, ".gitignore", tc.ignore)
			runGit(t, fx.wt, "add", ".gitignore")
			runGit(t, fx.wt, "commit", "-q", "-m", "ignore")
			tc.setup(fx, outside)
			runGit(t, fx.wt, "add", "-A")
			runGit(t, fx.wt, "commit", "-q", "--allow-empty", "-m", "manifests")
			ctx := context.Background()
			c := NewClient()
			saved, err := c.SaveCheckout(ctx, fx.wt, "refs/attn/worktrees/g1", "")
			if err != nil {
				t.Fatal(err)
			}
			before := fx.observe()
			err = c.RemoveSavedCheckout(ctx, saved)
			if tc.kept != "" {
				refuses(t, err, tc.kept)
				assertSameCheckout(t, before, fx.observe())
				return
			}
			if err != nil {
				t.Fatal(err)
			}
			if err := c.RestoreSavedCheckout(ctx, fx.main, saved); err != nil {
				t.Fatal(err)
			}
			for _, dropped := range tc.dropped {
				if _, err := os.Lstat(filepath.Join(fx.wt, dropped)); !errors.Is(err, fs.ErrNotExist) {
					t.Fatalf("%s came back with the checkout: %v", dropped, err)
				}
			}
			if content, err := os.ReadFile(filepath.Join(outside, "shared/left-pad/index.js")); tc.name == "symlinked install drops only the link" && (err != nil || string(content) != "shared cache") {
				t.Fatalf("the link's target changed: %q %v", content, err)
			}
		})
	}
}

func TestRestoreSavedCheckoutRefusesConflictsWithoutChangingAnything(t *testing.T) {
	cases := []struct {
		name   string
		reason string
		change func(fx *checkoutFixture)
	}{
		{name: "path taken", reason: "is taken", change: func(fx *checkoutFixture) {
			fx.write(fx.wt, "newcomer.txt", "mine")
		}},
		{name: "branch moved", reason: "branch feature moved", change: func(fx *checkoutFixture) {
			runGit(fx.t, fx.main, "commit", "-q", "--allow-empty", "-m", "elsewhere")
			runGit(fx.t, fx.main, "branch", "-f", "feature", "main")
		}},
		{name: "branch checked out elsewhere", reason: "git worktree add", change: func(fx *checkoutFixture) {
			runGit(fx.t, fx.main, "worktree", "add", "-q", filepath.Join(filepath.Dir(fx.wt), "other"), "feature")
		}},
		{name: "branch deleted", reason: "no longer exists", change: func(fx *checkoutFixture) {
			runGit(fx.t, fx.main, "branch", "-D", "feature")
		}},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			fx := newCheckoutFixture(t)
			fx.write(fx.wt, "a/text.txt", "unsaved edit\n")
			ctx := context.Background()
			c := NewClient()
			saved, err := c.SaveCheckout(ctx, fx.wt, "refs/attn/worktrees/g1", "")
			if err != nil {
				t.Fatal(err)
			}
			if err := c.RemoveSavedCheckout(ctx, saved); err != nil {
				t.Fatal(err)
			}
			tc.change(fx)
			worktrees := fx.git(fx.main, "worktree", "list", "--porcelain")
			refuses(t, c.RestoreSavedCheckout(ctx, fx.main, saved), tc.reason)
			if got := fx.git(fx.main, "worktree", "list", "--porcelain"); got != worktrees {
				t.Fatalf("worktrees changed:\n%s\nwant\n%s", got, worktrees)
			}
			if !fx.refExists(saved.Ref) {
				t.Fatal("refused restore dropped the saved ref")
			}
		})
	}
}

func TestInterruptedRemovalResumes(t *testing.T) {
	cases := []struct {
		name, stage string
		resume      bool
		reason      string
	}{
		{name: "moved aside, then removed again", stage: "removing", resume: true},
		{name: "moved aside, then restored", stage: "removing", reason: "interrupted removal"},
		{name: "verified, then removed again", stage: "removed", resume: true},
		{name: "verified, then restored", stage: "removed"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			fx := newCheckoutFixture(t)
			fx.write(fx.wt, "a/text.txt", "unsaved edit\n")
			fx.write(fx.wt, "notes.txt", "untracked\n")
			before := fx.observe()
			ctx := context.Background()
			c := NewClient()
			saved, err := c.SaveCheckout(ctx, fx.wt, "refs/attn/worktrees/g1", "")
			if err != nil {
				t.Fatal(err)
			}
			interrupted := filepath.Join(filepath.Dir(fx.wt), ".wt.attn-"+tc.stage+"-"+saved.Commit[:12])
			if err := os.Rename(fx.wt, interrupted); err != nil {
				t.Fatal(err)
			}
			if tc.resume {
				if err := c.RemoveSavedCheckout(ctx, saved); err != nil {
					t.Fatal(err)
				}
				if exists(interrupted) || exists(saved.GitDir) {
					t.Fatalf("resumed removal left %s or %s", interrupted, saved.GitDir)
				}
				if err := c.RemoveSavedCheckout(ctx, saved); err != nil {
					t.Fatalf("removing a finished removal again: %v", err)
				}
			}
			err = c.RestoreSavedCheckout(ctx, fx.main, saved)
			if tc.reason != "" {
				refuses(t, err, tc.reason)
				if !exists(interrupted) {
					t.Fatal("refused restore dropped the moved-aside checkout")
				}
				return
			}
			if err != nil {
				t.Fatal(err)
			}
			assertSameCheckout(t, before, fx.observe())
			if exists(interrupted) {
				t.Fatalf("%s kept after restore", interrupted)
			}
		})
	}
}

func TestSavedCheckoutLossReportsStagedDeletionBytesAndPreservesCachedRemoval(t *testing.T) {
	fx := newCheckoutFixture(t)
	ctx := context.Background()
	c := NewClient()

	addedBody := "staged-then-removed\n"
	fx.write(fx.wt, "added.txt", addedBody)
	runGit(t, fx.wt, "add", "added.txt")
	if err := os.Remove(filepath.Join(fx.wt, "added.txt")); err != nil {
		t.Fatal(err)
	}

	modifiedBody := "modified-then-removed\n"
	fx.write(fx.wt, "a/text.txt", modifiedBody)
	runGit(t, fx.wt, "add", "a/text.txt")
	if err := os.Remove(filepath.Join(fx.wt, "a/text.txt")); err != nil {
		t.Fatal(err)
	}

	cachedBody := "keep\n"
	runGit(t, fx.wt, "rm", "-q", "--cached", "b/keep.txt")

	saved, err := c.SaveCheckout(ctx, fx.wt, "refs/attn/worktrees/g-loss", "")
	if err != nil {
		t.Fatal(err)
	}
	loss, err := c.SavedCheckoutLoss(ctx, fx.main, saved)
	if err != nil {
		t.Fatal(err)
	}
	if !loss.Held {
		t.Fatalf("loss.Held = false; want true")
	}
	got := map[string]int64{}
	for _, file := range loss.Files {
		got[file.Status+" "+file.Path] = file.Bytes
	}
	want := map[string]int64{
		"AD added.txt":  int64(len(addedBody)),
		"MD a/text.txt": int64(len(modifiedBody)),
		"D  b/keep.txt": 0,
		"?? b/keep.txt": int64(len(cachedBody)),
	}
	if len(got) != len(want) {
		t.Fatalf("loss.Files = %+v; want %+v", loss.Files, want)
	}
	for k, wantBytes := range want {
		if gotBytes, ok := got[k]; !ok || gotBytes != wantBytes {
			t.Errorf("entry %q = (%v, %d bytes); want (true, %d bytes); all=%+v", k, ok, gotBytes, wantBytes, loss.Files)
		}
	}

	if err := os.RemoveAll(fx.main); err != nil {
		t.Fatal(err)
	}
	missingLoss, err := c.SavedCheckoutLoss(ctx, fx.main, saved)
	if err != nil {
		t.Fatalf("SavedCheckoutLoss with missing main repo: %v", err)
	}
	if missingLoss.Held || missingLoss.Token == "" || len(missingLoss.Files) != 0 || len(missingLoss.Commits) != 0 {
		t.Errorf("SavedCheckoutLoss with missing main repo = %+v; want unheld with token and no loss", missingLoss)
	}
}

func TestSaveCheckoutIgnoresPrunedReflogOIDs(t *testing.T) {
	fx := newCheckoutFixture(t)
	ctx := context.Background()
	c := NewClient()

	gitDir := strings.TrimSpace(fx.git(fx.wt, "rev-parse", "--absolute-git-dir"))
	commonDir := strings.TrimSpace(fx.git(fx.wt, "rev-parse", "--path-format=absolute", "--git-common-dir"))
	head := strings.TrimSpace(fx.git(fx.wt, "rev-parse", "HEAD"))
	prunedOwn := strings.Repeat("1", 40)
	prunedCommon := strings.Repeat("2", 40)

	appendReflog := func(path, line string) {
		t.Helper()
		f, err := os.OpenFile(path, os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o644)
		if err != nil {
			t.Fatal(err)
		}
		defer f.Close()
		if _, err := f.WriteString(line); err != nil {
			t.Fatal(err)
		}
	}
	appendReflog(filepath.Join(gitDir, "logs", "HEAD"), fmt.Sprintf("%s %s test <test@example.com> 1700000000 +0000\tpruned\n", prunedOwn, head))
	appendReflog(filepath.Join(commonDir, "logs", "HEAD"), fmt.Sprintf("%s %s test <test@example.com> 1700000000 +0000\tpruned\n", prunedCommon, head))

	saved, err := c.SaveCheckout(ctx, fx.wt, "refs/attn/worktrees/g-pruned", "")
	if err != nil {
		t.Fatalf("SaveCheckout with pruned reflog OIDs failed: %v", err)
	}
	if err := c.ReleaseSavedCheckout(ctx, fx.main, saved); err != nil {
		t.Fatal(err)
	}

	runGit(t, fx.wt, "checkout", "-q", "--detach")
	runGit(t, fx.wt, "commit", "-q", "--allow-empty", "-m", "real reflog orphan")
	runGit(t, fx.wt, "checkout", "-q", "feature")
	_, err = c.SaveCheckout(ctx, fx.wt, "refs/attn/worktrees/g-orphan", "")
	refuses(t, err, "reachable only from this worktree's HEAD reflog")
}

func TestRestoreSavedCheckoutCleansUpLeftoverGitDirWithoutRemovedCopy(t *testing.T) {
	fx := newCheckoutFixture(t)
	fx.write(fx.wt, "a/text.txt", "unsaved edit\n")
	before := fx.observe()
	ctx := context.Background()
	c := NewClient()

	saved, err := c.SaveCheckout(ctx, fx.wt, "refs/attn/worktrees/g-gitdir", "")
	if err != nil {
		t.Fatal(err)
	}
	if err := os.RemoveAll(fx.wt); err != nil {
		t.Fatal(err)
	}
	if !exists(saved.GitDir) {
		t.Fatalf("expected leftover gitdir %s to remain before restore", saved.GitDir)
	}
	if err := c.RestoreSavedCheckout(ctx, fx.main, saved); err != nil {
		t.Fatalf("RestoreSavedCheckout with leftover gitdir: %v", err)
	}
	assertSameCheckout(t, before, fx.observe())
}
