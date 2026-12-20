package foldertrust

import (
	"os"
	"os/exec"
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/git"
)

func TestAFolderIsTrustedUnderATrustedRootOrWhereAnAgentOfTheProfileWorked(t *testing.T) {
	root, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	runGit := func(dir string, args ...string) {
		t.Helper()
		cmd := exec.Command("git", append([]string{"-c", "user.name=Test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false"}, args...)...)
		cmd.Dir = dir
		if out, err := cmd.CombinedOutput(); err != nil {
			t.Fatalf("git %v in %s: %v\n%s", args, dir, err, out)
		}
	}
	origins := map[string]string{
		"shop":        "https://github.com/acme/shop.git",
		"shop-review": "git@github.com:Acme/Shop.git",
		"team-shop":   "https://gitlab.example/a/team/shop.git",
		"other-shop":  "https://gitlab.example/b/team/shop.git",
	}
	for _, repo := range []string{"shop", "shop-review", "team-shop", "other-shop", "warehouse", "projects/garden"} {
		dir := filepath.Join(root, repo)
		if err := os.MkdirAll(dir, 0o755); err != nil {
			t.Fatal(err)
		}
		runGit(dir, "init", "-b", "main")
		runGit(dir, "commit", "--allow-empty", "-m", "start")
	}
	runGit(filepath.Join(root, "shop"), "worktree", "add", "-b", "nightly", filepath.Join(root, "shop--nightly"))
	for _, dir := range []string{"shop/pkg1", "shop/pkg2", "notes/drafts", "projects/scratch", "projects-old/scratch", "notebook/crew/keel"} {
		if err := os.MkdirAll(filepath.Join(root, dir), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	originOf := func(repository string) string {
		rel, err := filepath.Rel(root, repository)
		if remote, ok := origins[rel]; err == nil && ok {
			id, _ := git.ParseRemote(remote)
			return id.String()
		}
		return ""
	}
	roots := []string{filepath.Join(root, "projects"), filepath.Join(root, "notebook")}

	for _, c := range []struct {
		name    string
		folder  string
		worked  []string
		trusted bool
	}{
		{name: "a folder under the projects folder nobody worked in", folder: "projects/scratch", trusted: true},
		{name: "the projects folder itself", folder: "projects", trusted: true},
		{name: "a repository under the projects folder nobody worked in", folder: "projects/garden", trusted: true},
		{name: "a folder in the Notebook nobody worked in", folder: "notebook/crew/keel", trusted: true},
		{name: "a folder beside the projects folder whose name starts the same", folder: "projects-old/scratch"},
		{name: "the repository an agent worked in", folder: "shop", worked: []string{"shop"}, trusted: true},
		{name: "a worktree of a repository an agent worked in", folder: "shop--nightly", worked: []string{"shop"}, trusted: true},
		{name: "the repository of a worktree an agent worked in", folder: "shop", worked: []string{"shop--nightly"}, trusted: true},
		{name: "a subfolder of a repository an agent worked in", folder: "shop/pkg2", worked: []string{"shop"}, trusted: true},
		{name: "a subfolder beside the one an agent worked in", folder: "shop/pkg2", worked: []string{"shop/pkg1"}, trusted: true},
		{name: "another clone of a repository an agent worked in", folder: "shop-review", worked: []string{"shop"}, trusted: true},
		{name: "a clone of another repository whose origin ends the same way", folder: "other-shop", worked: []string{"team-shop"}},
		{name: "a repository nobody worked in", folder: "shop", worked: []string{"warehouse", "notes"}},
		{name: "a folder outside any repository an agent worked in", folder: "notes", worked: []string{"notes"}, trusted: true},
		{name: "a subfolder of a folder outside any repository an agent worked in", folder: "notes/drafts", worked: []string{"notes"}},
		{name: "a folder outside any repository nobody worked in", folder: "notes", worked: []string{"shop"}},
	} {
		t.Run(c.name, func(t *testing.T) {
			worked := Worked{}
			for _, dir := range c.worked {
				worked.Directories = append(worked.Directories, filepath.Join(root, dir))
				if origin := originOf(filepath.Join(root, dir)); origin != "" {
					worked.Origins = append(worked.Origins, origin)
				}
			}
			if got := Trusts(filepath.Join(root, c.folder), roots, worked, originOf); got != c.trusted {
				t.Fatalf("trusted = %v, want %v", got, c.trusted)
			}
		})
	}
}
