package foldertrust

import (
	"encoding/json"
	"os"
	"os/exec"
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/git"
)

// testdata/cases.json is what the Rust port in rust/attn-git is checked against too.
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
	for _, dir := range []string{"shop/pkg1", "shop/pkg2", "notes/drafts", "projects/scratch", "projects-old/scratch", "notebook/crew/keel", "downloads/.git", "downloads/invoices", "downloads/photos"} {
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

	var cases []struct {
		Name    string   `json:"name"`
		Folder  string   `json:"folder"`
		Worked  []string `json:"worked"`
		Trusted bool     `json:"trusted"`
	}
	if text, err := os.ReadFile("testdata/cases.json"); err != nil {
		t.Fatal(err)
	} else if err := json.Unmarshal(text, &cases); err != nil {
		t.Fatal(err)
	}
	for _, c := range cases {
		t.Run(c.Name, func(t *testing.T) {
			worked := Worked{}
			for _, dir := range c.Worked {
				worked.Directories = append(worked.Directories, filepath.Join(root, dir))
				if origin := originOf(filepath.Join(root, dir)); origin != "" {
					worked.Origins = append(worked.Origins, origin)
				}
			}
			if got := Trusts(filepath.Join(root, c.Folder), roots, worked, originOf); got != c.Trusted {
				t.Fatalf("trusted = %v, want %v", got, c.Trusted)
			}
		})
	}
}
