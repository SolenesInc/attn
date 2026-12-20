package codex

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

func runCodexTrustGit(t *testing.T, dir string, args ...string) {
	t.Helper()
	cmd := exec.Command("git", args...)
	cmd.Dir = dir
	cmd.Env = append(os.Environ(),
		"GIT_AUTHOR_NAME=Test",
		"GIT_AUTHOR_EMAIL=test@example.com",
		"GIT_COMMITTER_NAME=Test",
		"GIT_COMMITTER_EMAIL=test@example.com",
	)
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("git %v in %s: %v\n%s", args, dir, err, out)
	}
}

func TestAnUnattendedCodexRunTrustsOnlyAFolderTheUserIsKnownToTrust(t *testing.T) {
	root, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	shop := filepath.Join(root, "shop")
	if err := os.MkdirAll(shop, 0o755); err != nil {
		t.Fatal(err)
	}
	runCodexTrustGit(t, shop, "init", "-b", "main")
	runCodexTrustGit(t, shop, "-c", "commit.gpgsign=false", "commit", "--allow-empty", "-m", "start")
	runCodexTrustGit(t, shop, "worktree", "add", "-b", "nightly", filepath.Join(root, "shop--nightly"))
	for _, dir := range []string{"shop/pkg2", "notes"} {
		if err := os.MkdirAll(filepath.Join(root, dir), 0o755); err != nil {
			t.Fatal(err)
		}
	}

	for _, c := range []struct {
		name       string
		folder     string
		userTrusts bool
		saved      map[string]string
		refused    bool
	}{
		{name: "a folder the user trusts", folder: "notes", userTrusts: true},
		{name: "a folder the user is not known to trust", folder: "notes", refused: true},
		{name: "a folder Codex trusts", folder: "notes", saved: map[string]string{"notes": "trusted"}},
		{name: "a subfolder of a repository Codex trusts", folder: "shop/pkg2", saved: map[string]string{"shop": "trusted"}},
		{name: "a worktree of a repository Codex trusts", folder: "shop--nightly", saved: map[string]string{"shop": "trusted"}},
		{name: "a folder Codex trusts inside a repository saved untrusted", folder: "shop/pkg2", saved: map[string]string{"shop/pkg2": "trusted", "shop": "untrusted"}},
		{name: "a folder saved untrusted that the user trusts", folder: "shop", userTrusts: true, saved: map[string]string{"shop": "untrusted"}, refused: true},
		{name: "a subfolder of a repository saved untrusted that the user trusts", folder: "shop/pkg2", userTrusts: true, saved: map[string]string{"shop": "untrusted"}, refused: true},
	} {
		t.Run(c.name, func(t *testing.T) {
			var raw strings.Builder
			for dir, level := range c.saved {
				fmt.Fprintf(&raw, "[projects.%s]\ntrust_level = %q\n", tomlBasicString(filepath.Join(root, dir)), level)
			}
			config, err := parseCodexTrust(filepath.Join(root, "config.toml"), []byte(raw.String()))
			if err != nil {
				t.Fatal(err)
			}
			folder := filepath.Join(root, c.folder)

			err = checkUnattendedCodexFolder(folder, config, c.userTrusts)
			if c.refused {
				if err == nil || !strings.Contains(err.Error(), folder) {
					t.Fatalf("the run was allowed (error %v), want it refused with a reason naming %s", err, folder)
				}
				return
			}
			if err != nil {
				t.Fatalf("the run was refused: %v", err)
			}
		})
	}
}
