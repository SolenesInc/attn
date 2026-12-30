package main

import (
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
