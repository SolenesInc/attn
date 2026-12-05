package git

import (
	"os"
	"os/exec"
	"path/filepath"
	"reflect"
	"testing"
	"time"
)

func TestARecheckedIndexMatchesAFreshScanAfterEachKindOfChange(t *testing.T) {
	changes := []struct {
		name   string
		change func(t *testing.T, root, recent string, recheck func())
	}{
		{"a clone added at depth 2", func(t *testing.T, root, _ string, _ func()) {
			gitInit(t, filepath.Join(root, "owner", "new"), "https://github.com/owner/new.git")
		}},
		{"a clone added at depth 4 in a new folder", func(t *testing.T, root, _ string, _ func()) {
			gitInit(t, filepath.Join(root, "a", "b", "c", "deep"), "https://github.com/owner/deep.git")
		}},
		{"a clone removed", func(t *testing.T, root, _ string, _ func()) {
			mustRun(t, os.RemoveAll(filepath.Join(root, "owner", "shop")))
		}},
		{"a folder renamed", func(t *testing.T, root, _ string, _ func()) {
			mustRun(t, os.Rename(filepath.Join(root, "owner"), filepath.Join(root, "renamed")))
		}},
		{"an origin changed with git remote set-url", func(t *testing.T, root, _ string, _ func()) {
			gitRun(t, filepath.Join(root, "owner", "shop"), "remote", "set-url", "origin", "git@codeberg.org:owner/shop.git")
		}},
		{"a branch checked out", func(t *testing.T, root, _ string, _ func()) {
			gitRun(t, filepath.Join(root, "owner", "shop"), "checkout", "-q", "-b", "fix")
		}},
		{"a worktree added", func(t *testing.T, root, _ string, _ func()) {
			gitRun(t, filepath.Join(root, "owner", "shop"), "worktree", "add", "-q", "-b", "wt", filepath.Join(root, "owner", "shop--wt"))
		}},
		{"a worktree's branch checked out", func(t *testing.T, root, _ string, _ func()) {
			gitRun(t, filepath.Join(root, "owner", "shop--main"), "checkout", "-q", "-b", "other")
		}},
		{"a clone at a recent location removed and cloned again", func(t *testing.T, _, recent string, recheck func()) {
			mustRun(t, os.RemoveAll(recent))
			recheck()
			gitInit(t, recent, "https://github.com/owner/app.git")
		}},
	}
	for _, tc := range changes {
		t.Run(tc.name, func(t *testing.T) {
			root := t.TempDir()
			shop := filepath.Join(root, "owner", "shop")
			gitInit(t, shop, "https://github.com/owner/shop.git")
			gitRun(t, shop, "worktree", "add", "-q", "-b", "side", filepath.Join(root, "owner", "shop--main"))
			recent := filepath.Join(t.TempDir(), "app")
			gitInit(t, recent, "https://github.com/owner/app.git")
			roots := []ScanRoot{{Path: root, Depth: 4}, {Path: recent}}
			var index CloneIndex
			index.Scan(roots)
			past := time.Now().Add(-time.Hour)
			for _, top := range []string{root, recent} {
				filepath.Walk(top, func(path string, _ os.FileInfo, _ error) error { return os.Chtimes(path, past, past) })
			}
			tc.change(t, root, recent, func() { index.Scan(roots) })
			var fresh CloneIndex
			if got, want := index.Scan(roots), fresh.Scan(roots); !reflect.DeepEqual(got, want) {
				t.Fatalf("after %s the re-checked index differs from a fresh scan\n got: %+v\nwant: %+v", tc.name, got, want)
			}
		})
	}
}

func gitInit(t *testing.T, dir, origin string) {
	t.Helper()
	mustRun(t, os.MkdirAll(dir, 0o755))
	gitRun(t, dir, "init", "-q", "-b", "main")
	gitRun(t, dir, "-c", "user.email=t@example.test", "-c", "user.name=t", "commit", "-q", "--allow-empty", "-m", "start")
	gitRun(t, dir, "remote", "add", "origin", origin)
}

func gitRun(t *testing.T, dir string, args ...string) {
	t.Helper()
	out, err := exec.Command("git", append([]string{"-C", dir}, args...)...).CombinedOutput()
	if err != nil {
		t.Fatalf("git %v: %v\n%s", args, err, out)
	}
}

func mustRun(t *testing.T, err error) {
	t.Helper()
	if err != nil {
		t.Fatal(err)
	}
}
