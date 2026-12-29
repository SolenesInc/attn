package main

import (
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

type testRepository struct {
	t    *testing.T
	root string
}

func newTestRepository(t *testing.T) *testRepository {
	t.Helper()
	repo := &testRepository{t: t, root: t.TempDir()}
	repo.git("init", "-q", "-b", "main")
	repo.git("config", "user.name", "Release Test")
	repo.git("config", "user.email", "release@example.com")
	repo.write("VERSION", "0.11.1\n")
	repo.write("CHANGELOG.md", "# Changelog\n\n## [2026-08-01]\n\n- Earlier release.\n")
	repo.commit("baseline")
	return repo
}

func (repo *testRepository) git(args ...string) string {
	repo.t.Helper()
	command := exec.Command("git", args...)
	command.Dir = repo.root
	out, err := command.CombinedOutput()
	if err != nil {
		repo.t.Fatalf("git %s: %v\n%s", strings.Join(args, " "), err, out)
	}
	return strings.TrimSpace(string(out))
}

func (repo *testRepository) write(path, content string) {
	repo.t.Helper()
	fullPath := filepath.Join(repo.root, path)
	if err := os.MkdirAll(filepath.Dir(fullPath), 0o755); err != nil {
		repo.t.Fatal(err)
	}
	if err := os.WriteFile(fullPath, []byte(content), 0o644); err != nil {
		repo.t.Fatal(err)
	}
}

func (repo *testRepository) commit(subject string) string {
	repo.t.Helper()
	repo.git("add", "-A")
	repo.git("commit", "-q", "-m", subject)
	return repo.git("rev-parse", "HEAD")
}

func (repo *testRepository) landRelease(version, released string) string {
	repo.t.Helper()
	repo.write("CHANGELOG.md", "# Changelog\n\n## [2026-08-28]\n\n- This release.\n\n"+
		"<!-- changelog-commits: 0123abcd.."+released+" -->\n\n---\n\n## [2026-08-01]\n\n- Earlier release.\n\n"+
		"<!-- changelog-commits: ..0123abcd -->\n")
	repo.write("VERSION", version+"\n")
	return repo.commit("chore(release): prepare v" + version)
}

func TestTheNextReleaseCompilesWhatLandedDuringThisOne(t *testing.T) {
	repo := newTestRepository(t)
	repo.write("released.txt", "released change\n")
	released := repo.commit("fix(release): released change on main")
	repo.write("later.txt", "later work\n")
	repo.commit("fix(queue): later work")
	head := repo.landRelease("0.12.0", released)
	fakeAttn(t, nil)

	if got, want := repo.releaseTrain("notes", "range"), "<!-- changelog-commits: "+released+".."+head+" -->\n"; got != want {
		t.Fatalf("next release range = %q, want %q", got, want)
	}
	parts := repo.noteParts()
	if len(parts) != 1 {
		t.Fatalf("got %d parts, want 1", len(parts))
	}
	rendered := parts[0]
	if !strings.HasPrefix(rendered, "Part 1 of 1 of the 1 commits since the last release") || !strings.Contains(rendered, "fix(queue): later work") {
		t.Fatalf("next release notes do not hold exactly the work that landed during this one:\n%s", rendered)
	}
	if strings.Contains(rendered, "released change on main") {
		t.Fatalf("next release notes repeat this release's work:\n%s", rendered)
	}
}

func TestTwoReleasesOfOneDayLeaveTheCommitsOfTheLaterOneBehind(t *testing.T) {
	repo := newTestRepository(t)
	repo.write("CHANGELOG.md", "# Changelog\n\n## [2026-08-28]\n\n- Both.\n\n"+
		"<!-- changelog-commits: aaaa..bbbb -->\n\n<!-- changelog-commits: bbbb..cccc -->\n\n---\n\n## [2026-08-01]\n\n"+
		"<!-- changelog-commits: ..aaaa -->\n")
	head := repo.commit("chore(release): prepare v0.12.1")

	if got, want := repo.releaseTrain("notes", "range"), "<!-- changelog-commits: cccc.."+head+" -->\n"; got != want {
		t.Fatalf("range = %q, want %q", got, want)
	}
}

func TestNotesOfAReleasedCommitAreRefused(t *testing.T) {
	repo := newTestRepository(t)
	repo.landRelease("0.12.0", repo.git("rev-parse", "HEAD"))
	t.Chdir(repo.root)

	err := run([]string{"notes", "split", t.TempDir()}, io.Discard)
	if err == nil || !strings.Contains(err.Error(), "no commit since the last release") {
		t.Fatalf("notes of a released commit: %v", err)
	}
}
