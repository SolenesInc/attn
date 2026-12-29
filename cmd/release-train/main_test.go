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

func (repo *testRepository) writeManifest(manifest candidateManifest) {
	repo.t.Helper()
	repo.write(defaultManifestPath, "version: "+manifest.Version+"\nmain_sha: "+manifest.MainSHA+"\n")
}

func (repo *testRepository) prepareCandidate() (mainSHA, headSHA string) {
	repo.t.Helper()
	repo.write("accepted.txt", "accepted change\n")
	mainSHA = repo.commit("fix(release): accepted change on main")
	repo.git("switch", "-q", "-c", "release/v0.12.0")
	compiled, err := releaseRangeAt(repo.root, mainSHA)
	if err != nil {
		repo.t.Fatal(err)
	}
	if err := setVersions(repo.root, "0.12.0"); err != nil {
		repo.t.Fatal(err)
	}
	repo.write("CHANGELOG.md", "# Changelog\n\n## [2026-08-28]\n\n- Accepted change.\n\n"+compiled.marker()+"\n")
	repo.writeManifest(candidateManifest{Version: "0.12.0", MainSHA: mainSHA})
	headSHA = repo.commit("prepare release")
	return mainSHA, headSHA
}

func (repo *testRepository) mergeRelease() (mergeSHA string) {
	repo.t.Helper()
	repo.git("switch", "-q", "main")
	repo.git("merge", "-q", "--no-ff", "-m", "Merge release/v0.12.0", "release/v0.12.0")
	return repo.git("rev-parse", "HEAD")
}

func (repo *testRepository) validateRelease(head, reviewed string) error {
	repo.t.Helper()
	repo.t.Chdir(repo.root)
	return run([]string{"release", "validate", "--head", head, "--main", "main", "--reviewed", reviewed}, io.Discard)
}

func TestManifestValidation(t *testing.T) {
	sha := strings.Repeat("a", 40)
	cases := []struct {
		name    string
		body    string
		wantErr string
	}{
		{name: "release", body: "version: 1.2.3\nmain_sha: " + sha + "\n"},
		{name: "bad version", body: "version: v1.2\nmain_sha: " + sha + "\n", wantErr: "version must look like"},
		{name: "short sha", body: "version: 1.2.3\nmain_sha: abc123\n", wantErr: "full commit SHA"},
		{name: "retired train field", body: "version: 1.2.3\nkind: promotion\nmain_sha: " + sha + "\n", wantErr: "field kind not found"},
		{name: "second document", body: "version: 1.2.3\nmain_sha: " + sha + "\n---\nversion: 1.2.4\n", wantErr: "more than one YAML document"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			path := filepath.Join(t.TempDir(), "candidate.yml")
			if err := os.WriteFile(path, []byte(tc.body), 0o644); err != nil {
				t.Fatal(err)
			}
			_, err := readManifest(path)
			if tc.wantErr == "" && err != nil {
				t.Fatal(err)
			}
			if tc.wantErr != "" && (err == nil || !strings.Contains(err.Error(), tc.wantErr)) {
				t.Fatalf("expected %q, got %v", tc.wantErr, err)
			}
		})
	}
}

func TestCandidateValidationAllowsMainToMoveOn(t *testing.T) {
	repo := newTestRepository(t)
	mainSHA, headSHA := repo.prepareCandidate()
	if err := validateCandidate(repo.root, validCandidateInput(mainSHA, headSHA)); err != nil {
		t.Fatalf("prepared candidate: %v", err)
	}
	repo.git("switch", "-q", "main")
	repo.write("later.txt", "later work\n")
	repo.commit("fix(queue): later work")
	if err := validateCandidate(repo.root, validCandidateInput("main", headSHA)); err != nil {
		t.Fatal(err)
	}
}

func TestCandidateValidationRejectsUnsafeState(t *testing.T) {
	cases := []struct {
		name    string
		mutate  func(*testRepository, string, string)
		input   func(string, string) candidateValidation
		wantErr string
	}{
		{
			name: "another candidate is open",
			input: func(main, head string) candidateValidation {
				input := validCandidateInput(main, head)
				input.otherOpenCandidates = 1
				return input
			},
			wantErr: "other open release candidate",
		},
		{
			name: "recorded main is not on current main",
			mutate: func(repo *testRepository, _, _ string) {
				emptyTree := repo.git("hash-object", "-t", "tree", "/dev/null")
				repo.git("update-ref", "refs/heads/unrelated", repo.git("commit-tree", emptyTree, "-m", "unrelated root"))
			},
			input: func(_ string, head string) candidateValidation {
				return validCandidateInput("unrelated", head)
			},
			wantErr: "recorded main is not on current main",
		},
		{
			name: "remote tag exists",
			input: func(main, head string) candidateValidation {
				input := validCandidateInput(main, head)
				input.tagStatus = "present"
				return input
			},
			wantErr: "expected absent",
		},
		{
			name: "picked commit is not reviewed",
			input: func(main, head string) candidateValidation {
				input := validCandidateInput(main, head)
				input.reviewedRef = main + "~1"
				return input
			},
			wantErr: "does not contain the picked commit",
		},
		{
			name: "version disagreement",
			mutate: func(repo *testRepository, _, _ string) {
				repo.write("VERSION", "0.12.1\n")
				repo.commit("mismatch version")
			},
			input: func(main, _ string) candidateValidation {
				return validCandidateInput(main, "HEAD")
			},
			wantErr: "expected 0.12.0",
		},
		{
			name: "non-release change after acceptance",
			mutate: func(repo *testRepository, _, _ string) {
				repo.write("surprise.txt", "late change\n")
				repo.commit("late code change")
			},
			input: func(main, _ string) candidateValidation {
				return validCandidateInput(main, "HEAD")
			},
			wantErr: "non-release file",
		},
		{
			name: "changelog does not record the compiled commits",
			mutate: func(repo *testRepository, _, _ string) {
				manifest, err := readManifest(filepath.Join(repo.root, defaultManifestPath))
				if err != nil {
					repo.t.Fatal(err)
				}
				data, err := readRepositoryFile(repo.root, manifest.MainSHA, "CHANGELOG.md")
				if err != nil {
					repo.t.Fatal(err)
				}
				repo.write("CHANGELOG.md", string(data)+"\nUnrelated cleanup.\n")
				repo.commit("edit changelog without compiling the release")
			},
			input: func(main, _ string) candidateValidation {
				return validCandidateInput(main, "HEAD")
			},
			wantErr: "does not record the compiled commits",
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			repo := newTestRepository(t)
			mainSHA, headSHA := repo.prepareCandidate()
			if tc.mutate != nil {
				tc.mutate(repo, mainSHA, headSHA)
			}
			err := validateCandidate(repo.root, tc.input(mainSHA, headSHA))
			if err == nil || !strings.Contains(err.Error(), tc.wantErr) {
				t.Fatalf("expected %q, got %v", tc.wantErr, err)
			}
		})
	}
}

func validCandidateInput(main, head string) candidateValidation {
	return candidateValidation{
		manifestPath: defaultManifestPath, currentMainRef: main, reviewedRef: main, headRef: head,
		tagStatus: "absent", otherOpenCandidates: 0,
	}
}

func TestTheNextReleaseCompilesWhatLandedDuringThisOne(t *testing.T) {
	repo := newTestRepository(t)
	mainSHA, releaseSHA := repo.prepareCandidate()
	repo.git("switch", "-q", "main")
	repo.write("later.txt", "later work\n")
	repo.commit("fix(queue): later work")
	mergeSHA := repo.mergeRelease()
	if err := repo.validateRelease(releaseSHA, mainSHA); err != nil {
		t.Fatal(err)
	}
	fakeAttn(t, nil)

	if got, want := repo.releaseTrain("notes", "range"), "<!-- changelog-commits: "+mainSHA+".."+mergeSHA+" -->\n"; got != want {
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
	if strings.Contains(rendered, "accepted change on main") {
		t.Fatalf("next release notes repeat this release's work:\n%s", rendered)
	}
}

func TestReleaseValidationAcceptsAChangelogEditOnTheReleaseBranch(t *testing.T) {
	repo := newTestRepository(t)
	mainSHA, _ := repo.prepareCandidate()
	data, err := os.ReadFile(filepath.Join(repo.root, "CHANGELOG.md"))
	if err != nil {
		t.Fatal(err)
	}
	repo.write("CHANGELOG.md", strings.Replace(string(data), "Accepted change.", "Clearer words.", 1))
	headSHA := repo.commit("reword the changelog")
	repo.mergeRelease()
	if err := repo.validateRelease(headSHA, mainSHA); err != nil {
		t.Fatal(err)
	}
}

func TestReleaseValidationRejectsUnsafeState(t *testing.T) {
	cases := []struct {
		name     string
		mutate   func(repo *testRepository, mainSHA string)
		reviewed string
		unmerged bool
		wantErr  string
	}{
		{name: "picked commit is not reviewed", reviewed: "main~2", wantErr: "does not contain the picked commit"},
		{name: "release commit is not on main", unmerged: true, wantErr: "is not on main"},
		{
			name: "main was merged into the release branch",
			mutate: func(repo *testRepository, _ string) {
				repo.git("switch", "-q", "main")
				repo.write("later.txt", "later work\n")
				repo.commit("fix(queue): later work")
				repo.git("switch", "-q", "release/v0.12.0")
				repo.git("merge", "-q", "--no-ff", "-m", "Merge main", "main")
			},
			wantErr: "non-release file later.txt",
		},
		{
			name: "version disagreement",
			mutate: func(repo *testRepository, _ string) {
				repo.write("VERSION", "0.12.1\n")
				repo.commit("mismatch version")
			},
			wantErr: "expected 0.12.0",
		},
		{
			name: "unrelated picked commit",
			mutate: func(repo *testRepository, _ string) {
				emptyTree := repo.git("hash-object", "-t", "tree", "/dev/null")
				unrelated := repo.git("commit-tree", emptyTree, "-m", "unrelated root")
				repo.git("tag", "unrelated", unrelated)
				repo.writeManifest(candidateManifest{Version: "0.12.0", MainSHA: unrelated})
				repo.commit("record an unrelated commit")
			},
			reviewed: "unrelated",
			wantErr:  "not an ancestor of the release commit",
		},
		{
			name: "changelog does not record the compiled commits",
			mutate: func(repo *testRepository, mainSHA string) {
				repo.git("checkout", "-q", mainSHA, "--", "CHANGELOG.md")
				repo.commit("drop the compiled changelog")
			},
			wantErr: "does not record the compiled commits",
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			repo := newTestRepository(t)
			mainSHA, _ := repo.prepareCandidate()
			if tc.mutate != nil {
				tc.mutate(repo, mainSHA)
			}
			headSHA := repo.git("rev-parse", "HEAD")
			reviewed := tc.reviewed
			if reviewed == "" {
				reviewed = mainSHA
			}
			if !tc.unmerged {
				repo.mergeRelease()
			}
			err := repo.validateRelease(headSHA, reviewed)
			if err == nil || !strings.Contains(err.Error(), tc.wantErr) {
				t.Fatalf("expected %q, got %v", tc.wantErr, err)
			}
		})
	}
}
