package main_test

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func serveForgeAt(t *testing.T, s *testworld.Stack, forge string, repos ...string) {
	t.Helper()
	git := func(dir string, args ...string) {
		t.Helper()
		cmd := exec.Command("git", append([]string{"-c", "user.name=attn", "-c", "user.email=attn@example.invalid"}, args...)...)
		cmd.Dir = dir
		if out, err := cmd.CombinedOutput(); err != nil {
			t.Fatalf("git %s: %v: %s", strings.Join(args, " "), err, out)
		}
	}
	for _, repo := range repos {
		work := s.Path("forge-work", repo)
		gitRepo(t, work)
		bare := filepath.Join(forge, repo+".git")
		git(work, "init", "-q", "--bare", "-b", "main", bare)
		git(work, "push", "-q", bare, "main")
	}
	config := s.Path("gitconfig")
	rewrite := fmt.Sprintf("[url \"file://%s/\"]\n\tinsteadOf = https://example.test/\n", forge)
	if err := os.WriteFile(config, []byte(rewrite), 0o644); err != nil {
		t.Fatal(err)
	}
	s.Vars = append(s.Vars, "GIT_CONFIG_GLOBAL="+config, "LC_ALL=C")
}

func TestAMissingRepositoryIsClonedOnceAndAFailedCloneLeavesNoFolder(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	serveForgeAt(t, s, s.Path("forge"), "acme/calc")
	projects := s.Path("projects")
	if err := os.MkdirAll(projects, 0o755); err != nil {
		t.Fatal(err)
	}
	s.Start()
	requireStdout(t, s.Attn("settings", "set", "repository_resolver_enabled", "true"), "true")
	requireStdout(t, s.Attn("settings", "set", "projects_directory", projects), projects)
	app := s.App()
	resolve := func(id, repo string) protocol.RepositoryResolveResultMessage {
		t.Helper()
		return testworld.Request(app, protocol.RepositoryResolveMessage{Cmd: protocol.CmdRepositoryResolve, RequestID: protocol.Ptr(id), Repo: repo, Place: true},
			protocol.EventRepositoryResolveResult, func(m protocol.RepositoryResolveResultMessage) bool { return protocol.Deref(m.RequestID) == id })
	}
	entries := func() []string {
		t.Helper()
		found, err := os.ReadDir(projects)
		if err != nil {
			t.Fatal(err)
		}
		names := []string{}
		for _, entry := range found {
			names = append(names, entry.Name())
		}
		return names
	}
	calc := filepath.Join(projects, "calc")

	cloned := resolve("clone", "example.test/acme/calc")
	if !cloned.Success || cloned.Placement == nil || cloned.Placement.Path != calc || protocol.Deref(cloned.Placement.ClonedFrom) != "https://example.test/acme/calc.git" {
		t.Fatalf("resolving a missing repository = %+v (%s); want it cloned from https://example.test/acme/calc.git to %s", cloned.Placement, protocol.Deref(cloned.Error), calc)
	}
	found := resolve("find", "example.test/acme/calc")
	if !found.Success || found.Placement == nil || found.Placement.Path != calc || found.Placement.ClonedFrom != nil {
		t.Errorf("resolving it again = %+v (%s); want the clone at %s, not another clone", found.Placement, protocol.Deref(found.Error), calc)
	}
	if names := entries(); strings.Join(names, " ") != "calc" {
		t.Errorf("projects holds %v after two resolves; want only calc", names)
	}

	failed := resolve("fail", "example.test/acme/missing")
	if refusal := protocol.Deref(failed.Error); failed.Success || !strings.Contains(refusal, "does not appear to be a git repository") || !strings.Contains(refusal, "example.test sign-in on ") {
		t.Errorf("resolving a repository the forge does not hold = %+v (%s); want git's reason and the machine's example.test sign-in", failed.Placement, refusal)
	}
	if names := entries(); strings.Join(names, " ") != "calc" {
		t.Errorf("projects holds %v after a failed clone; want only calc, with no missing folder and no staging folder", names)
	}
	t.Logf("the failed clone answered: %s", protocol.Deref(failed.Error))
}

func TestTwoResolvesOfOneMissingRepositoryStartedTogetherShareOneClone(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	serveForgeAt(t, s, s.Path("forge"), "acme/calc")
	projects := s.Path("projects")
	if err := os.MkdirAll(projects, 0o755); err != nil {
		t.Fatal(err)
	}
	cloning := s.PauseEvery(pausepoint.RepositoryCloneStarting)
	s.Start()
	requireStdout(t, s.Attn("settings", "set", "repository_resolver_enabled", "true"), "true")
	requireStdout(t, s.Attn("settings", "set", "projects_directory", projects), projects)
	app := s.App()
	for _, id := range []string{"one", "two"} {
		app.Send(protocol.RepositoryResolveMessage{Cmd: protocol.CmdRepositoryResolve, RequestID: protocol.Ptr(id), Repo: "example.test/acme/calc", Place: true})
	}
	first, second := cloning.Take(), cloning.Take()
	answered := map[string]protocol.RepositoryResolveResultMessage{}
	for _, release := range []func(){first, second} {
		release()
		result := testworld.Await(app, protocol.EventRepositoryResolveResult, func(m protocol.RepositoryResolveResultMessage) bool {
			_, seen := answered[protocol.Deref(m.RequestID)]
			return !seen
		})
		answered[protocol.Deref(result.RequestID)] = result
	}

	calc := filepath.Join(projects, "calc")
	for id, result := range answered {
		if !result.Success || result.Placement == nil || result.Placement.Path != calc {
			t.Errorf("resolve %s, started together with another = %+v (%s); want the one clone at %s", id, result.Placement, protocol.Deref(result.Error), calc)
		}
	}
	found, err := os.ReadDir(projects)
	if err != nil {
		t.Fatal(err)
	}
	if len(found) != 1 || found[0].Name() != "calc" {
		t.Errorf("projects holds %v after two resolves started together; want only calc", found)
	}
}
