package daemon_test

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/protocol"
)

func TestTheSweepRemovesWhatABuildMakesAgainAndKeepsWhatWouldBeLost(t *testing.T) {
	t.Setenv("ATTN_WORKTREE_SWEEP_IDLE_DAYS", "0")
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	shop := newRepo(t, "shop")
	commitFile(t, shop, ".gitignore", "/shopd\n/gen_*.go\n/target/\n.env\n")

	worktree := func(branch string) string { return createWorktree(t, app, shop, branch) }
	cache := func(path string) string {
		writeFile(t, filepath.Join(path, "target", "CACHEDIR.TAG"), "Signature: 8a477f597d28d172789f06886806bc55\n")
		return path
	}
	nest := func(path, name string) string {
		nested := filepath.Join(cache(path), "target", name)
		runGit(t, path, "worktree", "add", "--detach", nested, "main")
		writeFile(t, filepath.Join(nested, "README.md"), "edited by the tool\n")
		return nested
	}

	built := worktree("feat-built")
	writeFile(t, filepath.Join(built, "shopd"), "binary\n")
	writeFile(t, filepath.Join(built, "gen_arm64.go"), "package shop\n")
	private := worktree("feat-private")
	writeFile(t, filepath.Join(private, "shopd"), "binary\n")
	writeFile(t, filepath.Join(private, ".env"), "TOKEN=only-copy\n")
	touring := worktree("feat-touring")
	tour := nest(touring, "tour-base")
	unlandedInside := worktree("feat-unlanded-inside")
	commitFile(t, nest(unlandedInside, "tour-base"), "only-here.txt", "on no branch\n")
	foreignInside := worktree("feat-foreign-inside")
	nest(foreignInside, "experiment")

	writeFile(t, filepath.Join(shop, ".attn", "rebuildable"), "# made by the build\n/shopd\ngen_*.go\ntarget/tour-base/\n")
	runGit(t, shop, "add", ".attn")
	runGit(t, shop, "commit", "-m", "declare what the build makes again")

	refreshWorktrees(t, cli)
	w.awaitJobsSettled()
	left := map[string]string{}
	listed, err := cli.WorktreeList(shop, 0)
	if err != nil {
		t.Fatal(err)
	}
	for _, wt := range listed.Worktrees {
		left[wt.Path] = protocol.Deref(wt.SweepReason)
	}
	for _, path := range []string{built, touring, tour} {
		if why, tracked := left[path]; tracked {
			t.Errorf("the sweep kept %s, which a build makes again: %s", path, why)
		}
		if _, err := os.Stat(path); !os.IsNotExist(err) {
			t.Errorf("%s is still on disk: %v", path, err)
		}
	}
	if registered := runGit(t, shop, "worktree", "list"); strings.Contains(registered, tour) {
		t.Errorf("git still lists the checkout that went with its worktree:\n%s", registered)
	}
	for _, row := range []struct{ path, why, holds string }{
		{private, "ignored .env may hold", ".env"},
		{unlandedInside, "target/tour-base inside it holds commits that are on no branch", "target/tour-base/only-here.txt"},
		{foreignInside, "target/experiment inside it is a worktree of its own", "target/experiment/README.md"},
	} {
		if !strings.Contains(left[row.path], row.why) {
			t.Errorf("%s reads %q; want it kept naming %q", filepath.Base(row.path), left[row.path], row.why)
		}
		if _, err := os.Stat(filepath.Join(row.path, row.holds)); err != nil {
			t.Errorf("the sweep lost %s of %s: %v", row.holds, filepath.Base(row.path), err)
		}
	}
}
