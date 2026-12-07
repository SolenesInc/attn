package main_test

import (
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func plant(t *testing.T, s *testworld.Stack, title string, args ...string) protocol.Seed {
	t.Helper()
	var seed protocol.Seed
	s.Attn(append([]string{"seed", "plant", title, "--json"}, args...)...).JSON(t, &seed)
	return seed
}

func showSeed(t *testing.T, s *testworld.Stack, session, id string) protocol.SeedShowResult {
	t.Helper()
	var shown protocol.SeedShowResult
	s.Run(testworld.Invocation{Args: []string{"seed", "show", id, "--json"}, Session: session}).JSON(t, &shown)
	return shown
}

func seedAs(t *testing.T, s *testworld.Stack, session string, args ...string) string {
	t.Helper()
	ran := s.Run(testworld.Invocation{Args: append([]string{"seed"}, args...), Session: session})
	if ran.Code != 0 {
		t.Fatalf("attn seed %q exited %d: %s", args, ran.Code, ran.Stderr)
	}
	return ran.Stdout
}

func TestARollbackLosingARaceAsksToRetryTheRollback(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	read := s.PauseAt(pausepoint.SeedRollbackRead)
	s.Start()
	seed := plant(t, s, "Rollback race", "-m", "first")
	edit := func(before, after string) {
		t.Helper()
		exported := seedAs(t, s, "", "export", seed.ID, "--out", "-")
		ran := s.Run(testworld.Invocation{Args: []string{"seed", "edit", seed.ID, "-m", "-"}, Stdin: strings.Replace(exported, "\n"+before, "\n"+after, 1)})
		if ran.Code != 0 {
			t.Fatalf("edit: %+v", ran)
		}
	}
	edit("first", "second")
	rollback := s.Launch(testworld.Invocation{Args: []string{"seed", "rollback", seed.ID, "1"}})
	read.Await()
	edit("second", "third")
	read.Release()
	refused := rollback.Wait()
	if refused.Code == 0 || !strings.Contains(refused.Stderr, "run attn seed rollback "+seed.ID+" 1 again") || strings.Contains(refused.Stderr, "export") {
		t.Fatalf("rollback conflict advice: %+v", refused)
	}
	if got := showSeed(t, s, "", seed.ID).Seed.Body; got != "third" {
		t.Fatalf("rollback lost the newer body: %q", got)
	}
	seedAs(t, s, "", "rollback", seed.ID, "1")
	if got := showSeed(t, s, "", seed.ID).Seed.Body; got != "first" {
		t.Fatalf("retried rollback restored %q", got)
	}
}

func TestAMoveCrashedAfterInstallingMovesTheSourceAsItIsAtTheRetry(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	folder := seedArtifactsFolderOf(t, s)
	s.StartCrashingAt("seed-artifact-installed")
	seed := plant(t, s, "Durable files")
	source := filepath.Join(t.TempDir(), "recover.bin")
	if err := os.WriteFile(source, []byte("old"), 0o644); err != nil {
		t.Fatal(err)
	}
	s.Attn("seed", "attach", seed.ID, "--path", source, "--move")
	s.AwaitCrash()
	if err := os.WriteFile(source, []byte("newer"), 0o644); err != nil {
		t.Fatal(err)
	}

	s.Start()
	seedAs(t, s, "", "attach", seed.ID, "--path", source, "--move")
	destination := filepath.Join(s.Dir, "notebook", "seeds", seed.ID, "recover.bin")
	if got, err := os.ReadFile(destination); err != nil || string(got) != "newer" {
		t.Errorf("the seed's copy holds %q (%v), want the source as it was at the retry", got, err)
	}
	if _, err := os.Lstat(source); !os.IsNotExist(err) {
		t.Errorf("the source survived the retried move: %v", err)
	}
	if entries := folder(seed.ID); !slices.Equal(entries, []string{"recover.bin"}) {
		t.Errorf("after the retried move the seed's folder holds %q, want only the artifact", entries)
	}
}

func TestAMoveCrashedAfterInstallingAndThenReplacedInstallsItsSourceWhenRetried(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	folder := seedArtifactsFolderOf(t, s)
	s.StartCrashingAt("seed-artifact-installed")
	seed := plant(t, s, "Durable files")
	source := filepath.Join(t.TempDir(), "recover.bin")
	if err := os.WriteFile(source, []byte("original"), 0o644); err != nil {
		t.Fatal(err)
	}
	s.Attn("seed", "attach", seed.ID, "--path", source, "--move")
	s.AwaitCrash()

	s.Start()
	replacement := filepath.Join(t.TempDir(), "recover.bin")
	if err := os.WriteFile(replacement, []byte("replacement"), 0o644); err != nil {
		t.Fatal(err)
	}
	seedAs(t, s, "", "attach", seed.ID, "--path", replacement, "--copy")
	out := seedAs(t, s, "", "attach", seed.ID, "--path", source, "--move")
	destination := filepath.Join(s.Dir, "notebook", "seeds", seed.ID, "recover.bin")
	if got, err := os.ReadFile(destination); err != nil || string(got) != "original" {
		t.Errorf("after the retried move the seed's recover.bin holds %q (%v), want the moved source's bytes", got, err)
	}
	if !strings.Contains(out, "replaced the seed's earlier recover.bin") {
		t.Errorf("the retried move printed %q, want it to say it replaced recover.bin", out)
	}
	if _, err := os.Lstat(source); !os.IsNotExist(err) {
		t.Errorf("the source survived the retried move: %v", err)
	}
	if got, err := os.ReadFile(replacement); err != nil || string(got) != "replacement" {
		t.Errorf("the copied replacement holds %q (%v), want it untouched", got, err)
	}
	if entries := folder(seed.ID); !slices.Equal(entries, []string{"recover.bin"}) {
		t.Errorf("after the retried move the seed's folder holds %q, want only the artifact", entries)
	}
}

func TestAReplacingAttachCrashedAtEachStepKeepsTheOldOrTheNewFile(t *testing.T) {
	t.Parallel()
	for _, point := range []string{"seed-artifact-staged", "seed-artifact-installed"} {
		t.Run(point, func(t *testing.T) {
			t.Parallel()
			s := testworld.NewStack(t)
			folder := seedArtifactsFolderOf(t, s)
			s.Start()
			seed := plant(t, s, "Durable files")
			old := filepath.Join(t.TempDir(), "out.txt")
			if err := os.WriteFile(old, []byte("old"), 0o644); err != nil {
				t.Fatal(err)
			}
			seedAs(t, s, "", "attach", seed.ID, "--path", old, "--copy")
			s.Stop()

			s.StartCrashingAt(point)
			replacement := filepath.Join(t.TempDir(), "out.txt")
			if err := os.WriteFile(replacement, []byte("new"), 0o644); err != nil {
				t.Fatal(err)
			}
			s.Attn("seed", "attach", seed.ID, "--path", replacement, "--move")
			s.AwaitCrash()
			destination := filepath.Join(s.Dir, "notebook", "seeds", seed.ID, "out.txt")
			if got, err := os.ReadFile(destination); err != nil || (string(got) != "old" && string(got) != "new") {
				t.Errorf("after the crash the seed's out.txt holds %q (%v), want the old or the new file", got, err)
			}

			s.Start()
			out := seedAs(t, s, "", "attach", seed.ID, "--path", replacement, "--move")
			if got, err := os.ReadFile(destination); err != nil || string(got) != "new" {
				t.Errorf("after the retry the seed's out.txt holds %q (%v), want the new file", got, err)
			}
			if !strings.Contains(out, "replaced the seed's earlier out.txt") {
				t.Errorf("the retried attach printed %q, want it to say it replaced out.txt", out)
			}
			if _, err := os.Lstat(replacement); !os.IsNotExist(err) {
				t.Errorf("the moved source survived the retry: %v", err)
			}
			if entries := folder(seed.ID); !slices.Equal(entries, []string{"out.txt"}) {
				t.Errorf("after the retry the seed's folder holds %q, want only out.txt", entries)
			}
		})
	}
}

func seedArtifactsFolderOf(t *testing.T, s *testworld.Stack) func(seedID string) []string {
	t.Helper()
	root := filepath.Join(s.Dir, "notebook")
	if err := os.MkdirAll(root, 0o700); err != nil {
		t.Fatal(err)
	}
	return func(seedID string) []string {
		t.Helper()
		entries, err := os.ReadDir(filepath.Join(root, "seeds", seedID))
		if err != nil {
			t.Fatal(err)
		}
		var names []string
		for _, entry := range entries {
			names = append(names, entry.Name())
		}
		return names
	}
}

func TestAMergePersistedBeforeACrashHarvestsItsSeedOnRestart(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	const url = "https://github.test/acme/shop/pull/71"
	github := httptest.NewServer(http.HandlerFunc(func(rw http.ResponseWriter, r *http.Request) {
		query, _ := io.ReadAll(r.Body)
		rw.Header().Set("Connection", "close")
		rw.Header().Set("Content-Type", "application/json")
		switch {
		case r.URL.Path != "/graphql":
			rw.WriteHeader(http.StatusNotFound)
			_, _ = rw.Write([]byte(`{"message":"Not Found"}`))
		case strings.Contains(string(query), "PullRequestReadiness"):
			_, _ = fmt.Fprintf(rw, `{"data":{"repository":{"pullRequest":{"number":71,"url":%q,"title":"Harvest across a crash","state":"MERGED","merged":true,"headRefOid":"abcdef012345","mergeStateStatus":"UNKNOWN","reactions":{"nodes":[]},"latestOpinionatedReviews":{"nodes":[]},"reviews":{"nodes":[]},"reviewRequests":{"nodes":[]},"commits":{"nodes":[]}}}}}`, url)
		default:
			_, _ = rw.Write([]byte(feedbackJSON()))
		}
	}))
	t.Cleanup(github.Close)
	s.Vars = append(s.Vars, "ATTN_MOCK_GH_URL="+github.URL, "ATTN_MOCK_GH_TOKEN=test-token", "ATTN_MOCK_GH_HOST=github.test")

	s.StartCrashingAt("pull-request-merge-persisted")
	register(t, s, "shipper", "shipper")
	seed := plant(t, s, "Merged as the daemon went down")
	requireLines(t, "arm", seedAs(t, s, "shipper", "harvest", seed.ID, "--when-merged", url), "harvests when acme/shop#71 merges")
	s.Run(testworld.Invocation{Args: []string{"pr", "watch", url}, Session: "shipper"})
	s.AwaitCrash()

	s.Start()
	got := showSeed(t, s, "", seed.ID).Seed
	if got.Status != "harvested" || protocol.Deref(got.Reason) != "PR #71 merged: Harvest across a crash" {
		t.Errorf("after the restart the armed seed is %s with reason %q, want it harvested by the merge the daemon persisted before it crashed",
			got.Status, protocol.Deref(got.Reason))
	}
}
