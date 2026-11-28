package outpostbuild_test

import (
	"context"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"sync"
	"sync/atomic"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/outpostbuild"
)

func TestOutpostsUpdatingAtOnceShareOneBuild(t *testing.T) {
	var served atomic.Int32
	firstHeld := make(chan struct{})
	release := make(chan struct{})
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		n := served.Add(1)
		if n == 1 {
			close(firstHeld)
			<-release
		}
		fmt.Fprintf(w, "%s download %d", r.URL.Path, n)
	}))
	defer server.Close()
	req := outpostbuild.Request{
		Build:         bridge.Build{Version: "0.15.0", SourceFingerprint: "git:abc", ProtocolVersion: "p"},
		Channel:       "release",
		ReleaseSource: server.URL,
		Cache:         t.TempDir(),
		Platform:      "linux/amd64",
	}

	var wait sync.WaitGroup
	results := make([]outpostbuild.Binaries, 2)
	errs := make([]error, 2)
	secondDownloading := make(chan struct{})
	wait.Add(2)
	go func() {
		defer wait.Done()
		results[0], errs[0] = outpostbuild.Acquire(context.Background(), req, func(string) {})
	}()
	<-firstHeld
	go func() {
		defer wait.Done()
		results[1], errs[1] = outpostbuild.Acquire(context.Background(), req, func(phase string) {
			if phase == "downloading" {
				close(secondDownloading)
			}
		})
	}()
	<-secondDownloading
	close(release)
	wait.Wait()

	for i, err := range errs {
		if err != nil {
			t.Fatalf("acquire %d: %v", i, err)
		}
	}
	if got := served.Load(); got != 3 {
		t.Errorf("release server served %d files, want the 3 binaries once", got)
	}
	first := readAttnd(t, results[0])
	if second := readAttnd(t, results[1]); first != second {
		t.Errorf("outposts got different attnd builds:\n%q\n%q", first, second)
	}
}

func readAttnd(t *testing.T, binaries outpostbuild.Binaries) string {
	t.Helper()
	data, err := os.ReadFile(binaries.Attnd)
	if err != nil {
		t.Fatal(err)
	}
	return string(data)
}

func TestACompleteCacheFolderAnswersATreeBuildWhoseWorktreeMovedOn(t *testing.T) {
	for _, moveOn := range []struct {
		name string
		do   func(t *testing.T, repo string)
	}{
		{"worktree changed", func(t *testing.T, repo string) {
			if err := os.WriteFile(filepath.Join(repo, "fingerprint"), []byte("tree:edited\n"), 0644); err != nil {
				t.Fatal(err)
			}
		}},
		{"repository gone", func(t *testing.T, repo string) {
			if err := os.RemoveAll(repo); err != nil {
				t.Fatal(err)
			}
		}},
	} {
		t.Run(moveOn.name, func(t *testing.T) {
			repo := worktreeBuilding(t, "tree:built")
			req := outpostbuild.Request{
				Build:      bridge.Build{Version: "0.15.0", SourceFingerprint: "tree:built", ProtocolVersion: "p"},
				Channel:    "source",
				Repository: repo,
				Cache:      t.TempDir(),
				Platform:   "linux/amd64",
			}
			built, err := outpostbuild.Acquire(context.Background(), req, func(string) {})
			if err != nil {
				t.Fatalf("first acquire: %v", err)
			}
			moveOn.do(t, repo)

			var phases []string
			again, err := outpostbuild.Acquire(context.Background(), req, func(phase string) { phases = append(phases, phase) })

			if err != nil {
				t.Fatalf("acquire after the worktree moved on: %v", err)
			}
			if again != built {
				t.Errorf("acquired %+v, want the cached %+v", again, built)
			}
			if len(phases) != 0 {
				t.Errorf("a cached build went through phases %v", phases)
			}
			if got := readAttnd(t, again); got != "attnd of tree:built\n" {
				t.Errorf("attnd holds %q, want the build's own", got)
			}
		})
	}
}

func worktreeBuilding(t *testing.T, fingerprint string) string {
	t.Helper()
	tools := t.TempDir()
	if err := os.WriteFile(filepath.Join(tools, "cargo"), []byte("#!/bin/sh\nexit 0\n"), 0755); err != nil {
		t.Fatal(err)
	}
	t.Setenv("PATH", tools+string(os.PathListSeparator)+os.Getenv("PATH"))
	repo := t.TempDir()
	files := map[string]string{
		"fingerprint":                   fingerprint + "\n",
		"scripts/source-fingerprint.sh": "cat fingerprint\n",
		"Makefile": "build:\n" +
			"\techo attn > $(OUTPUT)\n" +
			"\techo \"attnd of $(SOURCE_FINGERPRINT)\" > $(dir $(OUTPUT))attnd\n" +
			"build-pty-host-linux-amd64:\n" +
			"\tmkdir -p dist/pty-host/linux_amd64\n" +
			"\techo host > dist/pty-host/linux_amd64/attn-pty-host\n",
	}
	for name, content := range files {
		path := filepath.Join(repo, name)
		if err := os.MkdirAll(filepath.Dir(path), 0755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(content), 0644); err != nil {
			t.Fatal(err)
		}
	}
	return repo
}
